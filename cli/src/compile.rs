//! Compile trusted local film code into a private executable per build.
//! Concurrent previews must never share a writable binary.
use crate::state::Build;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

pub fn launch(build: &mut Build, name: &str, options: super::Options) -> Result<ExitCode> {
    build.step("compile");
    let dir = build.dir.join(format!("run-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let result = compile_and_run(build, name, options, &dir);
    let _ = fs::remove_dir_all(dir);
    result
}

fn compile_and_run(
    build: &mut Build,
    name: &str,
    options: super::Options,
    dir: &Path,
) -> Result<ExitCode> {
    let dir = dir.canonicalize()?;
    let entry = Path::new("films").join(name).join("film.rs");
    build.location["file"] = json!(entry);
    let source = dir.join("main.rs");
    let exe = dir.join("film");
    let deps = dir.join("film.d");
    fs::write(
        &source,
        format!(
            r#"#[path = {:?}] mod project;
fn main() -> edit_film::Result<()> {{ edit_film::execute(project::film) }}
"#,
            entry.canonicalize().context("Missing film.rs")?
        ),
    )?;
    let profile = env::current_exe()?.parent().unwrap().to_owned();
    let lib = profile.join("libedit_film.rlib");
    ensure!(
        lib.exists(),
        "Build the CLI and film library together with sh scripts/cargo.sh build -p edit-film"
    );
    let mut cmd = Command::new(env!("EDIT_RUSTC"));
    cmd.args([
        "--edition=2024",
        "--crate-name",
        "film",
        "--error-format=json",
        "--extern",
    ])
    .arg(format!("edit_film={}", lib.display()))
    .arg("-L")
    .arg(format!("dependency={}", profile.join("deps").display()))
    .arg("--emit")
    .arg(format!(
        "link={},dep-info={}",
        exe.display(),
        deps.display()
    ))
    .arg(&source);
    // Cargo may place dependencies together in deps/ or in per-crate output directories.
    if !profile.join("deps").exists() {
        for package in fs::read_dir(profile.join("build"))? {
            let package = package?;
            if !package.file_type()?.is_dir() {
                continue;
            }
            for unit in fs::read_dir(package.path())? {
                let out = unit?.path().join("out");
                if out.is_dir() {
                    cmd.arg("-L").arg(format!("dependency={}", out.display()));
                }
            }
        }
    }
    for path in env::split_paths(env!("EDIT_LINK_DIRS")) {
        if !path.as_os_str().is_empty() {
            cmd.arg("-L").arg(path);
        }
    }
    if matches!(build.report["mode"].as_str(), Some("preview" | "export")) {
        cmd.args(["-C", "opt-level=2"]);
    }
    let started = std::time::SystemTime::now();
    let output = cmd.output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut diagnostics = String::new();
        for error in stderr
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
        {
            if error["level"] != "error" {
                continue;
            }
            if build.location["line"].is_null()
                && let Some(span) = error["spans"]
                    .as_array()
                    .and_then(|s| s.iter().find(|v| v["is_primary"] == true))
            {
                build.location = json!({"file":span["file_name"],"line":span["line_start"],"column":span["column_start"]});
            }
            if let Some(text) = error["rendered"].as_str() {
                diagnostics.push_str(text);
            }
        }
        if diagnostics.is_empty() {
            bail!("{stderr}")
        }
        bail!("{diagnostics}")
    }
    // rustc writes a separate empty target for each module and include file.
    let paths: Vec<PathBuf> = fs::read_to_string(deps)?
        .lines()
        .filter_map(|line| line.strip_suffix(':'))
        .map(|line| PathBuf::from(line.replace("\\ ", " ")))
        .filter(|path| path != &source)
        .collect();
    ensure!(
        paths.contains(&entry.canonicalize()?),
        "Missing film dependency information"
    );
    build.complete(None);
    let request = dir.join("request.json");
    let job = super::Job {
        report: build.report.clone(),
        paths,
        options,
        started,
    };
    fs::write(&request, serde_json::to_vec(&job)?)?;
    build.step("execute");
    let status = Command::new(exe).arg(request).status()?;
    if status.success() {
        return Ok(ExitCode::SUCCESS);
    }
    let recorded = crate::state::read(&build.dir.join("report.json"))?;
    if recorded["sequence"] == build.report["sequence"] && recorded["status"] == "failed" {
        // The child already recorded and printed its diagnostic.
        return Ok(ExitCode::FAILURE);
    }
    bail!("Film process failed ({status})")
}
