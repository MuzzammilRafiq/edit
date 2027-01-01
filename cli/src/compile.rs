//! Build a project with Cargo, then run a private copy of its program.
//! A later build replaces Cargo's copy, so concurrent renders never share one.
//! Live sessions capture the leaf rustc invocation and replay it directly for
//! source-only edits to bypass Cargo overhead.
use anyhow::{Context, Result, bail, ensure};
use edit_film::host::{Build, Job, Options, read};
use serde_json::{Value, json};
use std::{
    env, fs,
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

/// Transparent RUSTC_WRAPPER that captures the leaf binary's rustc command for live replay.
pub fn rustc_wrapper(capture_path: &Path) -> Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    let rustc = args.next().context("Missing rustc path")?;
    let rustc_args: Vec<String> = args
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    let target_dir = env::var_os("EDIT_RUSTC_DIR").map(PathBuf::from);
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .and_then(|p| p.canonicalize().ok().or(Some(p)));
    let is_bin = rustc_args.iter().any(|a| a == "--crate-type=bin")
        || rustc_args
            .windows(2)
            .any(|w| w[0] == "--crate-type" && w[1] == "bin");
    let is_build_script = rustc_args.iter().any(|a| a == "--crate-name=build_script_build")
        || rustc_args
            .windows(2)
            .any(|w| w[0] == "--crate-name" && w[1] == "build_script_build");

    if is_bin && !is_build_script && target_dir.is_some() && target_dir == manifest_dir {
        let env_pairs: Vec<(String, String)> = env::vars()
            .filter(|(k, _)| {
                k != "RUSTC_WRAPPER"
                    && k != "EDIT_RUSTC_CAPTURE"
                    && k != "EDIT_RUSTC_DIR"
                    && k != "CARGO_MAKEFLAGS"
                    && (k.starts_with("CARGO")
                        || k.starts_with("RUST")
                        || k == "OUT_DIR"
                        || k == "PATH"
                        || k == "DYLD_FALLBACK_LIBRARY_PATH"
                        || k == "DYLD_LIBRARY_PATH"
                        || k == "LD_LIBRARY_PATH"
                        || k == "PKG_CONFIG_PATH")
            })
            .collect();
        let captured = json!({
            "rustc": rustc.to_string_lossy(),
            "args": rustc_args,
            "cwd": env::current_dir()?.to_string_lossy(),
            "env": env_pairs,
        });
        if let Ok(bytes) = serde_json::to_vec(&captured) {
            let tmp = capture_path.with_extension(format!("{}.tmp", std::process::id()));
            if fs::write(&tmp, bytes).is_ok() {
                let _ = fs::rename(tmp, capture_path);
            }
        }
    }

    let status = Command::new(&rustc)
        .args(&rustc_args)
        .env_remove("RUSTC_WRAPPER")
        .env_remove("EDIT_RUSTC_CAPTURE")
        .env_remove("EDIT_RUSTC_DIR")
        .status()?;
    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}

