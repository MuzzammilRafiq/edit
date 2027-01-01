//! What a film is made of, and the renderer behind `edit check`, `edit stills`,
//! `edit preview` and `edit export`. The `edit` command compiles a project and
//! runs it with a job file. The project's `main` hands control to `main` here.
mod audio;
mod ffmpeg;
mod libav;
mod live;
mod media;
mod monitor;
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
pub use plan::{Clip, Layer, Plan as Film, Scene, Sound, Track};
use serde_json::json;
pub use stage::Frame;
use stage::DecodedImages;
use state::{Build, Snapshot};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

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

fn check_boundaries(
    build: &mut Build,
    plan: &Film,
    assets: &media::Assets,
    decoded: &DecodedImages,
    stage: &stage::Stage,
    full: bool,
) -> Result<()> {
    let mut targets: Vec<(String, u64)> = Vec::new();
    for span in &plan.spans {
        let id = &plan.scenes[span.scene].id;
        targets.push((id.clone(), span.start));
        if span.end > span.start + 1 {
            targets.push((id.clone(), span.end - 1));
        }
    }
    let cpus = thread::available_parallelism().map_or(4, |p| p.get());
    let has_video = plan.all_scenes().any(|s| s.clip.is_some());
    let workers = if plan.spans.iter().any(|s| s.video_layers > 0) {
        1
    } else if has_video {
        cpus.min(targets.len()).min(4)
    } else {
        cpus.min(targets.len()).min(8)
    };
    let decode_threads = if has_video { 0 } else { 2 };
    if workers <= 1 {
        for (scene_id, frame) in targets {
            build.location["scene"] = json!(scene_id);
            stage.paint(build, frame)?;
        }
        return Ok(());
    }

    let next = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let first_err: Mutex<Option<(usize, String, u64, anyhow::Error)>> = Mutex::new(None);
    thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let targets_ref = &targets;
            let next_ref = &next;
            let abort_ref = &abort;
            let err_ref = &first_err;
            handles.push(s.spawn(move || {
                let st =
                    match stage::Stage::new_with_images(plan, assets, decoded, full, decode_threads)
                    {
                    Ok(st) => st,
                    Err(e) => {
                        let mut slot = err_ref.lock().unwrap();
                        if slot.is_none() {
                            *slot = Some((0, targets_ref[0].0.clone(), targets_ref[0].1, e));
                        }
                        abort_ref.store(true, Ordering::Release);
                        return;
                    }
                };
                let Ok(mut local_build) = Build::resume(json!({})) else {
                    return;
                };
                loop {
                    if abort_ref.load(Ordering::Acquire) {
                        break;
                    }
                    let pos = next_ref.fetch_add(1, Ordering::Relaxed);
                    if pos >= targets_ref.len() {
                        break;
                    }
                    let (ref scene_id, frame) = targets_ref[pos];
                    if let Err(e) = guard(|| st.paint(&mut local_build, frame)) {
                        let mut slot = err_ref.lock().unwrap();
                        if slot.as_ref().is_none_or(|(p, _, _, _)| pos < *p) {
                            *slot = Some((pos, scene_id.clone(), frame, e));
                        }
                        abort_ref.store(true, Ordering::Release);
                        break;
                    }
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });

    if let Some((_, scene_id, frame, err)) = first_err.into_inner().unwrap() {
        build.location = json!({"frame": frame, "scene": scene_id});
        return Err(err);
    }
    Ok(())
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
    let full = matches!(mode, "export" | "stills");
    let decoded = DecodedImages::load(&plan, &assets)?;
    let stage = stage::Stage::new_with_images(&plan, &assets, &decoded, full, 0)?;
    build.step("boundaries");
    check_boundaries(build, &plan, &assets, &decoded, &stage, full)?;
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
        &decoded,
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
