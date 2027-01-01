//! The film owns all Cairo state. Its private stdin socket is bidirectional so
//! user prints cannot corrupt packets. EOF ends the session and its decoders.
use crate::{
    Film,
    audio::{self, LiveMixer},
    ffmpeg::Process,
    media::{self, Assets},
    proxy,
    stage::{DecodedImages, Stage},
    state::Build,
};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::net::UnixStream,
    },
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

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

fn send(socket: &mut UnixStream, data: &[u8], error: bool) -> Result<()> {
    let len = i32::try_from(data.len())?;
    let mut header = [0u8; 4];
    header.copy_from_slice(&if error { -len } else { len }.to_le_bytes());
    socket.write_all(&header)?;
    socket.write_all(data)?;
    Ok(())
}

pub fn run(build: &mut Build, name: &str, film: fn() -> Film) -> Result<()> {
    let mut socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    tune_socket_buffers(&socket);
    let result = crate::guard(|| serve(build, name, film, &mut socket));
    if let Err(error) = &result {
        let _ = send(&mut socket, format!("{error:#}").as_bytes(), true);
    }
    result
}

const BUDGET: usize = 96 << 20;
const MAX_FRAMES: usize = 120;

#[derive(Default)]
struct Cache {
    entries: HashMap<(u8, u64), (u64, Arc<Vec<u8>>)>,
    order: VecDeque<((u8, u64), u64)>,
    tick: u64,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: (u8, u64)) -> Option<Arc<Vec<u8>>> {
        let tick = self.tick.wrapping_add(1);
        self.tick = tick;
        let entry = self.entries.get_mut(&key)?;
        entry.0 = tick;
        self.order.push_back((key, tick));
        Some(Arc::clone(&entry.1))
    }

    fn contains(&self, key: (u8, u64)) -> bool {
        self.entries.contains_key(&key)
    }

    fn insert(&mut self, key: (u8, u64), data: Arc<Vec<u8>>) {
        let tick = self.tick.wrapping_add(1);
        self.tick = tick;
        let len = data.len();
        if let Some((_, old)) = self.entries.insert(key, (tick, data)) {
            self.bytes -= old.len();
        }
        self.bytes += len;
        self.order.push_back((key, tick));
        while self.bytes > BUDGET || self.entries.len() > MAX_FRAMES {
            let Some((old_key, old_tick)) = self.order.pop_front() else {
                break;
            };
            if let Some(&(cur_tick, _)) = self.entries.get(&old_key)
                && cur_tick == old_tick
            {
                let (_, removed) = self.entries.remove(&old_key).unwrap();
                self.bytes -= removed.len();
            }
        }
        if self.order.len() > MAX_FRAMES * 8 {
            self.order
                .retain(|(k, t)| self.entries.get(k).is_some_and(|(ct, _)| ct == t));
        }
    }

    #[cfg(test)]
    fn frame(
        &mut self,
        build: &mut Build,
        stage: &mut Stage,
        kind: u8,
        index: u64,
    ) -> Result<Arc<Vec<u8>>> {
        let key = (kind, index);
        if let Some(hit) = self.get(key) {
            return Ok(hit);
        }
        let data = Arc::new(crate::guard(|| stage.compose_live_packet(build, index, kind))?);
        self.insert(key, Arc::clone(&data));
        Ok(data)
    }
}

struct SharedState {
    cache: Cache,
    in_flight: HashSet<(u8, u64)>,
    prefetch_kind: u8,
    prefetch_next: u64,
    prefetch_end: u64,
    generation: u64,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            cache: Cache::default(),
            in_flight: HashSet::new(),
            prefetch_kind: 0,
            prefetch_next: 0,
            prefetch_end: 0,
            generation: 0,
        }
    }
}

#[derive(Default)]
struct Audio {
    stream: Option<Process>,
    next: u64,
}

impl Audio {
    // Fallback continuous FFmpeg stream used only while background PCM cache is warming up.
    fn read(&mut self, plan: &Film, assets: &Assets, start: u64, chunk: u64) -> Result<Vec<u8>> {
        if self.stream.is_none() || self.next != start {
            self.stream = None;
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-v", "error", "-nostdin"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped());
            ensure!(
                audio::configure(&mut cmd, plan, assets, [start, plan.frames], true)?,
                "Silent film"
            );
            self.stream = Some(Process::start(&mut cmd)?);
        }
        let [n, d] = plan.rate;
        let sample = |f: u64| f as u128 * d as u128 * 48000 / n as u128;
        let end = (start + chunk).min(plan.frames);
        let bytes = (sample(end) - sample(start)) * 8;
        ensure!(bytes <= 8 << 20, "Audio block too large");
        let mut pcm = vec![0; bytes as usize];
        let mut process = self.stream.take().unwrap();
        if let Err(e) = process.child.stdout.as_mut().unwrap().read_exact(&mut pcm) {
            process.finish()?;
            return Err(e.into());
        }
        self.next = end;
        if end < plan.frames {
            self.stream = Some(process);
        }
        Ok(pcm)
    }
}

