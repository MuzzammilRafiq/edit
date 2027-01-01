use crate::plan::Plan;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n > 0.)
}

fn rate(v: &Value) -> Option<[u32; 2]> {
    let (n, d) = v.as_str()?.split_once('/')?;
    let (n, d) = (n.parse::<u32>().ok()?, d.parse::<u32>().ok()?);
    edit_engine::FrameRate::new(n, d)?;
    let (mut a, mut b) = (n, d);
    while b != 0 {
        (a, b) = (b, a % b)
    }
    Some([n / a, d / a])
}

pub fn frames(seconds: f64, [n, d]: [u32; 2]) -> u64 {
    ((seconds * n as f64 / d as f64 + 1e-6) as u64).max(1)
}

pub fn inspect(path: &Path, verify: bool) -> Result<Value> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-of",
        "json",
        "-show_streams",
        "-show_format",
    ]);
    if verify {
        // Count demuxed packets instead of decoding every frame (~40x faster on 1080p)
        // while still scanning the entire stream to catch truncated faststart files.
        cmd.arg("-count_packets");
    }
    let output = cmd.arg(path.canonicalize()?).output()?;
    ensure!(
        output.status.success() && (!verify || output.stderr.is_empty()),
        "ffprobe failed for {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

pub fn probe(path: &Path) -> Result<Value> {
    let path = path.canonicalize()?;
    let ext = extension(&path);
    let ext = ext.as_str();
    let font = matches!(ext, "woff" | "woff2" | "ttf" | "otf");
    let info = if font || ext == "svg" {
        json!({"streams":[]})
    } else {
        inspect(&path, false)?
    };
    let streams = info["streams"].as_array().context("Missing streams")?;
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let duration = number(&info["format"]["duration"]);
    let mut result = json!({
        "file": path,
        "kind": "unknown",
        "size": null,
        "rate": null,
        "duration": duration,
        "frames": null,
        "videoCodec": null,
        "pixelFormat": null,
        "rotation": 0,
        "audio": null,
        "warnings": [],
    });
    if font {
        result["kind"] = json!("font");
        return Ok(result);
    }
    if ext == "svg" {
        let tree = resvg::usvg::Tree::from_data(&fs::read(&path)?, &Default::default())?;
        let size = tree.size().to_int_size();
        result["size"] = json!([size.width(), size.height()]);
    }
    if let Some(a) = audio {
        let dur = number(&a["duration"]).or(duration);
        result["audio"] = json!({
            "codec": a["codec_name"],
            "sampleRate": number(&a["sample_rate"]).map(|n|n as u32),
            "channels": a["channels"],
            "duration": dur,
        });
        result["duration"] = json!(dur);
        result["kind"] = json!("audio");
    }
    if let Some(v) = video {
        let rot = v["side_data_list"]
            .as_array()
            .and_then(|a| a.iter().find_map(|v| v["rotation"].as_i64()))
            .or_else(|| v["tags"]["rotate"].as_str()?.parse().ok())
            .unwrap_or(0);
        result["rotation"] = json!(rot);
        let mut size = [&v["width"], &v["height"]];
        if rot.rem_euclid(180) == 90 {
            size.reverse();
        }
        result["size"] = json!(size);
        result["videoCodec"] = v["codec_name"].clone();
        result["pixelFormat"] = v["pix_fmt"].clone();
        let avg = rate(&v["avg_frame_rate"]);
        let nominal = rate(&v["r_frame_rate"]);
        let fps = avg.or(nominal);
        let dur = number(&v["duration"]).or(duration);
        result["kind"] = json!("video");
        result["duration"] = json!(dur);
        result["rate"] = json!(fps);
        result["frames"] = json!(dur.zip(fps).map(|(s, r)| frames(s, r)));
        let mut warnings = Vec::new();
        if let (Some([n, d]), Some([a, b])) = (avg, nominal) {
            let (x, y) = (n as f64 / d as f64, a as f64 / b as f64);
            if (x - y).abs() > 0.02 * x.max(y) {
                warnings.push("Variable frame rate detected, seeking may be less exact");
            }
        }
        result["warnings"] = json!(warnings);
    }
    if matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "svg" | "gif") && duration.is_none() {
        result["kind"] = json!("image");
        result["warnings"] = json!([]);
        for key in ["duration", "rate", "frames"] {
            result[key] = Value::Null;
        }
    }
    Ok(result)
}

