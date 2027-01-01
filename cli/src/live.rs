//! Watch inputs with native OS events (FSEvents/inotify), replay captured rustc
//! directly for source-only edits, and bridge the film process over a tuned
//! full-duplex Unix socket.
use crate::compile::{self, DirectRustc};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use edit_film::host::Build;
use edit_server::live::{Publisher, Reply, RequestTx};
use notify::{Event, RecursiveMode, Watcher};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, SystemTime},
};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

type Inputs = BTreeMap<PathBuf, (SystemTime, u64)>;

fn tune_socket_buffers(stream: &UnixStream) {
    let fd = stream.as_raw_fd();
    for size in [2 << 20, 512 << 10, 256 << 10] {
        let val: libc::c_int = size;
        let ok_s = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                (&val as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        } == 0;
        let ok_r = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&val as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        } == 0;
        if ok_s && ok_r {
            break;
        }
    }
}

fn collect(paths: &[&str]) -> Inputs {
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
    for path in paths {
        visit(Path::new(path), &mut files);
    }
    files
}

fn inputs() -> Inputs {
    collect(&[
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        ".cargo",
        "src",
        "assets",
    ])
}

fn config_inputs() -> Inputs {
    collect(&["Cargo.toml", "Cargo.lock", "build.rs", ".cargo"])
}

fn is_relevant_event(event: &Event) -> bool {
    event.paths.iter().any(|p| {
        !p.components().any(|c| {
            let s = c.as_os_str();
            s == ".edit" || s == ".git" || s == "previews" || s == "output" || s == "target"
        })
    })
}

fn watch_tree(watcher: &mut impl Watcher) {
    let Ok(root) = Path::new(".").canonicalize() else {
        return;
    };
    let _ = watcher.watch(&root, RecursiveMode::NonRecursive);
    for name in ["Cargo.toml", "Cargo.lock", "build.rs"] {
        let p = root.join(name);
        if p.exists() {
            let _ = watcher.watch(&p, RecursiveMode::NonRecursive);
        }
    }
    for dir in ["src", "assets", ".cargo"] {
        let p = root.join(dir);
        if p.exists() {
            let _ = watcher.watch(&p, RecursiveMode::Recursive);
        }
    }
}

pub fn watch(publisher: Publisher) {
    let (ev_tx, ev_rx) = mpsc::channel::<()>();
    let handler = move |res: notify::Result<Event>| {
        if let Ok(event) = res
            && is_relevant_event(&event)
        {
            let _ = ev_tx.send(());
        }
    };
    // On macOS, KqueueWatcher delivers file saves in ~0.2ms (vs FSEvents 300-500ms coalescing).
    #[cfg(target_os = "macos")]
    let mut watcher = notify::KqueueWatcher::new(handler, notify::Config::default()).ok();
    #[cfg(not(target_os = "macos"))]
    let mut watcher = notify::recommended_watcher(handler).ok();

    if let Some(ref mut w) = watcher {
        watch_tree(w);
    }

    let mut previous: Option<Inputs> = None;
    let mut prev_config: Option<Inputs> = None;
    let mut cached_rustc: Option<DirectRustc> = None;
    let mut revision = 0u64;

    loop {
        let now = inputs();
        if previous.as_ref() != Some(&now) {
            // Skip debounce on initial cold startup; crisp 10ms grace period on live edits.
            if previous.is_some() {
                thread::sleep(Duration::from_millis(10));
                while ev_rx.try_recv().is_ok() {}
                if let Some(ref mut w) = watcher {
                    watch_tree(w);
                }
            }
            let snapshot = inputs();
            let cfg_snap = config_inputs();
            let allow_direct = prev_config.as_ref() == Some(&cfg_snap);
            if !allow_direct {
                cached_rustc = None;
            }
            revision += 1;
            let result = launch(revision, &mut cached_rustc);
            if snapshot != inputs() {
                continue;
            }
            previous = Some(snapshot);
            prev_config = Some(cfg_snap);
            match result {
                Ok((info, renderer)) => publisher.publish(info, renderer),
                Err(error) => {
                    eprintln!("Live preview: {error:#}");
                    publisher.failed(format!("{error:#}"));
                }
            }
            continue;
        }

        // Wait reactively for OS filesystem events (with fallback safety check).
        let wait = if watcher.is_some() {
            Duration::from_millis(500)
        } else {
            Duration::from_millis(50)
        };
        let _ = ev_rx.recv_timeout(wait);
        while ev_rx.try_recv().is_ok() {}
    }
}

