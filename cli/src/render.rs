use crate::{
    audio,
    media::{self, Assets},
    plan::Plan,
    stage::Stage,
    state::{Build, Snapshot},
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn verify(path: &Path, count: u64, audio: bool) -> Result<()> {
    let info = media::inspect(path, true)?;
    let streams = info["streams"].as_array().context("Missing streams")?;
    let stream = |kind: &str| streams.iter().find(|s| s["codec_type"] == kind);
    let video = stream("video").context("Missing video stream")?;
    ensure!(
        video["nb_read_frames"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            == Some(count),
        "Incomplete render, expected {count} frames"
    );
    let sound = stream("audio");
    ensure!(sound.is_some() == audio, "Unexpected audio stream layout");
    if let Some(sound) = sound {
        let duration = |s: &serde_json::Value| -> Result<f64> {
            Ok(s["duration"]
                .as_str()
                .context("Missing duration")?
                .parse()?)
        };
        ensure!(
            (duration(sound)? - duration(video)?).abs() < 0.06,
            "Audio and video durations differ"
        );
    }
    Ok(())
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn movie(
    build: &mut Build,
    canvas: &Stage,
    plan: &Plan,
    assets: &Assets,
    snapshot: &Snapshot,
    range: [u64; 2],
    delivery: bool,
) -> Result<()> {
    build.step("render");
    let dir = if delivery {
        Path::new("output/films").join(&plan.name)
    } else {
        PathBuf::from(
            std::env::var("EDIT_PREVIEWS_DIR").unwrap_or_else(|_| ".edit/previews".into()),
        )
    };
    fs::create_dir_all(&dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let id = format!("{}-{}-{stamp}", plan.name, &snapshot.fingerprint[..8]);
    let stage = Staged(dir.join(format!(".{id}.mp4")));
    let [n, d] = plan.rate;
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pixel_format",
        "bgra",
        "-video_size",
        &format!("{}x{}", canvas.width, canvas.height),
        "-framerate",
        &format!("{n}/{d}"),
        "-i",
        "pipe:0",
    ]);
    let audio = audio::configure(&mut cmd, plan, assets, range)?;
    let mut encoder = crate::ffmpeg::Process::start(
        cmd.args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-crf",
            if delivery { "16" } else { "21" },
            "-movflags",
            "+faststart",
        ])
        .arg(&stage.0)
        .stdin(Stdio::piped()),
    )?;
    let [start, end] = range;
    {
        let mut input = encoder.child.stdin.take().unwrap();
        for scene in &plan.scenes {
            build.location["scene"] = json!(scene.id);
            for index in scene.start.max(start)..scene.end.min(end) {
                let mut surface = canvas.paint(build, index)?;
                if let Err(error) =
                    input.write_all(&surface.data().map_err(|e| anyhow::anyhow!("{e}"))?)
                {
                    drop(input);
                    encoder.finish()?;
                    return Err(error.into());
                }
            }
        }
    }
    encoder.finish()?;
    build.step("verify");
    verify(&stage.0, end - start, audio)?;
    if delivery {
        ensure!(
            snapshot.unchanged(plan)?,
            "Film inputs changed during export"
        );
        let output = dir.join(format!("{id}.mp4"));
        fs::rename(&stage.0, &output)?;
        build.report["output"] = json!(output);
    } else {
        build.step("publish");
        build.publish(plan, snapshot, &stage.0)?;
    }
    if let Some(path) = build.report["output"].as_str() {
        println!("{path}");
    }
    Ok(())
}
