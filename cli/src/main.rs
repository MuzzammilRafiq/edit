//! The `edit` command. It creates projects, builds them with Cargo and plays previews.
mod compile;
mod init;
mod live;

use anyhow::{Context, Result, bail, ensure};
use edit_film::host::{Build, Options, probe};
use serde_json::json;
use std::{env, path::PathBuf, process::ExitCode};

const USAGE: &str = "\
Make videos by directing a coding agent.

  edit init NAME [FILE...]     Create a project, optionally from video, sound, images or fonts
  edit guide                   Explain how to write a film
  edit probe FILE...           Show size, frame rate, duration and sound

Inside a project:
  edit play [--port=N]         Watch and run this trusted film for live playback
  edit play --files [--port=N] Serve only completed files in previews/
  edit check                   Build the film and check timing, files and scene edges
  edit stills [--at=0,24]      Save frames as PNG files to look at
  edit preview [--range=A:B]   Publish a verified half-size video
  edit export                  Render the full-size video into output/

stills, preview and export accept --scene=ID or --range=START:END. The end is exclusive.
export accepts --require-previewed, which refuses if the film changed since its last full preview.
";

fn main() -> Result<ExitCode> {
    if let Some(capture) = env::var_os("EDIT_RUSTC_CAPTURE") {
        return compile::rustc_wrapper(capture.as_ref());
    }
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "help".into());
    let args = args.collect::<Vec<_>>();
    match mode.as_str() {
        "help" | "--help" | "-h" => print!("{USAGE}"),
        "--version" | "-V" => println!("edit {}", env!("CARGO_PKG_VERSION")),
        "guide" => print!("{}", include_str!("../../library/guides/films.md")),
        "init" => {
            let (name, sources) = args.split_first().context("Expected a project name")?;
            init::create(name.as_ref(), sources)?;
        }
        "probe" => {
            ensure!(!args.is_empty(), "Expected a media file");
            let mut results = args
                .iter()
                .map(|p| probe(p.as_ref()))
                .collect::<Result<Vec<_>>>()?;
            let value = if results.len() == 1 {
                results.remove(0)
            } else {
                json!(results)
            };
            println!("{value:#}");
        }
        "play" => {
            let mut files = false;
            let mut port = None;
            for flag in args {
                if flag == "--files" && !files {
                    files = true;
                } else if let Some(value) = flag.strip_prefix("--port=")
                    && port.is_none()
                {
                    port = Some(
                        value
                            .parse()
                            .with_context(|| format!("Invalid argument {flag}"))?,
                    );
                } else {
                    bail!("Invalid argument {flag}");
                }
            }
            let root = project()?;
            env::set_current_dir(&root)?;
            edit_server::play(root, port, (!files).then_some(live::watch))?;
        }
        "check" | "stills" | "preview" | "export" => {
            let options = Options::parse(&mode, args)?;
            env::set_current_dir(project()?)?;
            let mut build = Build::start(&mode)?;
            let result = compile::launch(&mut build, options);
            if let Err(error) = &result {
                build.finish(Some(error))?;
            }
            return result;
        }
        _ => bail!("Unknown command {mode}\n\n{USAGE}"),
    }
    Ok(ExitCode::SUCCESS)
}

/// Only projects created for Edit carry the manifest marker.
fn project() -> Result<PathBuf> {
    env::current_dir()?
        .ancestors()
        .find(|dir| {
            std::fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|s| {
                s.lines()
                    .any(|line| line.trim() == "[package.metadata.edit]")
            })
        })
        .map(PathBuf::from)
        .context("No Edit project here. Create one with `edit init NAME`")
}
