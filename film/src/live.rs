//! The film owns all Cairo state. Its private stdin socket is bidirectional so
//! user prints cannot corrupt packets. EOF ends the session and its decoders.
use crate::{
    Film, audio,
    ffmpeg::Process,
    media::{self, Assets},
    proxy,
    stage::Stage,
    state::Build,
};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

fn send(socket: &mut UnixStream, data: &[u8], error: bool) -> Result<()> {
    let len = i32::try_from(data.len())?;
    socket.write_all(&if error { -len } else { len }.to_le_bytes())?;
    socket.write_all(data)?;
    Ok(())
}

pub fn run(build: &mut Build, name: &str, film: fn() -> Film) -> Result<()> {
    let mut socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let result = crate::guard(|| serve(build, name, film, &mut socket));
    if let Err(error) = &result {
        let _ = send(&mut socket, format!("{error:#}").as_bytes(), true);
    }
    result
}

const BUDGET: usize = 96 << 20;
#[derive(Default)]
struct Cache {
    frames: VecDeque<((u8, u64), Vec<u8>)>,
    bytes: usize,
}

impl Cache {
    fn frame(
        &mut self,
        build: &mut Build,
        stage: &mut Stage,
        kind: u8,
        index: u64,
    ) -> Result<&[u8]> {
        let key = (kind, index);
        if let Some(i) = self.frames.iter().position(|(k, _)| *k == key) {
            let hit = self.frames.remove(i).unwrap();
            self.frames.push_back(hit);
        } else {
            let (width, height) = (stage.width, stage.height);
            if kind == 1 {
                stage.width = (width / 2).max(1);
                stage.height = (height / 2).max(1);
            }
            let result = crate::guard(|| stage.compose(build, index, kind == 0));
            (stage.width, stage.height) = (width, height);
            let (image, fit) = result?;
            let mut data = Vec::with_capacity((image.stride() * image.height()) as usize + 12);
            data.extend(image.width().to_le_bytes());
            data.extend(image.height().to_le_bytes());
            data.extend(fit.to_le_bytes());
            image
                .with_data(|pixels| data.extend_from_slice(pixels))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            self.bytes += data.len();
            self.frames.push_back((key, data));
            while self.bytes > BUDGET || self.frames.len() > 120 {
                self.bytes -= self.frames.pop_front().unwrap().1.len();
            }
        }
        Ok(&self.frames.back().unwrap().1)
    }
}

#[derive(Default)]
struct Audio {
    stream: Option<Process>,
    next: u64,
}

impl Audio {
    // Keep a continuous mix across chunks, including atempo and fades. Restart
    // only for a seek. Each block ends on the absolute 48 kHz sample clock.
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
    let plan = film().compile(name)?;
    let assets = media::load(&plan, &mut build.location)?;
    let proxies = proxy::start(&plan, &assets)?;
    let mut stage = Stage::new(&plan, &assets, false)?;
    stage.live(&proxies);
    let sound = !plan.audio.is_empty()
        || plan.soundtrack.is_some()
        || plan.scenes.iter().any(|s| {
            s.clip
                .as_ref()
                .is_some_and(|c| !c.muted && assets.audio.contains(&c.asset))
        });
    let [n, d] = plan.rate;
    let chunk = ((n as f64 / d as f64 / 2.).ceil() as u64).max(1);
    let info = json!({"frames":plan.frames,"rate":plan.rate,"width":stage.width,"height":stage.height,
        "audio":sound,"chunk":chunk});
    send(socket, &serde_json::to_vec(&info)?, false)?;

    let mut reader = socket.try_clone()?;
    let (tx, rx) = mpsc::sync_channel(1);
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
    let mut cache = Cache::default();
    let mut audio = Audio::default();
    let mut ahead = 0..0;
    let mut quality = 0;
    loop {
        // Speculate only while idle. At most one paint can delay a new seek.
        let request = if ahead.is_empty() {
            rx.recv().ok()
        } else {
            match rx.recv_timeout(Duration::from_millis(3)) {
                Ok(r) => Some(r),
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let Some(i) =
                        ahead.find(|&i| !cache.frames.iter().any(|(key, _)| *key == (quality, i)))
                    else {
                        continue;
                    };
                    if cache.frame(build, &mut stage, quality, i).is_err() {
                        ahead = 0..0;
                    }
                    continue;
                }
            }
        };
        let Some((kind, index)) = request else {
            return Ok(());
        };
        ensure!(index < plan.frames && kind <= 2, "Invalid playback request");
        let pcm;
        let result = if kind == 2 {
            pcm = audio.read(&plan, &assets, index, chunk);
            pcm.as_deref().map_err(|e| anyhow::anyhow!("{e:#}"))
        } else {
            quality = kind;
            ahead = index + 1..(index + 25).min(plan.frames);
            cache.frame(build, &mut stage, kind, index)
        };
        match result {
            Ok(bytes) => send(socket, bytes, false)?,
            Err(e) => send(socket, format!("Frame {index}: {e:#}").as_bytes(), true)?,
        }
    }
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
        assert_eq!(cache.frames.len(), 120);
        assert_eq!(cache.bytes, 120 * (32 * 18 * 4 + 12));
        assert_eq!(cache.frames.front().unwrap().0, (0, 60));
        Ok(())
    }
}
