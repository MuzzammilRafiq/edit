//! Build a project with Cargo, then run a private copy of its program.
//! A later build replaces Cargo's copy, so concurrent renders never share one.
use anyhow::{Context, Result, bail, ensure};
use edit_film::host::{Build, Job, Options, read};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
};

pub fn launch(build: &mut Build, options: Options) -> Result<ExitCode> {
    build.step("compile");
    let dir = build.dir.join(format!("run-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let result = compile_and_run(build, options, &dir);
    let _ = fs::remove_dir_all(dir);
    result
}

/// Rustup installs are often missing from the PATH that an agent's shell sees.
fn cargo() -> Command {
    let found = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("cargo").is_file()));
    let home = std::env::home_dir().unwrap_or_default().join(".cargo/bin");
    if found || !home.join("cargo").is_file() {
        return Command::new("cargo");
    }
    // Cargo also has to find rustc next to it.
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    path.push(":");
    path.push(&home);
    let mut cmd = Command::new(home.join("cargo"));
    cmd.env("PATH", path);
    cmd
}

/// Cargo's dependency file is one line, `program: source source`, with escaped spaces.
fn sources(file: &Path) -> Result<Vec<PathBuf>> {
    let text = fs::read_to_string(file).with_context(|| format!("Reading {}", file.display()))?;
    let (_, list) = text
        .split_once(": ")
        .context("Missing film dependency information")?;
    Ok(list
        .trim_end()
        .replace("\\ ", "\0")
        .split(' ')
        .map(|path| PathBuf::from(path.replace('\0', " ")))
        .collect())
}

pub fn prepare(build: &mut Build, options: Options, dir: &Path) -> Result<Command> {
    let started = std::time::SystemTime::now();
    let manifest = Path::new("Cargo.toml").canonicalize()?;
    let mut child = cargo()
        // Cargo can reuse a same-named workspace binary from a different
        // folder in the shared build directory. Give only the final crate a
        // project-specific fingerprint, leaving dependencies shareable.
        .env(
            "CARGO_BUILD_BUILD_DIR",
            std::env::var_os("CARGO_BUILD_BUILD_DIR")
                .unwrap_or_else(|| "{cargo-cache-home}/edit".into()),
        )
        .args(["rustc", "--message-format=json", "--"])
        .arg(format!("-Cmetadata={}", manifest.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Cannot run cargo. Install Rust from https://rustup.rs")?;
    // Show progress while keeping the text for the report.
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let log = thread::spawn(move || {
        let mut log = String::new();
        for line in stderr.lines().map_while(Result::ok) {
            eprintln!("{line}");
            log.push_str(&line);
            log.push('\n');
        }
        log
    });
    let mut stdout = String::new();
    child.stdout.take().unwrap().read_to_string(&mut stdout)?;
    let success = child.wait()?.success();
    let log = log.join().unwrap_or_default();

    let mut diagnostics = String::new();
    let mut programs = Vec::new();
    let mut generated = Vec::new();
    for message in stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        if let Some(dir) = message["out_dir"].as_str() {
            generated.push(PathBuf::from(dir));
        }
        let ours = message["manifest_path"].as_str().map(Path::new) == Some(&manifest);
        if let Some(path) = message["executable"].as_str().filter(|_| ours) {
            programs.push((
                PathBuf::from(path),
                message["target"]["name"].as_str().unwrap().to_owned(),
            ));
        }
        let detail = &message["message"];
        let text = detail["rendered"].as_str().unwrap_or_default();
        if detail["level"] == "error" {
            if build.location["line"].is_null()
                && let Some(span) = detail["spans"]
                    .as_array()
                    .and_then(|s| s.iter().find(|v| v["is_primary"] == true))
            {
                build.location = json!({
                    "file": span["file_name"],
                    "line": span["line_start"],
                    "column": span["column_start"],
                });
            }
            diagnostics.push_str(text);
        } else if ours {
            eprint!("{text}");
        }
    }
    if !success {
        bail!(
            "{}",
            if diagnostics.is_empty() {
                log
            } else {
                diagnostics
            }
        )
    }
    ensure!(
        programs.len() == 1,
        "Expected one program in this project, found {}",
        programs.len()
    );
    let (program, name) = programs.remove(0);
    let mut paths = sources(&program.with_extension("d"))?;
    // Cargo also lists directory and absent-file watches from build scripts.
    // The generated files actually included in the binary are hashed below.
    paths.retain(|path| path.is_file());
    paths.extend([manifest.with_file_name("Cargo.lock"), manifest]);
    let private = dir.join("film");
    fs::copy(&program, &private)?;
    build.report["film"] = json!(name);
    build.complete(None);

    let request = dir.join("request.json");
    let job = Job {
        report: build.report.clone(),
        paths,
        generated,
        options,
        started,
    };
    fs::write(&request, serde_json::to_vec(&job)?)?;
    let mut command = Command::new(private.canonicalize()?);
    command.arg(request);
    Ok(command)
}

fn compile_and_run(build: &mut Build, options: Options, dir: &Path) -> Result<ExitCode> {
    let mut command = prepare(build, options, dir)?;
    build.step("execute");
    let status = command.status()?;
    if status.success() {
        return Ok(ExitCode::SUCCESS);
    }
    let recorded = read(&build.dir.join("report.json"))?;
    if recorded["sequence"] == build.report["sequence"] && recorded["status"] == "failed" {
        // The film already recorded and printed its diagnostic.
        return Ok(ExitCode::FAILURE);
    }
    bail!("Film process failed ({status})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_paths_may_contain_spaces() -> Result<()> {
        let file = std::env::temp_dir().join(format!("edit-deps-{}.d", std::process::id()));
        fs::write(&file, "/p/my\\ film: /p/src/main.rs /p/a\\ b/title.rs\n")?;
        let found = sources(&file)?;
        fs::remove_file(file)?;
        assert_eq!(
            found,
            [Path::new("/p/src/main.rs"), Path::new("/p/a b/title.rs")]
        );
        Ok(())
    }
}
