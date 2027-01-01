use crate::{
    audio,
    libav::PixFmt,
    media::{self, Assets},
    plan::Plan,
    stage::{DecodedImages, Stage},
    state::{Build, Snapshot},
};
use anyhow::{Context, Result, ensure};
use cairo::{Format, ImageSurface};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

fn has_videotoolbox() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return false;
        }
        Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout).contains("h264_videotoolbox")
            })
    })
}

/// Zero-copy Cairo surface backing buffer that automatically recycles on Drop.
struct ReusableBuf {
    buf: Option<Vec<u8>>,
    recycle: mpsc::Sender<Vec<u8>>,
}

impl AsRef<[u8]> for ReusableBuf {
    fn as_ref(&self) -> &[u8] {
        self.buf.as_ref().unwrap()
    }
}

impl AsMut<[u8]> for ReusableBuf {
    fn as_mut(&mut self) -> &mut [u8] {
        self.buf.as_mut().unwrap()
    }
}

impl Drop for ReusableBuf {
    fn drop(&mut self) {
        if let Some(buf) = self.buf.take() {
            let _ = self.recycle.send(buf);
        }
    }
}

fn verify(path: &Path, count: u64, audio: bool) -> Result<()> {
    let info = media::inspect(path, true)?;
    let streams = info["streams"].as_array().context("Missing streams")?;
    let stream = |kind: &str| streams.iter().find(|s| s["codec_type"] == kind);
    let video = stream("video").context("Missing video stream")?;
    let observed = video["nb_read_packets"]
        .as_str()
        .or_else(|| video["nb_read_frames"].as_str())
        .and_then(|s| s.parse::<u64>().ok());
    ensure!(
        observed == Some(count),
        "Incomplete render, expected {count} frames"
    );
    let sound = stream("audio");
    ensure!(sound.is_some() == audio, "Unexpected audio stream layout");
    if let Some(sound) = sound {
        let duration = |s: &serde_json::Value| -> Result<f64> {
            Ok(s["duration"]
                .as_str()
                .context("Missing duration")?
                .parse()?)
        };
        ensure!(
            (duration(sound)? - duration(video)?).abs() < 0.06,
            "Audio and video durations differ"
        );
    }
    Ok(())
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn movie(
    build: &mut Build,
    canvas: &Stage,
    decoded: &DecodedImages,
    plan: &Plan,
    assets: &Assets,
    snapshot: &Snapshot,
    range: [u64; 2],
    delivery: bool,
) -> Result<()> {
    build.step("render");
    let dir = Path::new(if delivery { "output" } else { "previews" });
    fs::create_dir_all(dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let id = format!("{}-{}-{stamp}", plan.name, &snapshot.fingerprint[..8]);
    let stage = Staged(dir.join(format!(".{id}.mp4")));
    let [n, d] = plan.rate;
    let [start, end] = range;
    let total_frames = end - start;
    let has_video = plan.all_scenes().any(|s| s.clip.is_some());

    // Hybrid encoder choice measured on Apple Silicon:
    // - Half-size previews: libx264 ultrafast (~4x faster than VideoToolbox at 540p).
    // - Full-size pure-graphics exports: VideoToolbox offloads encode to Media Engine so all
    //   CPU cores stay 100% on parallel Cairo rendering.
    // - Full-size video exports: libx264 veryfast (~1.9x faster & 21% smaller than VT, portable).
    let use_vt = delivery
        && !has_video
        && has_videotoolbox()
        && canvas.width >= 320
        && canvas.height >= 240
        && total_frames >= 16;
    let pix_fmt = if use_vt { PixFmt::Nv12 } else { PixFmt::Yuv420p };
    let ffmpeg_in_fmt = if use_vt { "nv12" } else { "yuv420p" };

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pixel_format",
        ffmpeg_in_fmt,
        "-video_size",
        &format!("{}x{}", canvas.width, canvas.height),
        "-framerate",
        &format!("{n}/{d}"),
        "-i",
        "pipe:0",
    ]);
    let audio = audio::configure(&mut cmd, plan, assets, range, false)?;
    if use_vt {
        cmd.args([
            "-c:v",
            "h264_videotoolbox",
            "-pix_fmt",
            "yuv420p",
            "-profile:v",
            "high",
            "-realtime",
            "0",
            "-q:v",
            "75",
            "-movflags",
            "+faststart",
        ]);
    } else {
        cmd.args([
            "-c:v",
            "libx264",
            "-preset",
            if delivery { "veryfast" } else { "ultrafast" },
            "-pix_fmt",
            "yuv420p",
            "-crf",
            if delivery { "16" } else { "21" },
            "-movflags",
            "+faststart",
        ]);
    }
    // Both direct YUV and Cairo output use the same limited-range 601 matrix.
    cmd.args(["-colorspace", "smpte170m", "-color_range", "tv"]);
    let mut encoder = crate::ffmpeg::Process::start(cmd.arg(&stage.0).stdin(Stdio::piped()))?;

    let frame_bytes = (canvas.width as usize) * (canvas.height as usize) * 3 / 2;
    let bgra_bytes = (canvas.width as usize) * (canvas.height as usize) * 4;
    let cpus = thread::available_parallelism().map_or(4, |p| p.get());

    if total_frames <= 2 {
        let mut input = encoder.child.stdin.take().unwrap();
        let mut buf = vec![0u8; frame_bytes];
        for scene in &plan.scenes {
            build.location["scene"] = json!(scene.id);
            for index in scene.start.max(start)..scene.end.min(end) {
                canvas.render_yuv_into(build, index, pix_fmt, &mut buf)?;
                if let Err(error) = input.write_all(&buf) {
                    drop(input);
                    encoder.finish()?;
                    return Err(error.into());
                }
            }
        }
        drop(input);
    } else {
        // Persistent ordered writer thread overlaps encoding with per-scene optimal pipelines.
        let (frame_tx, frame_rx) = mpsc::channel::<(u64, Vec<u8>)>();
        let (recycle_tx, recycle_rx) = mpsc::channel::<Vec<u8>>();
        let recycle_rx = Mutex::new(recycle_rx);
        let window_gate = (Mutex::new(start), Condvar::new());
        let abort = AtomicBool::new(false);
        let first_error: Mutex<Option<(u64, String, anyhow::Error)>> = Mutex::new(None);
        let write_err: Mutex<Option<std::io::Error>> = Mutex::new(None);
        let mut input = encoder.child.stdin.take().unwrap();

        let record_err = |idx: u64, scene_id: String, err: anyhow::Error| {
            let mut slot = first_error.lock().unwrap();
            if slot.as_ref().is_none_or(|(prev, _, _)| idx < *prev) {
                *slot = Some((idx, scene_id, err));
            }
            abort.store(true, Ordering::Release);
            window_gate.1.notify_all();
        };

        thread::scope(|s| {
            let write_err_ref = &write_err;
            let abort_writer = &abort;
            let gate_writer = &window_gate;
            let writer = s.spawn(move || {
                let mut pending: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
                let mut next_write = start;
                while next_write < end {
                    let Ok((idx, data)) = frame_rx.recv() else {
                        break;
                    };
                    pending.insert(idx, data);
                    while let Some(buf) = pending.remove(&next_write) {
                        if let Err(e) = input.write_all(&buf) {
                            *write_err_ref.lock().unwrap() = Some(e);
                            abort_writer.store(true, Ordering::Release);
                            gate_writer.1.notify_all();
                            return;
                        }
                        let _ = recycle_tx.send(buf);
                        next_write += 1;
                        let mut cur = gate_writer.0.lock().unwrap();
                        *cur = next_write;
                        gate_writer.1.notify_all();
                    }
                }
            });

            // A span ends at a cut or layer boundary. Bare cuts can still go
            // straight to YUV even when a title covers part of the same scene.
            for span in &plan.spans {
                let scene = &plan.scenes[span.scene];
                if abort.load(Ordering::Acquire) {
                    break;
                }
                let s_start = span.start.max(start);
                let s_end = span.end.min(end);
                if s_start >= s_end {
                    continue;
                }
                let s_frames = s_end - s_start;
                let direct_video = canvas.clip_fills_canvas(scene);

                let composite = scene.draw.is_some() || !span.layers.is_empty();
                canvas.retain_layers(span);
                // Keep one ordered cursor per active movie. Dispatching consecutive
                // frames to different workers would decode every GOP repeatedly.
                let mut direct = if direct_video && !composite {
                    canvas.open_scene_decoder(scene, pix_fmt, 0)
                } else {
                    None
                };
                if direct.is_some() || span.video_layers > 0 {
                    let window_limit = ((64 << 20) / frame_bytes).clamp(2, 16) as u64;
                    let mut failed = false;
                    for idx in s_start..s_end {
                        if abort.load(Ordering::Acquire) {
                            break;
                        }
                        {
                            let mut written = window_gate.0.lock().unwrap();
                            while idx >= *written + window_limit && !abort.load(Ordering::Acquire) {
                                written = window_gate.1.wait(written).unwrap();
                            }
                            if abort.load(Ordering::Acquire) {
                                break;
                            }
                        }
                        let mut buf = recycle_rx
                            .lock()
                            .unwrap()
                            .try_recv()
                            .unwrap_or_else(|_| vec![0u8; frame_bytes]);
                        buf.resize(frame_bytes, 0);
                        let ready = direct.as_mut().is_some_and(|(dec, rate)| {
                            let c = scene.clip.as_ref().unwrap();
                            let local = idx - scene.start;
                            let seconds = (c.from as f64 + local as f64 * c.speed) * d as f64 / n as f64;
                            let src_idx = (seconds * rate[0] as f64 / rate[1] as f64 + 1e-7).floor() as u64;
                            dec.read_into(src_idx, &mut buf, canvas.width)
                        });
                        if ready {
                            if frame_tx.send((idx, buf)).is_err() {
                                break;
                            }
                        } else {
                            match crate::guard(|| {
                                canvas.render_yuv_into(build, idx, pix_fmt, &mut buf)
                            }) {
                                Ok(()) => {
                                    if frame_tx.send((idx, buf)).is_err() {
                                        break;
                                    }
                                }
                                Err(e) => {
                                    record_err(idx, scene.id.clone(), e);
                                    failed = true;
                                    break;
                                }
                            }
                        }
                    }
                    if failed {
                        break;
                    }
                    continue;
                }

                // Case 2: Video clip + Cairo draw overlay (pipeline sequential decode -> parallel Cairo+YUV).
                if direct_video && composite && s_frames >= 4
                    && let Some((mut dec, rate)) = canvas.open_scene_decoder(scene, PixFmt::Bgra, 0)
                {
                    let c = scene.clip.as_ref().unwrap();
                    let w = canvas.width;
                    let h = canvas.height;
                    let overlay_workers = (cpus.saturating_sub(2)).clamp(2, 5).min(s_frames as usize);
                    let window_limit = (overlay_workers * 2 + 6) as u64;
                    let (raw_tx, raw_rx) = mpsc::sync_channel::<(u64, Vec<u8>)>(overlay_workers * 2);
                    let raw_rx = Mutex::new(raw_rx);
                    let (bgra_rec_tx, bgra_rec_rx) = mpsc::channel::<Vec<u8>>();

                    thread::scope(|sc| {
                        let mut handles = Vec::with_capacity(overlay_workers);
                        for _ in 0..overlay_workers {
                            let tx = frame_tx.clone();
                            let raw_rx_ref = &raw_rx;
                            let rec_yuv_ref = &recycle_rx;
                            let bgra_tx = bgra_rec_tx.clone();
                            let abort_ref = &abort;
                            let err_fn = &record_err;
                            let scene_id = scene.id.clone();
                            handles.push(sc.spawn(move || {
                                let st = match Stage::new_with_images(plan, assets, decoded, delivery, 1) {
                                    Ok(st) => st,
                                    Err(e) => {
                                        err_fn(s_start, scene_id, e);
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
                                    let job = raw_rx_ref.lock().unwrap().recv();
                                    let Ok((idx, bgra_vec)) = job else {
                                        break;
                                    };
                                    let mut yuv_buf = rec_yuv_ref
                                        .lock()
                                        .unwrap()
                                        .try_recv()
                                        .unwrap_or_else(|_| vec![0u8; frame_bytes]);
                                    let backing = ReusableBuf {
                                        buf: Some(bgra_vec),
                                        recycle: bgra_tx.clone(),
                                    };
                                    let res = crate::guard(|| {
                                        let mut surface = ImageSurface::create_for_data(
                                            backing,
                                            Format::ARgb32,
                                            w,
                                            h,
                                            w * 4,
                                        )?;
                                        st.overlay_and_convert_yuv(
                                            &mut surface,
                                            &mut local_build,
                                            idx,
                                            pix_fmt,
                                            &mut yuv_buf,
                                        )
                                    });
                                    match res {
                                        Ok(()) => {
                                            if tx.send((idx, yuv_buf)).is_err() {
                                                return;
                                            }
                                        }
                                        Err(e) => {
                                            err_fn(idx, scene_id.clone(), e);
                                            return;
                                        }
                                    }
                                }
                            }));
                        }

                        // Sequential libav decoder feeds raw BGRA frames into the overlay pool.
                        let stride = w * 4;
                        for idx in s_start..s_end {
                            if abort.load(Ordering::Acquire) {
                                break;
                            }
                            {
                                let mut written = window_gate.0.lock().unwrap();
                                while idx >= *written + window_limit && !abort.load(Ordering::Acquire) {
                                    written = window_gate.1.wait(written).unwrap();
                                }
                                if abort.load(Ordering::Acquire) {
                                    break;
                                }
                            }
                            let mut bgra = bgra_rec_rx
                                .try_recv()
                                .unwrap_or_else(|_| vec![0u8; bgra_bytes]);
                            bgra.resize(bgra_bytes, 0);
                            let local = idx - scene.start;
                            let seconds =
                                (c.from as f64 + local as f64 * c.speed) * d as f64 / n as f64;
                            let src_idx =
                                (seconds * rate[0] as f64 / rate[1] as f64 + 1e-7).floor() as u64;
                            if !dec.read_into(src_idx, &mut bgra, stride) {
                                // Fallback to general Stage path on decode anomaly.
                                let mut local_build = Build::resume(json!({})).unwrap();
                                let mut yuv_buf = recycle_rx
                                    .lock()
                                    .unwrap()
                                    .try_recv()
                                    .unwrap_or_else(|_| vec![0u8; frame_bytes]);
                                match crate::guard(|| {
                                    canvas.render_yuv_into(&mut local_build, idx, pix_fmt, &mut yuv_buf)
                                }) {
                                    Ok(()) => {
                                        let _ = frame_tx.send((idx, yuv_buf));
                                    }
                                    Err(e) => {
                                        record_err(idx, scene.id.clone(), e);
                                        break;
                                    }
                                }
                                continue;
                            }
                            if raw_tx.send((idx, bgra)).is_err() {
                                break;
                            }
                        }
                        drop(raw_tx);
                        drop(bgra_rec_tx);
                        for h in handles {
                            let _ = h.join();
                        }
                    });
                    continue;
                }

                // Case 3: Pure Cairo or custom Frame::video scene (parallel work-stealing workers).
                let max_workers = if use_vt || !delivery {
                    cpus.min(8)
                } else {
                    cpus.saturating_sub(1).clamp(1, 7)
                };
                let workers = max_workers.min(s_frames as usize);
                let chunk_size: u64 = 2;
                let window_limit = (workers * 2 + 4) as u64;
                let next_claim = AtomicU64::new(s_start);

                thread::scope(|sc| {
                    let mut handles = Vec::with_capacity(workers);
                    for _ in 0..workers {
                        let tx = frame_tx.clone();
                        let gate_ref = &window_gate;
                        let claim_ref = &next_claim;
                        let abort_ref = &abort;
                        let recycle_ref = &recycle_rx;
                        let err_fn = &record_err;
                        let scene_id = scene.id.clone();
                        handles.push(sc.spawn(move || {
                            let st = match Stage::new_with_images(plan, assets, decoded, delivery, 2) {
                                Ok(st) => st,
                                Err(e) => {
                                    err_fn(s_start, scene_id, e);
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
                                let chunk_start = claim_ref.fetch_add(chunk_size, Ordering::Relaxed);
                                if chunk_start >= s_end {
                                    break;
                                }
                                let chunk_end = (chunk_start + chunk_size).min(s_end);
                                for idx in chunk_start..chunk_end {
                                    if abort_ref.load(Ordering::Acquire) {
                                        return;
                                    }
                                    {
                                        let mut written = gate_ref.0.lock().unwrap();
                                        while idx >= *written + window_limit
                                            && !abort_ref.load(Ordering::Acquire)
                                        {
                                            written = gate_ref.1.wait(written).unwrap();
                                        }
                                        if abort_ref.load(Ordering::Acquire) {
                                            return;
                                        }
                                    }
                                    let mut buf = recycle_ref
                                        .lock()
                                        .unwrap()
                                        .try_recv()
                                        .unwrap_or_else(|_| vec![0u8; frame_bytes]);
                                    let rendered = crate::guard(|| {
                                        st.render_yuv_into(&mut local_build, idx, pix_fmt, &mut buf)
                                    });
                                    match rendered {
                                        Ok(()) => {
                                            if tx.send((idx, buf)).is_err() {
                                                return;
                                            }
                                        }
                                        Err(e) => {
                                            err_fn(idx, scene_id.clone(), e);
                                            return;
                                        }
                                    }
                                }
                            }
                        }));
                    }
                    for h in handles {
                        let _ = h.join();
                    }
                });
            }

            drop(frame_tx);
            let _ = writer.join();
        });

        if let Some((idx, scene_id, err)) = first_error.into_inner().unwrap() {
            if !scene_id.is_empty() {
                build.location = json!({"frame": idx, "scene": scene_id});
            }
            return Err(err);
        }
        if let Some(err) = write_err.into_inner().unwrap() {
            encoder.finish()?;
            return Err(err.into());
        }
    }

    encoder.finish()?;
    build.step("verify");
    verify(&stage.0, total_frames, audio)?;
    if delivery {
        ensure!(
            snapshot.unchanged(plan)?,
            "Film inputs changed during export"
        );
        let output = dir.join(format!("{id}.mp4"));
        fs::rename(&stage.0, &output)?;
        build.report["output"] = json!(output);
    } else {
        build.step("publish");
        let details = crate::monitor::details(plan, assets, range);
        build.publish(plan, snapshot, &stage.0, details)?;
    }
    if let Some(path) = build.report["output"].as_str() {
        println!("{}", Path::new(path).canonicalize()?.display());
    }
    Ok(())
}