#[derive(Clone)]
pub struct DirectRustc {
    rustc: String,
    args: Vec<String>,
    cwd: PathBuf,
    env: Vec<(String, String)>,
    name: String,
    generated: Vec<PathBuf>,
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

fn finish_job(
    build: &mut Build,
    options: Options,
    dir: &Path,
    program: &Path,
    name: String,
    manifest: PathBuf,
    generated: Vec<PathBuf>,
    started: std::time::SystemTime,
) -> Result<Command> {
    let mut paths = sources(&program.with_extension("d"))?;
    paths.retain(|path| path.is_file());
    paths.extend([manifest.with_file_name("Cargo.lock"), manifest]);
    let private = dir.join("film");
    fs::copy(program, &private)?;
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

/// Replay captured leaf rustc invocation directly (skipping Cargo startup overhead).
/// Returns Ok(Ok(cmd)) on success, Ok(Err(diag)) on a normal Rust compile error,
/// or Err(()) when caller should fall back to full `cargo rustc`.
pub fn prepare_direct(
    cached: &DirectRustc,
    build: &mut Build,
    options: Options,
    dir: &Path,
) -> std::result::Result<Result<Command>, ()> {
    let started = std::time::SystemTime::now();
    let private = dir.join("film");
    let mut args = Vec::with_capacity(cached.args.len() + 4);
    let mut skip_next = false;
    let mut has_json_err = false;
    for a in &cached.args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a == "--out-dir" || a == "-o" {
            skip_next = true;
            continue;
        }
        if a.starts_with("--out-dir=") || a.starts_with("-o=") {
            continue;
        }
        if a.starts_with("--emit=") {
            args.push("--emit=link".into());
            continue;
        }
        if a.starts_with("--error-format=") {
            has_json_err = true;
            args.push("--error-format=json".into());
            continue;
        }
        args.push(a.clone());
    }
    if !has_json_err {
        args.push("--error-format=json".into());
    }
    args.push("-o".into());
    args.push(private.to_string_lossy().into_owned());

    let mut cmd = Command::new(&cached.rustc);
    cmd.args(&args)
        .current_dir(&cached.cwd)
        .env_clear()
        .envs(cached.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let Ok(output) = cmd.output() else {
        return Err(());
    };

    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut diagnostics = String::new();
    let mut saw_error_json = false;
    for line in stderr.lines() {
        if let Ok(detail) = serde_json::from_str::<Value>(line) {
            let text = detail["rendered"].as_str().unwrap_or_default();
            if detail["level"] == "error" {
                saw_error_json = true;
                diagnostics.push_str(text);
            } else if !text.is_empty() {
                eprint!("{text}");
            }
        }
    }

    if !output.status.success() {
        if saw_error_json && !diagnostics.is_empty() {
            return Ok(Err(anyhow::anyhow!("{diagnostics}")));
        }
        // Unexpected rustc/environment failure (e.g. missing dep rlib) -> fall back to Cargo.
        return Err(());
    }

    if !private.is_file() {
        return Err(());
    }

    build.report["film"] = json!(cached.name);
    build.complete(None);
    let request = dir.join("request.json");
    let job = Job {
        report: build.report.clone(),
        paths: Vec::new(),
        generated: cached.generated.clone(),
        options,
        started,
    };
    let res = (|| -> Result<Command> {
        fs::write(&request, serde_json::to_vec(&job)?)?;
        let mut command = Command::new(private.canonicalize()?);
        command.arg(request);
        Ok(command)
    })();
    Ok(res)
}

pub fn prepare(build: &mut Build, options: Options, dir: &Path) -> Result<Command> {
    // Also capture leaf rustc args during check/preview/export so subsequent `edit play`
    // sessions hit DirectRustc on the very first live edit.
    let (cmd, _) = prepare_with_capture(build, options, dir, true)?;
    Ok(cmd)
}

pub fn load_captured(dir: &Path, name: &str) -> Option<DirectRustc> {
    let bytes = fs::read(dir.join("rustc-capture.json")).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let rustc = v["rustc"].as_str()?.to_owned();
    let args = v["args"]
        .as_array()?
        .iter()
        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
        .collect::<Vec<_>>();
    let cwd = PathBuf::from(v["cwd"].as_str()?);
    let env = v["env"]
        .as_array()?
        .iter()
        .filter_map(|pair| {
            let a = pair.as_array()?;
            Some((a.first()?.as_str()?.to_owned(), a.get(1)?.as_str()?.to_owned()))
        })
        .collect::<Vec<_>>();
    Some(DirectRustc {
        rustc,
        args,
        cwd,
        env,
        name: name.to_owned(),
        generated: Vec::new(),
    })
}

pub fn prepare_with_capture(
    build: &mut Build,
    options: Options,
    dir: &Path,
    capture_direct: bool,
) -> Result<(Command, Option<DirectRustc>)> {
    let started = std::time::SystemTime::now();
    let manifest = Path::new("Cargo.toml").canonicalize()?;
    let manifest_dir = manifest.parent().unwrap_or_else(|| Path::new("."));
    let capture_file = build.dir.join("rustc-capture.json");

    let mut cmd = cargo();
    cmd.env(
        "CARGO_BUILD_BUILD_DIR",
        std::env::var_os("CARGO_BUILD_BUILD_DIR")
            .unwrap_or_else(|| "{cargo-cache-home}/edit".into()),
    );
    if capture_direct
        && let Ok(exe) = env::current_exe()
    {
        cmd.env("RUSTC_WRAPPER", exe)
            .env("EDIT_RUSTC_CAPTURE", &capture_file)
            .env("EDIT_RUSTC_DIR", manifest_dir);
    }

    let mut child = cmd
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

    let direct = if capture_direct
        && let Ok(bytes) = fs::read(&capture_file)
        && let Ok(v) = serde_json::from_slice::<Value>(&bytes)
    {
        let rustc = v["rustc"].as_str().map(ToOwned::to_owned);
        let args = v["args"].as_array().map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                .collect::<Vec<_>>()
        });
        let cwd = v["cwd"].as_str().map(PathBuf::from);
        let env = v["env"].as_array().map(|arr| {
            arr.iter()
                .filter_map(|pair| {
                    let a = pair.as_array()?;
                    Some((a.first()?.as_str()?.to_owned(), a.get(1)?.as_str()?.to_owned()))
                })
                .collect::<Vec<_>>()
        });
        match (rustc, args, cwd, env) {
            (Some(rustc), Some(args), Some(cwd), Some(env)) => Some(DirectRustc {
                rustc,
                args,
                cwd,
                env,
                name: name.clone(),
                generated: generated.clone(),
            }),
            _ => None,
        }
    } else {
        None
    };

    let command = finish_job(
        build,
        options,
        dir,
        &program,
        name,
        manifest,
        generated,
        started,
    )?;
    Ok((command, direct))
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