enum Packet {
    Ok(Vec<u8>),
    Error(String),
}

fn read_packet(stream: &mut UnixStream) -> Result<Packet> {
    let mut header = [0; 4];
    stream
        .read_exact(&mut header)
        .context("Film process stopped")?;
    let size = i32::from_le_bytes(header);
    ensure!(size.unsigned_abs() <= 64 << 20, "Oversized film packet");
    let mut data = vec![0; size.unsigned_abs() as usize];
    stream.read_exact(&mut data)?;
    if size < 0 {
        Ok(Packet::Error(String::from_utf8_lossy(&data).into_owned()))
    } else {
        Ok(Packet::Ok(data))
    }
}

fn packet(stream: &mut UnixStream) -> Result<Vec<u8>> {
    match read_packet(stream)? {
        Packet::Ok(data) => Ok(data),
        Packet::Error(msg) => bail!("{msg}"),
    }
}

fn launch(revision: u64, cached_rustc: &mut Option<DirectRustc>) -> Result<(Value, RequestTx)> {
    let mut build = Build::resume(json!({"mode":"live", "checks":[]}))?;
    build.step("compile");
    let dir = build
        .dir
        .join(format!("live-{}-{revision}", std::process::id()));
    fs::create_dir_all(&dir)?;

    let cmd = if let Some(direct) = cached_rustc.as_ref() {
        match compile::prepare_direct(direct, &mut build, Default::default(), &dir) {
            Ok(res) => res,
            Err(()) => {
                *cached_rustc = None;
                let res = compile::prepare_with_capture(&mut build, Default::default(), &dir, true);
                res.map(|(c, cap)| {
                    if cap.is_some() {
                        *cached_rustc = cap;
                    }
                    c
                })
            }
        }
    } else {
        compile::prepare_with_capture(&mut build, Default::default(), &dir, true).map(|(c, cap)| {
            if let Some(cap) = cap {
                *cached_rustc = Some(cap);
            } else if let Some(name) = build.report["film"].as_str() {
                *cached_rustc = compile::load_captured(&build.dir, name);
            }
            c
        })
    };

    let (mut stream, child) = UnixStream::pair()?;
    tune_socket_buffers(&stream);
    tune_socket_buffers(&child);
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;

    let result = cmd.and_then(|mut cmd| {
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

    // Full-duplex async bridge: writer thread sends pipelined requests while
    // reader thread receives packets into Bytes with zero blocking-pool hops.
    let mut writer_stream = stream.try_clone()?;
    let mut reader_stream = stream;
    let (req_tx, mut req_rx) = tokio_mpsc::unbounded_channel::<(u8, u64, oneshot::Sender<Reply>)>();
    let (inflight_tx, inflight_rx) = mpsc::channel::<oneshot::Sender<Reply>>();

    thread::spawn(move || {
        while let Some((kind, frame, reply_tx)) = req_rx.blocking_recv() {
            let mut request = [kind; 9];
            request[1..].copy_from_slice(&frame.to_le_bytes());
            if inflight_tx.send(reply_tx).is_err() {
                break;
            }
            if writer_stream.write_all(&request).is_err() {
                break;
            }
        }
        // Signal EOF to the film process so it exits promptly on revision swap.
        let _ = writer_stream.shutdown(Shutdown::Write);
    });

    thread::spawn(move || {
        while let Ok(reply_tx) = inflight_rx.recv() {
            match read_packet(&mut reader_stream) {
                Ok(Packet::Ok(data)) => {
                    let _ = reply_tx.send(Ok(Bytes::from(data)));
                }
                Ok(Packet::Error(msg)) => {
                    // Recoverable per-frame error; keep the film connection alive.
                    let _ = reply_tx.send(Err(msg));
                }
                Err(e) => {
                    let _ = reply_tx.send(Err(format!("{e:#}")));
                    break;
                }
            }
        }
    });

    Ok((info, req_tx))
}
