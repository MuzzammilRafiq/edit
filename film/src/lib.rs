//! What a film is made of, and the renderer behind `edit check`, `edit stills`,
//! `edit preview` and `edit export`. The `edit` command compiles a project and
//! runs it with a job file. The project's `main` hands control to `main` here.
mod audio;
mod ffmpeg;
mod live;
mod media;
mod options;
mod plan;
mod proxy;
mod render;
mod stage;
mod state;

pub use anyhow::Result;
use anyhow::{Context, ensure};
pub use cairo;
pub use edit_engine::motion;
use options::Options;
pub use plan::{Clip, Plan as Film, Scene, Sound, Track};
use serde_json::json;
pub use stage::Frame;
use state::{Build, Snapshot};
use std::{fs, path::PathBuf};

/// Shared with the `edit` command. Films should not use this.
#[doc(hidden)]
pub mod host {
    pub use crate::{
        Job,
        media::{extension, frames, number, probe},
        options::Options,
        plan::identifier,
        state::{Build, read},
    };
}

#[doc(hidden)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Job {
    pub report: serde_json::Value,
    pub paths: Vec<PathBuf>,
    pub generated: Vec<PathBuf>,
    pub options: Options,
    pub started: std::time::SystemTime,
}

fn run(
    build: &mut Build,
    name: &str,
    mode: &str,
    options: Options,
    inputs: (Vec<PathBuf>, Vec<PathBuf>),
    film: fn() -> Film,
    started: std::time::SystemTime,
) -> Result<()> {
    let (mut paths, generated) = inputs;
    let flag = options.selection.as_str();
    build.step("plan");
    let plan = film().compile(name)?;
    build.report["totalFrames"] = json!(plan.frames);
    build.step("assets");
    let assets = media::load(&plan, &mut build.location)?;
    paths.extend(assets.files.values().cloned());
    let snapshot = Snapshot::new(paths, &plan)?;
    // A module might have been edited after rustc read it but before we hashed it.
    snapshot.check_timestamps(started, &generated)?;
    build.report["fingerprint"] = json!(snapshot.fingerprint);
    let stage = stage::Stage::new(&plan, &assets, matches!(mode, "export" | "stills"))?;
    build.step("boundaries");
    for s in &plan.scenes {
        build.location["scene"] = json!(s.id);
        stage.paint(build, s.start)?;
        if s.frames > 1 {
            stage.paint(build, s.end - 1)?;
        }
    }
    stage.clear_decoders();
    let data = json!(plan);
    build.write_plan(&data)?;
    build.step("range");
    if mode == "stills" {
        let frames = plan.stills(flag)?;
        build.report["range"] = json!([frames.first(), frames.last().unwrap() + 1]);
        build.step("render");
        let dir = std::env::current_dir()?.join(build.dir.join("stills"));
        fs::create_dir_all(&dir)?;
        let mut paths = Vec::new();
        for &i in &frames {
            let path = dir.join(format!("frame-{i:06}.png"));
            stage
                .paint(build, i)?
                .write_to_png(&mut fs::File::create(&path)?)?;
            paths.push(path);
        }
        build.report["stills"] = json!(paths);
        println!("{}", json!({"film":name,"frames":frames,"stills":paths}));
        return Ok(());
    }
    let range = plan.range(flag)?;
    build.report["range"] = json!(range);
    println!("{data}");
    if mode == "check" {
        return Ok(());
    }
    if mode == "export" {
        build.step("verify");
        if let Some(warning) = build.latest_preview()?["warning"].as_str() {
            ensure!(!options.require_previewed, "{warning}");
            eprintln!("Warning: {warning}");
        }
    }
    render::movie(
        build,
        &stage,
        &plan,
        &assets,
        &snapshot,
        range,
        mode == "export",
    )
}

/// Every film's `main` calls this with the function that describes the film.
pub fn main(film: fn() -> Film) -> Result<()> {
    let input = std::env::args_os().nth(1).context(
        "Run this film with `edit check`, `edit stills`, `edit preview` or `edit export`",
    )?;
    let Job {
        report,
        paths,
        generated,
        options,
        started,
    } = serde_json::from_slice(&fs::read(input)?)?;
    let name = report["film"].as_str().unwrap().to_owned();
    let mode = report["mode"].as_str().unwrap().to_owned();
    let mut build = Build::resume(report)?;
    if mode == "live" {
        return live::run(&mut build, &name, film);
    }
    let result = guard(|| {
        run(
            &mut build,
            &name,
            &mode,
            options,
            (paths, generated),
            film,
            started,
        )
    });
    build.finish(result.as_ref().err())?;
    result
}

// A bad draw callback must not kill a live session during speculative painting.
fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        Err(anyhow::anyhow!(
            "Film panicked: {}",
            p.downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| p.downcast_ref::<&str>().copied())
                .unwrap_or("unknown error")
        ))
    })
}
