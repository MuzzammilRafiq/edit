//! One independent FFmpeg input per segment for export/fallback, plus an
//! FFmpeg-filled 48 kHz stereo f32 PCM cache for sub-millisecond live seeks.
use crate::ffmpeg::Process;
use crate::media::Assets;
use crate::plan::{Plan, Sound};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::Write,
    fs::{self, File},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, RwLock, mpsc},
    thread,
    time::Duration,
};

pub fn configure(
    cmd: &mut Command,
    plan: &Plan,
    assets: &Assets,
    [start, end]: [u64; 2],
    live: bool,
) -> Result<bool> {
    let [n, d] = plan.rate;
    let sample = |f: u64| f as u128 * d as u128 * 48000 / n as u128;
    let total = sample(end) - sample(start);
    let mut filters = Vec::new();
    let mut labels = Vec::new();
    let mut clips = Vec::new();
    let mut cursor = 0;
    let mut inputs = 0;
    let mut add = |asset: &str,
                   from: u64,
                   sound: &Sound,
                   at: u64,
                   until: u64,
                   speed: f64,
                   clip: bool|
     -> Result<()> {
        let (a, b) = (at.max(start), until.min(end));
        if a >= b {
            return Ok(());
        }
        let length = sample(b) - sample(a);
        ensure!(length > 0, "Interval shorter than one sample");
        let offset = sample(a) - sample(at);
        let delay = sample(a) - sample(start);
        inputs += 1;
        let index = inputs - usize::from(live);
        let mut src = sample(from) + offset;
        let mut count = length;
        let mut tempo = String::new();
        if speed != 1. {
            src = sample(from) + (offset as f64 * speed).round() as u128;
            count = ((length as f64 * speed).ceil() as u128)
                .checked_add(2048)
                .context("Audio segment too long")?;
            let mut remaining = speed;
            while remaining < 0.5 {
                tempo.push_str(",atempo=0.5");
                remaining *= 2.;
            }
            while remaining > 100. {
                tempo.push_str(",atempo=100");
                remaining /= 100.;
            }
            write!(
                tempo,
                ",atempo={remaining:.9},apad,atrim=end_sample={length},asetpts=N/SR/TB"
            )?;
        }
        // Discard video streams during audio demux and leave 2s decoder preroll.
        cmd.args(["-vn", "-discard:v", "all"]);
        let seek = (src / 48000).saturating_sub(2);
        if seek > 0 {
            cmd.arg("-ss").arg(seek.to_string());
            src -= seek * 48000;
        }
        cmd.arg("-i").arg(&assets.files[asset]);
        let end_sample = src.checked_add(count).context("Audio sample overflow")?;
        let mut chain = format!(
            "[{index}:a:0]aresample=48000,aformat=channel_layouts=stereo,apad,atrim=start_sample={src}:end_sample={end_sample},asetpts=N/SR/TB{tempo}"
        );
        if sound.volume != 1. {
            write!(chain, ",volume={}", sound.volume)?;
        }
        if sound.fade_in > 0. || sound.fade_out > 0. {
            let full = (sample(until) - sample(at)) as f64 / 48000.;
            write!(
                chain,
                ",asetpts=PTS-STARTPTS+{:.9}/TB",
                offset as f64 / 48000.
            )?;
            if sound.fade_in > 0. {
                write!(chain, ",afade=t=in:st=0:d={:.9}", sound.fade_in.min(full))?;
            }
            if sound.fade_out > 0. {
                let dur = sound.fade_out.min(full);
                write!(chain, ",afade=t=out:st={:.9}:d={dur:.9}", full - dur)?;
            }
            chain.push_str(",asetpts=N/SR/TB");
        }
        let label = format!("[a{index}]");
        if clip {
            // Concatenate adjacent cuts so long edits need just one mix input.
            if delay > cursor {
                let gap = format!("[gap{index}]");
                filters.push(format!(
                    "anullsrc=r=48000:cl=stereo,atrim=end_sample={}{gap}",
                    delay - cursor
                ));
                clips.push(gap);
            }
            cursor = delay + length;
            chain.push_str(&label);
            clips.push(label);
        } else {
            write!(chain, ",adelay={delay}S:all=1{label}")?;
            labels.push(label);
        }
        filters.push(chain);
        Ok(())
    };
    let mut has_audio = false;
    for (i, scene) in plan.all_scenes().enumerate() {
        if let Some(c) = &scene.clip
            && !c.muted
            && assets.audio.contains(&c.asset)
        {
            has_audio = true;
            add(
                &c.asset,
                c.from,
                &c.sound,
                scene.start,
                scene.end,
                c.speed,
                i < plan.scenes.len(), // Only the base cuts are concatenated.
            )?;
        }
    }
    if let Some(asset) = &plan.soundtrack {
        add(asset, 0, &Sound::default(), 0, plan.frames, 1., false)?;
    }
    for t in &plan.audio {
        add(&t.asset, t.from, &t.sound, t.at, t.at + t.frames, 1., false)?;
    }
    if !has_audio && plan.soundtrack.is_none() && plan.audio.is_empty() {
        return Ok(false);
    }
    let had_clips = !clips.is_empty();
    if clips.len() == 1 {
        labels.extend(clips);
    } else if had_clips {
        filters.push(format!(
            "{}concat=n={}:v=0:a=1[clips]",
            clips.join(""),
            clips.len()
        ));
        labels.push("[clips]".into());
    }
    ensure!(total > 0, "Interval shorter than one sample");
    if labels.len() == 1 && (!had_clips || cursor == total) {
        // Single full-coverage stream needs no silence base or amix pass.
        filters.push(format!("{}apad,atrim=end_sample={total}[mix]", labels[0]));
    } else {
        filters.push(format!(
            "anullsrc=r=48000:cl=stereo,atrim=end_sample={total}[base]"
        ));
        filters.push(format!(
            "[base]{}amix=inputs={}:duration=first:normalize=0[mix]",
            labels.join(""),
            labels.len() + 1
        ));
    }
    cmd.args(["-filter_complex", &filters.join(";")]);
    if live {
        cmd.args(["-map", "[mix]", "-f", "f32le", "pipe:1"]);
    } else {
        cmd.args([
            "-map", "0:v:0", "-map", "[mix]", "-c:a", "aac", "-b:a", "192k",
        ]);
    }
    Ok(true)
}