#[derive(Default)]
pub struct Assets {
    pub files: BTreeMap<String, PathBuf>,
    pub audio: BTreeSet<String>,
    // Only formats known to have no alpha can hide the pictures underneath.
    pub opaque: BTreeSet<String>,
    pub dimensions: BTreeMap<String, [u32; 2]>,
    pub rates: BTreeMap<String, [u32; 2]>,
}

pub fn resolve(root: &Path, file: &str) -> Result<PathBuf> {
    let dir = root.canonicalize()?.join("assets");
    ensure!(
        dir.canonicalize()? == dir && !Path::new(file).is_absolute(),
        "Expected a local asset"
    );
    let path = dir.join(file).canonicalize()?;
    ensure!(
        path.starts_with(dir) && path.is_file() && path.metadata()?.len() > 0,
        "Invalid asset path"
    );
    Ok(path)
}

#[derive(Serialize, Deserialize, Clone)]
struct CachedProbe {
    size: u64,
    mtime_sec: u64,
    mtime_nsec: u32,
    info: Value,
}

fn file_stamp(path: &Path) -> Option<(u64, u64, u32)> {
    let meta = fs::metadata(path).ok()?;
    let dur = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), dur.as_secs(), dur.subsec_nanos()))
}

fn load_probe_cache() -> BTreeMap<String, CachedProbe> {
    fs::read(".edit/probe-cache.json")
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_probe_cache(cache: &BTreeMap<String, CachedProbe>) {
    let dir = Path::new(".edit");
    if !dir.is_dir() {
        return;
    }
    let tmp = dir.join(format!("probe-cache.{}.tmp", std::process::id()));
    if let Ok(bytes) = serde_json::to_vec(cache)
        && fs::write(&tmp, bytes).is_ok()
    {
        let _ = fs::rename(tmp, dir.join("probe-cache.json"));
    }
}

pub fn load(plan: &Plan, location: &mut Value) -> Result<Assets> {
    let root = Path::new(".");
    let mut assets = Assets::default();
    let mut resolved = Vec::with_capacity(plan.assets.len());
    for (id, asset) in &plan.assets {
        *location = json!({"asset":id,"file":Path::new("assets").join(&asset.file)});
        let path =
            resolve(root, &asset.file).with_context(|| format!("Asset {id} ({})", asset.file))?;
        resolved.push((id.as_str(), asset.kind.as_str(), asset.file.as_str(), path));
    }

    let mut cache = load_probe_cache();
    let mut cache_dirty = false;
    let mut probed: BTreeMap<&str, Value> = BTreeMap::new();
    let mut to_probe: Vec<(&str, &str, &Path, Option<(u64, u64, u32)>)> = Vec::new();

    for &(id, kind, file, ref path) in &resolved {
        if !matches!(kind, "audio" | "video") {
            continue;
        }
        let key = path.to_string_lossy().into_owned();
        let stamp = file_stamp(path);
        if let (Some((size, sec, nsec)), Some(entry)) = (stamp, cache.get(&key))
            && entry.size == size
            && entry.mtime_sec == sec
            && entry.mtime_nsec == nsec
        {
            probed.insert(id, entry.info.clone());
        } else {
            to_probe.push((id, file, path.as_path(), stamp));
        }
    }

    if to_probe.len() == 1 {
        let (id, file, path, stamp) = to_probe[0];
        *location = json!({"asset":id,"file":Path::new("assets").join(file)});
        let info = probe(path)?;
        if let Some((size, mtime_sec, mtime_nsec)) = stamp {
            cache.insert(
                path.to_string_lossy().into_owned(),
                CachedProbe {
                    size,
                    mtime_sec,
                    mtime_nsec,
                    info: info.clone(),
                },
            );
            cache_dirty = true;
        }
        probed.insert(id, info);
    } else if to_probe.len() > 1 {
        let results: Vec<(&str, &str, &Path, Option<(u64, u64, u32)>, Result<Value>)> =
            std::thread::scope(|s| {
                let handles: Vec<_> = to_probe
                    .into_iter()
                    .map(|(id, file, path, stamp)| {
                        s.spawn(move || (id, file, path, stamp, probe(path)))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("probe worker panicked"))
                    .collect()
            });
        for (id, file, path, stamp, res) in results {
            *location = json!({"asset":id,"file":Path::new("assets").join(file)});
            let info = res?;
            if let Some((size, mtime_sec, mtime_nsec)) = stamp {
                cache.insert(
                    path.to_string_lossy().into_owned(),
                    CachedProbe {
                        size,
                        mtime_sec,
                        mtime_nsec,
                        info: info.clone(),
                    },
                );
                cache_dirty = true;
            }
            probed.insert(id, info);
        }
    }

    if cache_dirty {
        save_probe_cache(&cache);
    }

    for (id, kind, file, path) in resolved {
        *location = json!({"asset":id,"file":Path::new("assets").join(file)});
        if matches!(kind, "audio" | "video") {
            let info = &probed[id];
            if !info["audio"].is_null() {
                assets.audio.insert(id.to_owned());
            }
            if kind == "audio" {
                ensure!(assets.audio.contains(id), "Missing audio stream");
            } else {
                ensure!(info["kind"] == "video", "Missing video stream");
                let fmt = info["pixelFormat"].as_str().unwrap_or_default();
                if (fmt.starts_with("yuv") && !fmt.starts_with("yuva"))
                    || matches!(fmt, "nv12" | "nv21" | "rgb24" | "bgr24" | "gray")
                {
                    assets.opaque.insert(id.to_owned());
                }
                assets
                    .dimensions
                    .insert(id.to_owned(), serde_json::from_value(info["size"].clone())?);
                assets.rates.insert(
                    id.to_owned(),
                    serde_json::from_value(info["rate"].clone()).unwrap_or(plan.rate),
                );
                let dur = number(&info["duration"]).context("Missing video duration")?;
                let fps = plan.rate[0] as f64 / plan.rate[1] as f64;
                for scene in plan.all_scenes() {
                    if let Some(c) = &scene.clip
                        && c.asset == id
                    {
                        location["scene"] = json!(scene.id);
                        let last = c.from as f64 + (scene.frames - 1) as f64 * c.speed;
                        ensure!(
                            last / fps < dur,
                            "Scene {} exceeding video duration {dur}s, max frames from offset is {}",
                            scene.id,
                            ((dur * fps - c.from as f64) / c.speed).ceil().max(0.)
                        );
                        if !c.muted && assets.audio.contains(id) {
                            let end = (c.from as f64 + scene.frames as f64 * c.speed) / fps;
                            // Permit sub-millisecond container timestamp rounding.
                            ensure!(
                                end <= dur + 0.001,
                                "Scene {} audio extends beyond the take at {end:.3}s (duration {dur:.3}s)",
                                scene.id
                            );
                        }
                    }
                }
            }
        }
        assets.files.insert(id.to_owned(), path);
    }
    for id in plan
        .soundtrack
        .iter()
        .chain(plan.audio.iter().map(|t| &t.asset))
    {
        *location = json!({"asset":id});
        ensure!(assets.audio.contains(id), "No audio stream for {id}");
    }
    *location = json!({});
    Ok(assets)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn rejects_missing_files_and_asset_escapes() -> Result<()> {
        let root = std::env::temp_dir().join(format!("edit-assets-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("assets"))?;
        fs::write(root.join("film.rs"), "private")?;
        std::os::unix::fs::symlink("../film.rs", root.join("assets/escape.rs"))?;
        for file in ["missing.png", "../film.rs", "escape.rs"] {
            assert!(resolve(&root, file).is_err(), "{file}");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
