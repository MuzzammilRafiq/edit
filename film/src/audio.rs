//! One independent FFmpeg input per segment. Absolute boundaries avoid drift
//! and separate inputs avoid backpressure between branches of an asplit.
use crate::media::Assets;
use crate::plan::{Plan, Sound};
use anyhow::{Context, Result, ensure};
use std::fmt::Write;
use std::process::Command;

pub fn configure(
    cmd: &mut Command,
    plan: &Plan,
    assets: &Assets,
    [start, end]: [u64; 2],
    live: bool,
) -> Result<bool> {
    let [n, d] = plan.rate;
    let sample = |f: u64| f as u128 * d as u128 * 48000 / n as u128;
    let total = sample(end) - sample(start);
    let mut filters = Vec::new();
    let mut labels = Vec::new();
    let mut clips = Vec::new();
    let mut cursor = 0;
    let mut inputs = 0;
    let mut add = |asset: &str,
                   from: u64,
                   sound: &Sound,
                   at: u64,
                   until: u64,
                   speed: f64,
                   clip: bool|
     -> Result<()> {
        let (a, b) = (at.max(start), until.min(end));
        if a >= b {
            return Ok(());
        }
        let length = sample(b) - sample(a);
        ensure!(length > 0, "Interval shorter than one sample");
        let offset = sample(a) - sample(at);
        let delay = sample(a) - sample(start);
        inputs += 1;
        let index = inputs - usize::from(live);
        let mut src = sample(from) + offset;
        let mut count = length;
        let mut tempo = String::new();
        if speed != 1. {
            src = sample(from) + (offset as f64 * speed).round() as u128;
            count = ((length as f64 * speed).ceil() as u128)
                .checked_add(2048)
                .context("Audio segment too long")?;
            let mut remaining = speed;
            while remaining < 0.5 {
                tempo.push_str(",atempo=0.5");
                remaining *= 2.;
            }
            while remaining > 100. {
                tempo.push_str(",atempo=100");
                remaining /= 100.;
            }
            write!(
                tempo,
                ",atempo={remaining:.9},apad,atrim=end_sample={length},asetpts=N/SR/TB"
            )?;
        }
        // Seek whole seconds, leaving decoder preroll. The remaining trim
        // is still in samples on the absolute 48 kHz clock.
        let seek = (src / 48000).saturating_sub(2);
        if seek > 0 {
            cmd.arg("-ss").arg(seek.to_string());
            src -= seek * 48000;
        }
        cmd.arg("-i").arg(&assets.files[asset]);
        let end_sample = src.checked_add(count).context("Audio sample overflow")?;
        let mut chain = format!(
            "[{index}:a:0]aresample=48000,aformat=channel_layouts=stereo,apad,atrim=start_sample={src}:end_sample={end_sample},asetpts=N/SR/TB{tempo}"
        );
        if sound.volume != 1. {
            write!(chain, ",volume={}", sound.volume)?;
        }
        if sound.fade_in > 0. || sound.fade_out > 0. {
            let full = (sample(until) - sample(at)) as f64 / 48000.;
            write!(
                chain,
                ",asetpts=PTS-STARTPTS+{:.9}/TB",
                offset as f64 / 48000.
            )?;
            if sound.fade_in > 0. {
                write!(chain, ",afade=t=in:st=0:d={:.9}", sound.fade_in.min(full))?;
            }
            if sound.fade_out > 0. {
                let dur = sound.fade_out.min(full);
                write!(chain, ",afade=t=out:st={:.9}:d={dur:.9}", full - dur)?;
            }
            chain.push_str(",asetpts=N/SR/TB");
        }
        let label = format!("[a{index}]");
        if clip {
            // Concatenate adjacent cuts so long edits need just one mix input.
            if delay > cursor {
                let gap = format!("[gap{index}]");
                filters.push(format!(
                    "anullsrc=r=48000:cl=stereo,atrim=end_sample={}{gap}",
                    delay - cursor
                ));
                clips.push(gap);
            }
            cursor = delay + length;
            chain.push_str(&label);
            clips.push(label);
        } else {
            write!(chain, ",adelay={delay}S:all=1{label}")?;
            labels.push(label);
        }
        filters.push(chain);
        Ok(())
    };
    let mut has_audio = false;
    for scene in &plan.scenes {
        if let Some(c) = &scene.clip
            && !c.muted
            && assets.audio.contains(&c.asset)
        {
            has_audio = true;
            add(
                &c.asset,
                c.from,
                &c.sound,
                scene.start,
                scene.end,
                c.speed,
                true,
            )?;
        }
    }
    if let Some(asset) = &plan.soundtrack {
        add(asset, 0, &Sound::default(), 0, plan.frames, 1., false)?;
    }
    for t in &plan.audio {
        add(&t.asset, t.from, &t.sound, t.at, t.at + t.frames, 1., false)?;
    }
    if !has_audio && plan.soundtrack.is_none() && plan.audio.is_empty() {
        return Ok(false);
    }
    if clips.len() == 1 {
        labels.extend(clips);
    } else if !clips.is_empty() {
        filters.push(format!(
            "{}concat=n={}:v=0:a=1[clips]",
            clips.join(""),
            clips.len()
        ));
        labels.push("[clips]".into());
    }
    ensure!(total > 0, "Interval shorter than one sample");
    filters.push(format!(
        "anullsrc=r=48000:cl=stereo,atrim=end_sample={total}[base]"
    ));
    filters.push(format!(
        "[base]{}amix=inputs={}:duration=first:normalize=0[mix]",
        labels.join(""),
        labels.len() + 1
    ));
    cmd.args(["-filter_complex", &filters.join(";")]);
    if live {
        cmd.args(["-map", "[mix]", "-f", "f32le", "pipe:1"]);
    } else {
        cmd.args([
            "-map", "0:v:0", "-map", "[mix]", "-c:a", "aac", "-b:a", "192k",
        ]);
    }
    Ok(true)
}
