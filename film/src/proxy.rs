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

    fn generate(&self, stop: &mpsc::Receiver<()>) -> Result<bool> {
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
        let mut process = Process::start(
            Command::new("ffmpeg")
                .args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-i"])
                .arg(&self.source)
                .args([
                    "-an",
                    "-vf",
                    &filter,
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-g",
                    "1",
                    "-crf",
                    "22",
                    "-pix_fmt",
                    "yuv420p",
                    "-threads",
                    "2",
                ])
                .arg(&temp)
                .stdin(Stdio::null()),
        )?;
        let result = (|| {
            while process.child.try_wait()?.is_none() {
                if !matches!(
                    stop.recv_timeout(Duration::from_millis(100)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return Ok(false);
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
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Proxies {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn start(plan: &Film, assets: &Assets) -> Result<Proxies> {
    let dir = PathBuf::from(".edit/proxies");
    let mut videos = HashMap::new();
    for (id, &[w, h]) in &assets.dimensions {
        if w.max(h) <= 960
            || !plan
                .scenes
                .iter()
                .any(|s| s.clip.as_ref().is_some_and(|c| c.visible && c.asset == *id))
        {
            continue;
        }
        fs::create_dir_all(&dir)?;
        let source = assets.files[id].clone();
        let meta = source.metadata()?;
        let rate = assets.rates[id];
        let key = serde_json::to_vec(&(1, &source, meta.len(), meta.modified()?, rate, w, h))?;
        let hash = Sha256::digest(key);
        let name: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        let proxy = dir.join(format!("{name}.mp4"));
        let size = [w, h].map(|v| ((v as f64 * 480. / w.max(h) as f64).round() as u32).max(1) * 2);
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
    let (stop, rx) = mpsc::channel();
    let jobs = videos.clone();
    let worker = thread::spawn(move || {
        for video in jobs.values() {
            if rx.try_recv().is_ok() {
                break;
            }
            match video.generate(&rx) {
                Ok(false) => break,
                Ok(true) => (),
                Err(e) => eprintln!("Using original footage: {e:#}"),
            }
        }
    });
    Ok(Proxies {
        videos,
        stop,
        worker: Some(worker),
    })
}