fn serve(build: &mut Build, name: &str, film: fn() -> Film, socket: &mut UnixStream) -> Result<()> {
    let plan = Arc::new(film().compile(name)?);
    let assets = Arc::new(media::load(&plan, &mut build.location)?);
    let decoded = Arc::new(DecodedImages::load(&plan, &assets)?);

    let mut stage = Stage::new_with_images(&plan, &assets, &decoded, false, 0)?;
    let max_edge = (stage.width.max(stage.height) as u32).min(960);
    let proxies = Arc::new(proxy::start(&plan, &assets, max_edge)?);
    let mixer = LiveMixer::start(&plan, &assets)?;
    stage.live(&proxies);

    let sound = mixer.is_some();
    let [n, d] = plan.rate;
    let chunk = ((n as f64 / d as f64 / 2.).ceil() as u64).max(1);
    let info = json!({
        "details": crate::monitor::details(&plan, &assets, [0, plan.frames]),
        "frames": plan.frames,
        "rate": plan.rate,
        "width": stage.width,
        "height": stage.height,
        "audio": sound,
        "chunk": chunk
    });
    send(socket, &serde_json::to_vec(&info)?, false)?;

    let mut reader = socket.try_clone()?;
    // Buffer multiple pipelined requests from the async server without stalling writes.
    let (tx, rx) = mpsc::sync_channel(16);
    thread::spawn(move || {
        let mut request = [0; 9];
        while reader.read_exact(&mut request).is_ok() {
            if tx
                .send((
                    request[0],
                    u64::from_le_bytes(request[1..].try_into().unwrap()),
                ))
                .is_err()
            {
                break;
            }
        }
    });

    let shared = Arc::new((Mutex::new(SharedState::default()), Condvar::new()));
    let shutdown = Arc::new(AtomicBool::new(false));
    let active_gen = Arc::new(AtomicU64::new(0));

    // Spawn parallel background lookahead workers AFTER sending startup metadata (0ms startup cost).
    let has_video = plan.all_scenes().any(|s| s.clip.is_some());
    let cpus = thread::available_parallelism().map_or(4, |p| p.get());
    let prefetch_workers = if plan.spans.iter().any(|s| s.video_layers > 0) {
        // One ordered lookahead stream avoids decoding each camera once per worker.
        1
    } else if has_video {
        (cpus / 2).clamp(2, 4)
    } else {
        cpus.saturating_sub(1).clamp(2, 6)
    };
    let mut workers = Vec::with_capacity(prefetch_workers);
    for _ in 0..prefetch_workers {
        let plan_w = Arc::clone(&plan);
        let assets_w = Arc::clone(&assets);
        let decoded_w = Arc::clone(&decoded);
        let proxies_w = Arc::clone(&proxies);
        let shared_w = Arc::clone(&shared);
        let stop_w = Arc::clone(&shutdown);
        let gen_w = Arc::clone(&active_gen);
        workers.push(thread::spawn(move || {
            let Ok(mut st) = Stage::new_with_images(&plan_w, &assets_w, &decoded_w, false, 2)
            else {
                return;
            };
            st.live(&proxies_w);
            let Ok(mut local_build) = Build::resume(json!({})) else {
                return;
            };
            loop {
                let task = {
                    let (lock, cv) = &*shared_w;
                    let mut guard = lock.lock().unwrap();
                    loop {
                        if stop_w.load(Ordering::Acquire) {
                            return;
                        }
                        let mut found = None;
                        while guard.prefetch_next < guard.prefetch_end {
                            let idx = guard.prefetch_next;
                            guard.prefetch_next += 1;
                            let key = (guard.prefetch_kind, idx);
                            if !guard.cache.contains(key) && !guard.in_flight.contains(&key) {
                                guard.in_flight.insert(key);
                                found = Some((key, guard.generation));
                                break;
                            }
                        }
                        if let Some(t) = found {
                            break t;
                        }
                        guard = cv.wait(guard).unwrap();
                    }
                };

                let ((kind, idx), task_gen) = task;
                // Bail immediately if a seek already invalidated this prefetch wave.
                let rendered = if gen_w.load(Ordering::Acquire) != task_gen
                    || stop_w.load(Ordering::Acquire)
                {
                    None
                } else {
                    crate::guard(|| st.compose_live_packet(&mut local_build, idx, kind))
                        .ok()
                        .map(Arc::new)
                };

                let (lock, cv) = &*shared_w;
                let mut guard = lock.lock().unwrap();
                guard.in_flight.remove(&(kind, idx));
                if let Some(packet) = rendered {
                    guard.cache.insert((kind, idx), packet);
                }
                cv.notify_all();
            }
        }));
    }

    let mut audio = Audio::default();
    let mut last_video: Option<(u8, u64)> = None;
    let mut released_proxies = false;
    let res = (|| -> Result<()> {
        while let Ok((kind, index)) = rx.recv() {
            ensure!(index < plan.frames && kind <= 3, "Invalid playback request");
            if kind == 3 {
                match crate::guard(|| stage.layer_hits(index)) {
                    Ok(bytes) => send(socket, &bytes, false)?,
                    Err(e) => send(socket, format!("{e:#}").as_bytes(), true)?,
                }
                continue;
            }
            if kind == 2 {
                let end = (index + chunk).min(plan.frames);
                let pcm = if let Some(bytes) = mixer.as_ref().and_then(|m| m.try_mix(index, end)) {
                    Ok(bytes)
                } else {
                    audio.read(&plan, &assets, index, chunk)
                };
                match pcm {
                    Ok(bytes) => send(socket, &bytes, false)?,
                    Err(e) => send(socket, format!("Frame {index}: {e:#}").as_bytes(), true)?,
                }
                continue;
            }

            let key = (kind, index);
            let is_sequential = last_video.is_some_and(|(lk, li)| {
                lk == kind && index >= li && index <= li + 8
            });
            last_video = Some(key);

            // Check cache hit or join an in-flight prefetch worker; otherwise render directly on main Stage.
            let existing = {
                let (lock, cv) = &*shared;
                let mut guard = lock.lock().unwrap();
                let hit = guard.cache.get(key);
                // Advance lookahead window and wake background workers.
                let ahead_start = index + 1;
                let ahead_end = (index + 33).min(plan.frames);
                if !is_sequential {
                    guard.generation = guard.generation.wrapping_add(1);
                    active_gen.store(guard.generation, Ordering::Release);
                    guard.prefetch_kind = kind;
                    guard.prefetch_next = ahead_start;
                    guard.prefetch_end = ahead_end;
                } else {
                    guard.prefetch_kind = kind;
                    if guard.prefetch_next < ahead_start {
                        guard.prefetch_next = ahead_start;
                    }
                    if ahead_end > guard.prefetch_end {
                        guard.prefetch_end = ahead_end;
                    }
                }
                cv.notify_all();

                if let Some(packet) = hit {
                    Some(Ok(packet))
                } else if guard.in_flight.contains(&key) {
                    // Wait briefly for the worker already rendering this exact frame.
                    while guard.in_flight.contains(&key) {
                        let (g, _) = cv
                            .wait_timeout(guard, Duration::from_millis(50))
                            .unwrap();
                        guard = g;
                    }
                    guard.cache.get(key).map(Ok)
                } else {
                    guard.in_flight.insert(key);
                    None
                }
            };

            let reply = if let Some(ready) = existing {
                ready
            } else {
                let rendered =
                    crate::guard(|| stage.compose_live_packet(build, index, kind)).map(Arc::new);
                let (lock, cv) = &*shared;
                let mut guard = lock.lock().unwrap();
                guard.in_flight.remove(&key);
                if let Ok(ref packet) = rendered {
                    guard.cache.insert(key, Arc::clone(packet));
                }
                cv.notify_all();
                rendered
            };

            match reply {
                Ok(bytes) => send(socket, &bytes, false)?,
                Err(e) => send(socket, format!("Frame {index}: {e:#}").as_bytes(), true)?,
            }
            if !released_proxies {
                released_proxies = true;
                proxies.release();
            }
        }
        Ok(())
    })();

    shutdown.store(true, Ordering::Release);
    shared.1.notify_all();
    for w in workers {
        let _ = w.join();
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scene;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn cache_separates_quality_and_evicts_old_pictures() -> Result<()> {
        static DRAWS: AtomicUsize = AtomicUsize::new(0);
        let plan = Film::new([64, 36], [24, 1])
            .scene(Scene::new("test", 180).draw(|_| {
                DRAWS.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }))
            .compile("test")?;
        let assets = Assets::default();
        let mut build = Build::resume(json!({}))?;
        let mut stage = Stage::new(&plan, &assets, false)?;
        let mut cache = Cache::default();
        for kind in [0, 1, 0] {
            let expected = if kind == 0 { 32 * 18 } else { 16 * 9 };
            assert_eq!(
                cache.frame(&mut build, &mut stage, kind, 0)?.len(),
                expected * 4 + 12
            );
        }
        assert_eq!(DRAWS.load(Ordering::Relaxed), 2);
        for i in 1..180 {
            cache.frame(&mut build, &mut stage, 0, i)?;
        }
        assert_eq!(cache.entries.len(), 120);
        assert_eq!(cache.bytes, 120 * (32 * 18 * 4 + 12));
        assert!(cache.contains((0, 60)));
        assert!(!cache.contains((0, 59)));
        Ok(())
    }
}
