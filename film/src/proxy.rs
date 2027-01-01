//! Cheap-to-seek, intraframe copies. Only live playback consults this cache.
use crate::{Film, ffmpeg::Process, media::Assets};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Clone)]
pub struct Video {
    pub source: PathBuf,
    pub size: [u32; 2],
    proxy: PathBuf,
    rate: [u32; 2],
}

impl Video {
    pub fn path(&self) -> &PathBuf {
        if self.proxy.is_file() {
            &self.proxy
        } else {
            &self.source
        }
    }

    fn generate(&self, gate: &mpsc::Receiver<bool>) -> Result<bool> {
        if self.proxy.is_file() {
            return Ok(true);
        }
        let temp = self
            .proxy
            .with_extension(format!("{}.tmp.mp4", std::process::id()));
        let [n, d] = self.rate;
        let [w, h] = self.size;
        let filter =
            format!("fps={n}/{d}:round=near:eof_action=pass,scale={w}:{h}:flags=fast_bilinear");
        // Use all cores + fastdecode for ~3x faster proxy generation and instant seeks.
        let mut process = Process::start(
            Command::new("ffmpeg")
                .args(["-v", "error", "-nostdin", "-y", "-i"])
                .arg(&self.source)
                .args([
                    "-an",
                    "-vf",
                    &filter,
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-tune",
                    "fastdecode",
                    "-g",
                    "1",
                    "-crf",
                    "22",
                    "-pix_fmt",
                    "yuv420p",
                ])
                .arg(&temp)
                .stdin(Stdio::null()),
        )?;
        let result = (|| {
            while process.child.try_wait()?.is_none() {
                match gate.recv_timeout(Duration::from_millis(50)) {
                    Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
                    Ok(true) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            process.finish()?;
            fs::rename(&temp, &self.proxy)?;
            Ok(true)
        })();
        let _ = fs::remove_file(temp);
        result
    }
}

pub struct Proxies {
    pub videos: HashMap<String, Video>,
    gate: mpsc::Sender<bool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Proxies {
    /// Start background proxy encoding immediately (called right after frame 0 is sent).
    pub fn release(&self) {
        let _ = self.gate.send(true);
    }
}

impl Drop for Proxies {
    fn drop(&mut self) {
        let _ = self.gate.send(false);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn start(plan: &Film, assets: &Assets, max_edge: u32) -> Result<Proxies> {
    let dir = PathBuf::from(".edit/proxies");
    let target_edge = max_edge.clamp(64, 960);
    let mut videos = HashMap::new();
    for (id, &[w, h]) in &assets.dimensions {
        let visible = |c: &crate::Clip| c.visible && c.asset == *id;
        if w.max(h) <= 960
            || !(plan
                .scenes
                .iter()
                .any(|s| s.clip.as_ref().is_some_and(visible))
                || (assets.opaque.contains(id)
                    && plan
                        .layers
                        .iter()
                        .any(|l| l.visible_clip().is_some_and(visible))))
        {
            continue;
        }
        fs::create_dir_all(&dir)?;
        let source = assets.files[id].clone();
        let meta = source.metadata()?;
        let rate = assets.rates[id];
        let half_edge = (target_edge / 2).max(1) as f64;
        let size =
            [w, h].map(|v| ((v as f64 * half_edge / w.max(h) as f64).round() as u32).max(1) * 2);
        let key = serde_json::to_vec(&(2, &source, meta.len(), meta.modified()?, rate, size))?;
        let hash = Sha256::digest(key);
        let name: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        let proxy = dir.join(format!("{name}.mp4"));
        videos.insert(
            id.clone(),
            Video {
                source,
                size,
                rate,
                proxy,
            },
        );
    }
    let (gate_tx, gate_rx) = mpsc::channel::<bool>();
    let jobs = videos.clone();
    let worker = thread::spawn(move || {
        // Wait briefly for frame 0 to be sent so first-frame decode has zero CPU contention.
        match gate_rx.recv_timeout(Duration::from_millis(80)) {
            Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Ok(true) | Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        for video in jobs.values() {
            while let Ok(msg) = gate_rx.try_recv() {
                if !msg {
                    return;
                }
            }
            match video.generate(&gate_rx) {
                Ok(false) => break,
                Ok(true) => (),
                Err(e) => eprintln!("Using original footage: {e:#}"),
            }
        }
    });
    Ok(Proxies {
        videos,
        gate: gate_tx,
        worker: Some(worker),
    })
}
