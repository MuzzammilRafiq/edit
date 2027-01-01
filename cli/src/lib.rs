mod audio;
mod compile;
mod ffmpeg;
mod media;
mod options;
use options::Options;
mod plan;
mod render;
mod stage;
mod state;

pub use anyhow::Result;
use anyhow::{Context, ensure};
pub use cairo;
pub use edit_engine::motion;
pub use plan::{Clip, Plan as Film, Scene, Sound, Track};
use serde_json::json;
pub use stage::Frame;
use state::{Build, Snapshot};
use std::{fs, path::PathBuf};

#[derive(serde::Serialize, serde::Deserialize)]
struct Job {
    report: serde_json::Value,
    paths: Vec<PathBuf>,
    options: Options,
    started: std::time::SystemTime,
}

fn run(
    build: &mut Build,
    name: &str,
    mode: &str,
    options: Options,
    mut paths: Vec<PathBuf>,
    film: fn() -> Film,
    started: std::time::SystemTime,
) -> Result<()> {
    let flag = options.selection.as_str();
    build.step("plan");
    let plan = film().compile(name)?;
    build.report["totalFrames"] = json!(plan.frames);
    build.step("assets");
    let assets = media::load(&plan, &mut build.location)?;
    paths.extend(assets.files.values().cloned());
    let snapshot = Snapshot::new(paths, &plan)?;
    // A module might have been edited after rustc read it but before we hashed it.
    snapshot.check_timestamps(started)?;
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
        let dir = options.out.unwrap_or_else(|| build.dir.join("stills"));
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

pub fn main() -> Result<std::process::ExitCode> {
    let mut args = std::env::args().skip(1);
    let mode = args
        .next()
        .context("Expected new, probe, check, stills, preview or export")?;
    if mode == "probe" {
        let mut results = args
            .map(|p| media::probe(p.as_ref()))
            .collect::<Result<Vec<_>>>()?;
        ensure!(!results.is_empty(), "Expected media file");
        let value = if results.len() == 1 {
            results.pop().unwrap()
        } else {
            json!(results)
        };
        println!("{value:#}");
        return Ok(std::process::ExitCode::SUCCESS);
    }
    let name = args.next().context("Expected film name")?;
    ensure!(plan::identifier(&name), "Invalid film name");
    let args = args.collect::<Vec<_>>();
    if mode == "new" {
        media::create(&name, &args)?;
        return Ok(std::process::ExitCode::SUCCESS);
    }
    ensure!(
        matches!(mode.as_str(), "check" | "preview" | "export" | "stills"),
        "Unknown command {mode}"
    );
    let options = Options::parse(&mode, args)?;
    let mut build = Build::start(&name, &mode)?;
    let result = compile::launch(&mut build, &name, options);
    if let Err(error) = &result {
        build.finish(Some(error))?;
    }
    result
}

#[doc(hidden)]
pub fn execute(film: fn() -> Film) -> Result<()> {
    let input = std::env::args_os()
        .nth(1)
        .context("Missing build request")?;
    let Job {
        report,
        paths,
        options,
        started,
    } = serde_json::from_slice(&fs::read(input)?)?;
    let name = report["film"].as_str().unwrap().to_owned();
    let mode = report["mode"].as_str().unwrap().to_owned();
    let mut build = Build::resume(&name, report)?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(&mut build, &name, &mode, options, paths, film, started)
    }))
    .unwrap_or_else(|p| {
        Err(anyhow::anyhow!(
            "Film panicked: {}",
            p.downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| p.downcast_ref::<&str>().copied())
                .unwrap_or("unknown error")
        ))
    });
    build.finish(result.as_ref().err())?;
    result
}
