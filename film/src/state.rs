use crate::plan::Plan;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Instant, UNIX_EPOCH},
};

pub fn read(path: &Path) -> Result<Value> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.into()),
    }
}

pub fn write(path: &Path, value: &Value) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

// Cache content hashes for large immutable media assets (>256 KiB) keyed by
// path, size and mtime. Small source files are always hashed directly.
const LARGE_ASSET_BYTES: u64 = 256 << 10;

#[derive(Serialize, Deserialize, Clone)]
struct CachedHash {
    size: u64,
    mtime_sec: u64,
    mtime_nsec: u32,
    sha256: [u8; 32],
}

fn stamp(path: &Path) -> Result<(u64, u64, u32)> {
    let meta = fs::metadata(path).with_context(|| format!("Reading {}", path.display()))?;
    let dur = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok((meta.len(), dur.as_secs(), dur.subsec_nanos()))
}

fn load_hash_cache() -> BTreeMap<String, CachedHash> {
    fs::read(".edit/hash-cache.json")
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_hash_cache(cache: &BTreeMap<String, CachedHash>) {
    let dir = Path::new(".edit");
    if !dir.is_dir() {
        return;
    }
    let tmp = dir.join(format!("hash-cache.{}.tmp", std::process::id()));
    if let Ok(bytes) = serde_json::to_vec(cache)
        && fs::write(&tmp, bytes).is_ok()
    {
        let _ = fs::rename(tmp, dir.join("hash-cache.json"));
    }
}

fn hash_file(path: &Path) -> Result<[u8; 32]> {
    let mut file = File::open(path).with_context(|| format!("Reading {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().into())
}

pub struct Snapshot {
    paths: Vec<PathBuf>,
    large_stamps: BTreeMap<PathBuf, (u64, u64, u32, [u8; 32])>,
    pub fingerprint: String,
}

impl Snapshot {
    pub fn new(mut paths: Vec<PathBuf>, plan: &Plan) -> Result<Self> {
        paths.sort();
        paths.dedup();
        let (fingerprint, large_stamps) = Self::hash_with_cache(&paths, plan, None)?;
        Ok(Self {
            paths,
            large_stamps,
            fingerprint,
        })
    }

    pub fn check_timestamps(
        &self,
        started: std::time::SystemTime,
        generated: &[PathBuf],
    ) -> Result<()> {
        // Cargo writes its lockfile and build script outputs during compilation.
        // Still hash them and check all timestamps again before publishing.
        for path in &self.paths {
            if path.ends_with("Cargo.lock") || generated.iter().any(|dir| path.starts_with(dir)) {
                continue;
            }
            anyhow::ensure!(
                path.metadata()?.modified()? <= started,
                "Input changed during compilation: {}",
                path.display()
            );
        }
        Ok(())
    }

    pub fn unchanged(&self, plan: &Plan) -> Result<bool> {
        let (fp, _) = Self::hash_with_cache(&self.paths, plan, Some(&self.large_stamps))?;
        Ok(fp == self.fingerprint)
    }

    #[cfg(test)]
    fn hash(paths: &[PathBuf], plan: &Plan) -> Result<String> {
        Ok(Self::hash_with_cache(paths, plan, None)?.0)
    }

    fn hash_with_cache(
        paths: &[PathBuf],
        plan: &Plan,
        prev_large: Option<&BTreeMap<PathBuf, (u64, u64, u32, [u8; 32])>>,
    ) -> Result<(String, BTreeMap<PathBuf, (u64, u64, u32, [u8; 32])>)> {
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(plan)?);
        let mut disk_cache = if prev_large.is_none() {
            Some(load_hash_cache())
        } else {
            None
        };
        let mut disk_dirty = false;
        let mut large_stamps = BTreeMap::new();

        for path in paths {
            digest.update(serde_json::to_vec(path)?);
            let st = stamp(path)?;
            let file_hash = if st.0 >= LARGE_ASSET_BYTES {
                if let Some(&(size, sec, nsec, sha)) =
                    prev_large.and_then(|m| m.get(path))
                    && (size, sec, nsec) == st
                {
                    sha
                } else {
                    let key = path.to_string_lossy().into_owned();
                    let cached = disk_cache.as_ref().and_then(|c| c.get(&key)).filter(|e| {
                        (e.size, e.mtime_sec, e.mtime_nsec) == st
                    });
                    if let Some(entry) = cached {
                        entry.sha256
                    } else {
                        let sha = hash_file(path)?;
                        if let Some(c) = disk_cache.as_mut() {
                            c.insert(
                                key,
                                CachedHash {
                                    size: st.0,
                                    mtime_sec: st.1,
                                    mtime_nsec: st.2,
                                    sha256: sha,
                                },
                            );
                            disk_dirty = true;
                        }
                        sha
                    }
                }
            } else {
                hash_file(path)?
            };
            if st.0 >= LARGE_ASSET_BYTES {
                large_stamps.insert(path.clone(), (st.0, st.1, st.2, file_hash));
            }
            digest.update(file_hash);
        }

        if disk_dirty
            && let Some(c) = disk_cache.as_ref()
        {
            save_hash_cache(c);
        }

        Ok((
            digest
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            large_stamps,
        ))
    }
}

pub struct Build {
    pub dir: PathBuf,
    pub report: Value,
    pub location: Value,
    started: Instant,
}

impl Build {
    pub fn lock(&self) -> Result<File> {
        let file = File::options()
            .create(true)
            .append(true)
            .open(self.dir.join(".lock"))?;
        file.lock()?;
        Ok(file)
    }

    /// Continue a build inside the project folder, which is the working directory.
    pub fn resume(report: Value) -> Result<Self> {
        let dir = PathBuf::from(".edit");
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            started: Instant::now(),
            location: json!({}),
            report,
        })
    }
    pub fn start(mode: &str) -> Result<Self> {
        let mut build = Self::resume(json!({
            "film": null,
            "mode": mode,
            "status": "passed",
            "ok": true,
            "published": false,
            "output": null,
            "range": null,
            "fingerprint": null,
            "totalFrames": null,
            "checks": []
        }))?;
        let _lock = build.lock()?;
        let path = build.dir.join("sequence.json");
        let mut state = read(&path)?;
        let sequence = state["sequence"].as_u64().unwrap_or_default() + 1;
        state["sequence"] = json!(sequence);
        if mode == "preview" {
            state["latestPreviewSequence"] = json!(sequence);
        }
        write(&path, &state)?;
        build.report["sequence"] = json!(sequence);
        Ok(build)
    }

    pub fn step(&mut self, name: &str) {
        self.complete(None);
        self.location = json!({});
        self.report["checks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":name,"status":"pending"}));
        self.started = Instant::now();
    }

    pub fn complete(&mut self, error: Option<&str>) {
        if let Some(last) = self.report["checks"].as_array_mut().unwrap().last_mut()
            && (last["status"] == "pending" || error.is_some())
        {
            last["durationMs"] = json!(self.started.elapsed().as_millis());
            last["status"] = json!(if error.is_some() { "failed" } else { "passed" });
            if let Some(msg) = error {
                last["detail"] = json!(msg);
            }
        }
    }

    /// Compare the current inputs with the latest published preview. This cannot
    /// tell whether anyone watched it.
    pub fn latest_preview(&self) -> Result<Value> {
        let latest = read(&self.dir.join("latest-preview.json"))?;
        let matches =
            !latest["fingerprint"].is_null() && latest["fingerprint"] == self.report["fingerprint"];
        let mut result = json!({
            "fingerprint": latest["fingerprint"],
            "sequence": latest["sequence"],
            "range": latest["range"],
            "fullFilm": latest["fullFilm"] == true,
            "matchesInputs": matches,
        });
        if latest["fingerprint"].is_null() {
            result["warning"] = json!("No published preview for this film");
        } else if !matches {
            result["warning"] = json!("Film inputs changed since the last published preview");
        } else if latest["fullFilm"] != true {
            result["warning"] = json!("Only an excerpt was previewed");
        }
        Ok(result)
    }

    pub fn write_plan(&self, data: &Value) -> Result<()> {
        let _lock = self.lock()?;
        let path = self.dir.join("plan.json");
        let current = self.report["sequence"].as_u64();
        if read(&path)?["sequence"].as_u64() >= current
            || read(&self.dir.join("report.json"))?["sequence"].as_u64() >= current
        {
            return Ok(());
        }
        let mut record = data.clone();
        record["sequence"] = self.report["sequence"].clone();
        write(&path, &record)
    }

    pub fn finish(&mut self, error: Option<&anyhow::Error>) -> Result<()> {
        if let Some(e) = error {
            let msg = format!("{e:#}");
            self.complete(Some(&msg));
            self.location["stage"] = self.report["checks"]
                .as_array()
                .and_then(|a| a.last())
                .map(|c| c["name"].clone())
                .unwrap_or(json!("cli"));
            self.location["message"] = json!(msg);
            self.report["failure"] = self.location.take();
            self.report["ok"] = json!(false);
            self.report["status"] = json!("failed");
        } else {
            self.complete(None);
        }
        let _lock = self.lock()?;
        let path = self.dir.join("report.json");
        if read(&path)?["sequence"].as_u64() >= self.report["sequence"].as_u64() {
            return Ok(());
        }
        self.report["timestamp"] = json!(chrono::Utc::now().to_rfc3339());
        self.report["latestPreview"] = self.latest_preview()?;
        write(&path, &self.report)
    }

    pub fn publish(
        &mut self,
        plan: &Plan,
        snapshot: &Snapshot,
        stage: &Path,
        details: Value,
    ) -> Result<()> {
        // Hash large files outside the lock. Recheck timestamps and sequence at commit.
        let verified_at = std::time::SystemTime::now();
        let unchanged = snapshot.unchanged(plan).unwrap_or(false);
        let _lock = self.lock()?;
        let path = self.dir.join("sequence.json");
        let mut state = read(&path)?;
        let seq = self.report["sequence"].as_u64().unwrap();
        let reason = if state["latestPreviewSequence"] != seq {
            Some("Superseded by newer preview")
        } else if !unchanged || snapshot.check_timestamps(verified_at, &[]).is_err() {
            Some("Film inputs changed during rendering")
        } else {
            None
        };
        if let Some(reason) = reason {
            self.complete(Some(reason));
            self.report["ok"] = json!(false);
            self.report["status"] = json!("stale");
            self.report["failure"] = json!({"stage":"publish","message":reason});
            eprintln!("Stale preview skipped: {reason}");
            return Ok(());
        }
        let filename = format!("{seq:06}-{}-{}.mp4", plan.name, &snapshot.fingerprint[..8]);
        let output = stage.with_file_name(&filename);
        File::open(stage)?.set_modified(std::time::SystemTime::now())?;
        fs::rename(stage, &output)?;
        self.report["published"] = json!(true);
        self.report["output"] = json!(output);
        state["latestPublishedSequence"] = json!(seq);
        state["latestPublishedFile"] = json!(filename);
        write(&path, &state)?;
        let range = &self.report["range"];
        write(
            &self.dir.join("latest-preview.json"),
            &json!({
                "sequence": seq,
                "fingerprint": snapshot.fingerprint,
                "range": range,
                "totalFrames": plan.frames,
                "fullFilm": range==&json!([0,plan.frames]),
                "output": output,
                "details": details,
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_plan_cannot_replace_a_newer_plan_or_report() -> Result<()> {
        let root = std::env::temp_dir().join(format!("edit-order-{}", std::process::id()));
        fs::create_dir(&root)?;
        let mut build = Build {
            dir: root.clone(),
            started: Instant::now(),
            location: json!({}),
            report: json!({"sequence":2}),
        };
        build.write_plan(&json!({"frames":24}))?;
        build.report["sequence"] = json!(1);
        build.write_plan(&json!({"frames":48}))?;
        assert_eq!(read(&root.join("plan.json"))?["frames"], 24);
        write(&root.join("report.json"), &json!({"sequence":4}))?;
        build.report["sequence"] = json!(3);
        build.write_plan(&json!({"frames":72}))?;
        assert_eq!(read(&root.join("plan.json"))?["frames"], 24);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn fingerprint_tracks_imports_and_assets_independent_of_discovery_order() -> Result<()> {
        let root = std::env::temp_dir().join(format!("edit-snapshot-{}", std::process::id()));
        fs::create_dir(&root)?;
        let source = root.join("title.rs");
        let asset = root.join("badge.svg");
        fs::write(&source, "const TITLE: u32 = 1;")?;
        fs::write(&asset, "<svg/>")?;
        let plan = Plan::new([640, 360], [30000, 1001])
            .scene(crate::Scene::new("title", 30).draw(|_| Ok(())))
            .compile("sample")?;
        let snapshot = Snapshot::new(vec![source.clone(), asset.clone()], &plan)?;
        let reordered = Snapshot::new(vec![asset.clone(), source.clone()], &plan)?;
        assert_eq!(snapshot.fingerprint, reordered.fingerprint);
        fs::write(source, "const TITLE: u32 = 2;")?;
        let changed = Snapshot::hash(&snapshot.paths, &plan)?;
        assert_ne!(snapshot.fingerprint, changed);
        fs::write(asset, "<svg><rect/></svg>")?;
        assert_ne!(changed, Snapshot::hash(&snapshot.paths, &plan)?);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