#[derive(Clone)]
struct MixSegment {
    cache_key: String,
    timeline_start: u64,
    timeline_end: u64,
    src_offset: u64,
    volume: f32,
    fade_in: f64,
    fade_out: f64,
}

#[derive(Clone)]
enum AudioJob {
    FullAsset {
        key: String,
        source: PathBuf,
        path: PathBuf,
    },
    TempoSegment {
        key: String,
        source: PathBuf,
        path: PathBuf,
        src_start: u128,
        length: u128,
        speed: f64,
    },
}

impl AudioJob {
    fn key(&self) -> &str {
        match self {
            Self::FullAsset { key, .. } | Self::TempoSegment { key, .. } => key,
        }
    }
    fn path(&self) -> &PathBuf {
        match self {
            Self::FullAsset { path, .. } | Self::TempoSegment { path, .. } => path,
        }
    }
}

enum CachedPcm {
    Memory(Arc<Vec<f32>>),
    File(PathBuf),
}

// Keep decoded stereo f32 PCM up to 64 MiB (~3 minutes) directly in RAM.
const MAX_MEM_PCM_BYTES: u64 = 64 << 20;

/// Background FFmpeg-decoded PCM cache + pure-Rust sample-accurate live mixer.
pub struct LiveMixer {
    rate: [u32; 2],
    segments: Vec<MixSegment>,
    store: Arc<RwLock<HashMap<String, CachedPcm>>>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for LiveMixer {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn load_pcm_entry(path: &PathBuf) -> Option<CachedPcm> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() <= MAX_MEM_PCM_BYTES {
        let bytes = fs::read(path).ok()?;
        let samples = bytes.len() / 4;
        let mut floats = Vec::with_capacity(samples);
        for chunk in bytes.chunks_exact(4) {
            floats.push(f32::from_le_bytes(chunk.try_into().unwrap()));
        }
        Some(CachedPcm::Memory(Arc::new(floats)))
    } else {
        Some(CachedPcm::File(path.clone()))
    }
}

fn run_audio_job(job: &AudioJob, stop: &mpsc::Receiver<()>) -> Result<bool> {
    let target = job.path();
    if target.is_file() {
        return Ok(true);
    }
    let tmp = target.with_extension(format!("{}.tmp.f32", std::process::id()));
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-y", "-vn", "-discard:v", "all"]);
    match job {
        AudioJob::FullAsset { source, .. } => {
            cmd.arg("-i")
                .arg(source)
                .args(["-ar", "48000", "-ac", "2", "-f", "f32le"])
                .arg(&tmp);
        }
        AudioJob::TempoSegment {
            source,
            src_start,
            length,
            speed,
            ..
        } => {
            let mut src = *src_start;
            let count = ((*length as f64 * *speed).ceil() as u128).saturating_add(2048);
            let seek = (src / 48000).saturating_sub(2);
            if seek > 0 {
                cmd.arg("-ss").arg(seek.to_string());
                src -= seek * 48000;
            }
            let mut tempo = String::new();
            let mut remaining = *speed;
            while remaining < 0.5 {
                tempo.push_str(",atempo=0.5");
                remaining *= 2.;
            }
            while remaining > 100. {
                tempo.push_str(",atempo=100");
                remaining /= 100.;
            }
            let end_sample = src + count;
            let filter = format!(
                "[0:a:0]aresample=48000,aformat=channel_layouts=stereo,apad,atrim=start_sample={src}:end_sample={end_sample},asetpts=N/SR/TB{tempo},atempo={remaining:.9},apad,atrim=end_sample={length},asetpts=N/SR/TB[out]"
            );
            cmd.arg("-i")
                .arg(source)
                .args(["-filter_complex", &filter, "-map", "[out]", "-f", "f32le"])
                .arg(&tmp);
        }
    }
    let mut process = Process::start(cmd.stdin(Stdio::null()))?;
    let res = (|| {
        while process.child.try_wait()?.is_none() {
            if !matches!(
                stop.recv_timeout(Duration::from_millis(25)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                return Ok(false);
            }
        }
        process.finish()?;
        fs::rename(&tmp, target)?;
        Ok(true)
    })();
    let _ = fs::remove_file(tmp);
    res
}

impl LiveMixer {
    pub fn start(plan: &Plan, assets: &Assets) -> Result<Option<Self>> {
        let [n, d] = plan.rate;
        let sample = |f: u64| (f as u128 * d as u128 * 48000 / n as u128) as u64;
        let dir = PathBuf::from(".edit/audio-cache");
        let mut segments = Vec::new();
        let mut jobs: HashMap<String, AudioJob> = HashMap::new();

        fn register_full(
            dir: &PathBuf,
            assets: &Assets,
            jobs: &mut HashMap<String, AudioJob>,
            asset: &str,
        ) -> Result<String> {
            let source = &assets.files[asset];
            let meta = source.metadata()?;
            let key_bytes = serde_json::to_vec(&(1, source, meta.len(), meta.modified()?))?;
            let hash: String = Sha256::digest(key_bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            jobs.entry(hash.clone())
                .or_insert_with(|| AudioJob::FullAsset {
                    key: hash.clone(),
                    source: source.clone(),
                    path: dir.join(format!("{hash}.f32")),
                });
            Ok(hash)
        }

        fn register_tempo(
            dir: &PathBuf,
            assets: &Assets,
            jobs: &mut HashMap<String, AudioJob>,
            asset: &str,
            src_start: u128,
            length: u128,
            speed: f64,
        ) -> Result<String> {
            let source = &assets.files[asset];
            let meta = source.metadata()?;
            let key_bytes = serde_json::to_vec(&(
                2,
                source,
                meta.len(),
                meta.modified()?,
                src_start,
                length,
                speed.to_bits(),
            ))?;
            let hash: String = Sha256::digest(key_bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            jobs.entry(hash.clone())
                .or_insert_with(|| AudioJob::TempoSegment {
                    key: hash.clone(),
                    source: source.clone(),
                    path: dir.join(format!("{hash}.f32")),
                    src_start,
                    length,
                    speed,
                });
            Ok(hash)
        }

        for scene in plan.all_scenes() {
            if let Some(c) = &scene.clip
                && !c.muted
                && assets.audio.contains(&c.asset)
            {
                let start_s = sample(scene.start);
                let end_s = sample(scene.end);
                if end_s <= start_s {
                    continue;
                }
                let (cache_key, src_offset) = if c.speed == 1.0 {
                    (register_full(&dir, assets, &mut jobs, &c.asset)?, sample(c.from))
                } else {
                    let src_start = c.from as u128 * d as u128 * 48000 / n as u128;
                    let length = (end_s - start_s) as u128;
                    (
                        register_tempo(&dir, assets, &mut jobs, &c.asset, src_start, length, c.speed)?,
                        0,
                    )
                };
                segments.push(MixSegment {
                    cache_key,
                    timeline_start: start_s,
                    timeline_end: end_s,
                    src_offset,
                    volume: c.sound.volume as f32,
                    fade_in: c.sound.fade_in,
                    fade_out: c.sound.fade_out,
                });
            }
        }
        if let Some(asset) = &plan.soundtrack {
            let key = register_full(&dir, assets, &mut jobs, asset)?;
            segments.push(MixSegment {
                cache_key: key,
                timeline_start: 0,
                timeline_end: sample(plan.frames),
                src_offset: 0,
                volume: 1.0,
                fade_in: 0.0,
                fade_out: 0.0,
            });
        }
        for t in &plan.audio {
            let start_s = sample(t.at);
            let end_s = sample(t.at + t.frames);
            if end_s <= start_s {
                continue;
            }
            let key = register_full(&dir, assets, &mut jobs, &t.asset)?;
            segments.push(MixSegment {
                cache_key: key,
                timeline_start: start_s,
                timeline_end: end_s,
                src_offset: sample(t.from),
                volume: t.sound.volume as f32,
                fade_in: t.sound.fade_in,
                fade_out: t.sound.fade_out,
            });
        }

        if segments.is_empty() {
            return Ok(None);
        }
        fs::create_dir_all(&dir)?;

        let store: Arc<RwLock<HashMap<String, CachedPcm>>> = Arc::default();
        let mut pending_jobs = Vec::new();
        {
            let mut guard = store.write().unwrap();
            for job in jobs.into_values() {
                if let Some(entry) = load_pcm_entry(job.path()) {
                    guard.insert(job.key().to_owned(), entry);
                } else {
                    pending_jobs.push(job);
                }
            }
        }

        let (stop, rx) = mpsc::channel();
        let worker = if pending_jobs.is_empty() {
            None
        } else {
            let store_bg = Arc::clone(&store);
            Some(thread::spawn(move || {
                for job in pending_jobs {
                    if rx.try_recv().is_ok() {
                        break;
                    }
                    match run_audio_job(&job, &rx) {
                        Ok(true) => {
                            if let Some(entry) = load_pcm_entry(job.path()) {
                                store_bg
                                    .write()
                                    .unwrap()
                                    .insert(job.key().to_owned(), entry);
                            }
                        }
                        Ok(false) => break,
                        Err(e) => eprintln!("Audio cache fallback to FFmpeg: {e:#}"),
                    }
                }
            }))
        };

        Ok(Some(Self {
            rate: plan.rate,
            segments,
            store,
            stop,
            worker,
        }))
    }

    pub fn try_mix(&self, start_frame: u64, end_frame: u64) -> Option<Vec<u8>> {
        let [n, d] = self.rate;
        let sample = |f: u64| (f as u128 * d as u128 * 48000 / n as u128) as u64;
        let win_start = sample(start_frame);
        let win_end = sample(end_frame);
        let total = (win_end.saturating_sub(win_start)) as usize;
        if total == 0 {
            return Some(Vec::new());
        }

        let store = self.store.read().unwrap();
        // Ensure every overlapping segment is cached before mixing.
        for seg in &self.segments {
            if seg.timeline_end <= win_start || seg.timeline_start >= win_end {
                continue;
            }
            if !store.contains_key(&seg.cache_key) {
                return None;
            }
        }

        let mut mix = vec![0.0f32; total * 2];
        for seg in &self.segments {
            let a = seg.timeline_start.max(win_start);
            let b = seg.timeline_end.min(win_end);
            if a >= b {
                continue;
            }
            let seg_len = seg.timeline_end - seg.timeline_start;
            let seg_full_sec = seg_len as f64 / 48000.0;
            let fade_in_s = (seg.fade_in.min(seg_full_sec) * 48000.0) as f64;
            let fade_out_s = (seg.fade_out.min(seg_full_sec) * 48000.0) as f64;
            let fade_out_start = (seg_len as f64) - fade_out_s;

            let offset_in_seg = a - seg.timeline_start;
            let src_start = (seg.src_offset + offset_in_seg) as usize;
            let count = (b - a) as usize;
            let dst_start = (a - win_start) as usize;

            let entry = &store[&seg.cache_key];
            let mut file_buf = Vec::new();
            let src_slice: &[f32] = match entry {
                CachedPcm::Memory(v) => v.as_slice(),
                CachedPcm::File(path) => {
                    use std::os::unix::fs::FileExt;
                    let Ok(file) = File::open(path) else {
                        return None;
                    };
                    let mut raw = vec![0u8; count * 8];
                    let Ok(nread) = file.read_at(&mut raw, (src_start as u64) * 8) else {
                        return None;
                    };
                    let nfloats = nread / 4;
                    file_buf.reserve(nfloats);
                    for chunk in raw[..nfloats * 4].chunks_exact(4) {
                        file_buf.push(f32::from_le_bytes(chunk.try_into().unwrap()));
                    }
                    file_buf.as_slice()
                }
            };

            let base_idx = match entry {
                CachedPcm::Memory(_) => src_start * 2,
                CachedPcm::File(_) => 0,
            };
            let avail_frames = src_slice.len().saturating_sub(base_idx) / 2;
            let nframes = count.min(avail_frames);
            // A camera's audio stream can end before its picture.
            if nframes == 0 {
                continue;
            }

            if fade_in_s <= 0.0 && fade_out_s <= 0.0 {
                let vol = seg.volume;
                let src = &src_slice[base_idx..base_idx + nframes * 2];
                let dst = &mut mix[dst_start * 2..(dst_start + nframes) * 2];
                if vol == 1.0 {
                    for (d, &s) in dst.iter_mut().zip(src.iter()) {
                        *d += s;
                    }
                } else {
                    for (d, &s) in dst.iter_mut().zip(src.iter()) {
                        *d += s * vol;
                    }
                }
            } else {
                for i in 0..nframes {
                    let pos = (offset_in_seg + i as u64) as f64;
                    let mut gain = seg.volume;
                    if fade_in_s > 0.0 && pos < fade_in_s {
                        gain *= (pos / fade_in_s) as f32;
                    }
                    if fade_out_s > 0.0 && pos > fade_out_start {
                        gain *= ((seg_len as f64 - pos) / fade_out_s).max(0.0) as f32;
                    }
                    let si = base_idx + i * 2;
                    let di = (dst_start + i) * 2;
                    mix[di] += src_slice[si] * gain;
                    mix[di + 1] += src_slice[si + 1] * gain;
                }
            }
        }

        let mut bytes = Vec::with_capacity(mix.len() * 4);
        for s in mix {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        Some(bytes)
    }
}
