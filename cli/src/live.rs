//! Watch inputs independently of playback. A failed build leaves the last good
//! process and its sockets alive. Live jobs never publish review reports.
use crate::compile;
use anyhow::{Context, Result, bail, ensure};
use edit_film::host::Build;
use edit_server::live::{Publisher, Request};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, SystemTime},
};

type Inputs = BTreeMap<PathBuf, (SystemTime, u64)>;

fn inputs() -> Inputs {
    fn visit(path: &Path, files: &mut Inputs) {
        let Ok(meta) = path.symlink_metadata() else {
            return;
        };
        if meta.is_dir() {
            if let Ok(entries) = path.read_dir() {
                for entry in entries.flatten() {
                    visit(&entry.path(), files);
                }
            }
        } else if let Ok(time) = meta.modified() {
            files.insert(path.to_owned(), (time, meta.len()));
        }
    }
    let mut files = Inputs::new();
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        ".cargo",
        "src",
        "assets",
    ] {
        visit(Path::new(path), &mut files);
    }
    files
}

pub fn watch(publisher: Publisher) {
    let mut previous = None;
    let mut revision = 0;
    loop {
        let now = inputs();
        if previous.as_ref() != Some(&now) {
            thread::sleep(Duration::from_millis(120));
            let snapshot = inputs();
            revision += 1;
            let result = launch(revision);
            if snapshot != inputs() {
                continue;
            }
            previous = Some(snapshot);
            match result {
                Ok((info, renderer)) => publisher.publish(info, renderer),
                Err(error) => {
                    eprintln!("Live preview: {error:#}");
                    publisher.failed(format!("{error:#}"));
                }
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
}

fn packet(stream: &mut UnixStream) -> Result<Vec<u8>> {
    let mut header = [0; 4];
    stream
        .read_exact(&mut header)
        .context("Film process stopped")?;
    let size = i32::from_le_bytes(header);
    ensure!(size.unsigned_abs() <= 64 << 20, "Oversized film packet");
    let mut data = vec![0; size.unsigned_abs() as usize];
    stream.read_exact(&mut data)?;
    if size < 0 {
        bail!("{}", String::from_utf8_lossy(&data));
    }
    Ok(data)
}

fn launch(revision: u64) -> Result<(Value, Arc<Request>)> {
    let mut build = Build::resume(json!({"mode":"live", "checks":[]}))?;
    build.step("compile");
    let dir = build
        .dir
        .join(format!("live-{}-{revision}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let (mut stream, child) = UnixStream::pair()?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let result = compile::prepare(&mut build, Default::default(), &dir).and_then(|mut cmd| {
        Ok(cmd
            .stdin(Stdio::from(OwnedFd::from(child)))
            .stdout(Stdio::inherit())
            .spawn()?)
    });
    let mut process = result.inspect_err(|_| {
        let _ = fs::remove_dir_all(&dir);
    })?;
    thread::spawn(move || {
        let _ = process.wait();
    });
    // Once the film has read the job, Unix keeps its mapped binary alive.
    // Unlink now so stopping the monitor cannot strand a copy per session.
    let startup = packet(&mut stream);
    let _ = fs::remove_dir_all(dir);
    let mut info: Value = serde_json::from_slice(&startup?)?;
    info["revision"] = json!(revision);
    let stream = Mutex::new(stream);
    let exchange = move |kind: u8, frame: u64| -> Result<Vec<u8>> {
        let mut socket = stream.lock().unwrap();
        let mut request = [kind; 9];
        request[1..].copy_from_slice(&frame.to_le_bytes());
        socket.write_all(&request)?;
        packet(&mut socket)
    };
    Ok((
        info,
        Arc::new(move |kind, frame| exchange(kind, frame).map_err(|e| format!("{e:#}"))),
    ))
}
