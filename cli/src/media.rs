use crate::plan::Plan;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn number(v: &Value) -> Option<f64> {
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

fn frames(seconds: f64, [n, d]: [u32; 2]) -> u64 {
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
        cmd.arg("-count_frames");
    }
    let output = cmd.arg(path.canonicalize()?).output()?;
    ensure!(
        output.status.success(),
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
        "browserPlayable": font,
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
        result["browserPlayable"] = json!(matches!(
            ext,
            "mp3" | "wav" | "m4a" | "aac" | "ogg" | "flac" | "opus"
        ));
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
        let playable = matches!(ext, "mp4" | "m4v" | "webm" | "mov")
            && matches!(
                v["codec_name"].as_str(),
                Some("h264" | "vp8" | "vp9" | "av1" | "hevc")
            );
        result["browserPlayable"] = json!(playable);
        let mut warnings = Vec::new();
        if !playable {
            warnings.push("Source may need transcoding for direct browser playback");
        }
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
        result["browserPlayable"] = json!(true);
        result["warnings"] = json!([]);
        for key in ["duration", "rate", "frames"] {
            result[key] = Value::Null;
        }
    }
    Ok(result)
}

pub fn create(name: &str, sources: &[String]) -> Result<()> {
    let root = Path::new("films").join(name);
    fs::create_dir_all("films")?;
    fs::create_dir(&root)?;
    let init = || -> Result<()> {
        for dir in [
            "assets/footage",
            "assets/audio",
            "assets/fonts",
            "assets/images",
            "scenes",
            "shared",
        ] {
            fs::create_dir_all(root.join(dir))?;
        }
        let mut assets = json!({});
        let mut scenes = Vec::new();
        let mut size = [0u32; 2];
        let mut rate = [30, 1];
        let mut counts = BTreeMap::new();
        for source in sources {
            let path = Path::new(source);
            let meta = path.metadata()?;
            ensure!(meta.is_file() && meta.len() > 0, "Invalid file {source}");
            let info = probe(path)?;
            let ext = extension(path);
            let (kind, prefix, dir) = match info["kind"].as_str() {
                Some("video") => ("video", "take", "footage"),
                Some("audio") => ("audio", "audio", "audio"),
                Some("image") => ("image", "image", "images"),
                Some("font") => ("font", "font", "fonts"),
                _ => bail!("Unsupported file {source}"),
            };
            let count = counts.entry(kind).or_insert(0);
            *count += 1;
            let id = format!("{prefix}{count}");
            let file = format!("{dir}/{id}.{ext}");
            if kind == "video" {
                if scenes.is_empty() {
                    size = serde_json::from_value::<[u32; 2]>(info["size"].clone())?
                        .map(|x| x.max(4).div_ceil(2) * 2);
                    rate = serde_json::from_value(info["rate"].clone()).unwrap_or(rate);
                }
                let duration = number(&info["duration"]).context("Missing duration")?;
                scenes.push(json!({
                    "id": id,
                    "frames": frames(duration, rate),
                    "clip": {"asset": id, "from": 0}
                }));
            }
            fs::copy(path, root.join("assets").join(&file))?;
            assets[id] = json!({"kind":kind,"file":file});
        }
        let entry = if sources.is_empty() {
            fs::write(
                root.join("scenes/opening.rs"),
                include_str!("../templates/opening.rs.in").replace("${name}", name),
            )?;
            include_str!("../templates/film.rs.in").to_owned()
        } else {
            ensure!(!scenes.is_empty(), "At least one video is required");
            use std::fmt::Write;
            let mut code = format!(
                "use edit_film::{{Clip, Film, Scene}};\n\npub fn film() -> Film {{\n    Film::new({size:?}, {rate:?})\n"
            );
            for (id, asset) in assets.as_object().unwrap() {
                writeln!(
                    code,
                    "        .asset({id:?}, {}, {})",
                    asset["kind"], asset["file"]
                )?;
            }
            for scene in scenes {
                writeln!(
                    code,
                    "        .scene(Scene::new({}, {}).clip(Clip::new({}, 0)))",
                    scene["id"], scene["frames"], scene["id"]
                )?;
            }
            code.push_str("}\n");
            code
        };
        fs::write(root.join("film.rs"), entry)?;
        println!("{}", root.join("film.rs").display());
        Ok(())
    };
    let result = init();
    if result.is_err() {
        let _ = fs::remove_dir_all(root);
    }
    result
}

#[derive(Default)]
pub struct Assets {
    pub files: BTreeMap<String, PathBuf>,
    pub audio: BTreeSet<String>,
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

pub fn load(plan: &Plan, location: &mut Value) -> Result<Assets> {
    let root = Path::new("films").join(&plan.name);
    let mut assets = Assets::default();
    for (id, asset) in &plan.assets {
        *location = json!({"asset":id,"file":root.join("assets").join(&asset.file)});
        let path =
            resolve(&root, &asset.file).with_context(|| format!("Asset {id} ({})", asset.file))?;
        if matches!(asset.kind.as_str(), "audio" | "video") {
            let info = probe(&path)?;
            if !info["audio"].is_null() {
                assets.audio.insert(id.clone());
            }
            if asset.kind == "audio" {
                ensure!(assets.audio.contains(id), "Missing audio stream");
            } else {
                ensure!(info["kind"] == "video", "Missing video stream");
                assets
                    .dimensions
                    .insert(id.clone(), serde_json::from_value(info["size"].clone())?);
                assets.rates.insert(
                    id.clone(),
                    serde_json::from_value(info["rate"].clone()).unwrap_or(plan.rate),
                );
                let dur = number(&info["duration"]).context("Missing video duration")?;
                let fps = plan.rate[0] as f64 / plan.rate[1] as f64;
                for scene in &plan.scenes {
                    if let Some(c) = &scene.clip
                        && &c.sound.asset == id
                    {
                        location["scene"] = json!(scene.id);
                        let last = c.sound.from as f64 + (scene.frames - 1) as f64 * c.speed;
                        ensure!(
                            last / fps < dur,
                            "Scene {} exceeding video duration {dur}s, max frames from offset is {}",
                            scene.id,
                            ((dur * fps - c.sound.from as f64) / c.speed).ceil().max(0.)
                        );
                        if !c.muted && assets.audio.contains(id) {
                            let end = (c.sound.from as f64 + scene.frames as f64 * c.speed) / fps;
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
        assets.files.insert(id.clone(), path);
    }
    for id in plan
        .soundtrack
        .iter()
        .chain(plan.audio.iter().map(|t| &t.sound.asset))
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
        std::os::unix::fs::symlink("../film.rs", root.join("assets/escape.ts"))?;
        for file in ["missing.png", "../film.rs", "escape.ts"] {
            assert!(resolve(&root, file).is_err(), "{file}");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
