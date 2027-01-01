use axum::{
    Json,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio::fs;
use tower_http::services::ServeFile;

#[derive(Clone)]
pub struct Previews(pub PathBuf);

// Accept only a single published filename. The server never evaluates project code.
fn published(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && (name.ends_with(".mp4") || name.ends_with(".webm"))
}

impl Previews {
    async fn available(&self) -> std::io::Result<bool> {
        match fs::symlink_metadata(&self.0).await {
            Ok(meta) => Ok(meta.is_dir()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    // An external renderer can publish a movie with no Edit metadata. Never
    // associate the last Edit build with a different file or follow symlinks.
    async fn details(&self, name: &str) -> Option<Value> {
        let dir = self.0.parent()?.join(".edit");
        if !fs::symlink_metadata(&dir).await.ok()?.is_dir() {
            return None;
        }
        let path = dir.join("latest-preview.json");
        let meta = fs::symlink_metadata(&path).await.ok()?;
        if !meta.is_file() || meta.len() > 4 << 20 {
            return None;
        }
        let mut latest: Value = serde_json::from_slice(&fs::read(path).await.ok()?).ok()?;
        if latest["output"] != format!("previews/{name}") {
            return None;
        }
        Some(latest.get_mut("details")?.take())
    }

    pub async fn latest(&self) -> std::io::Result<Option<String>> {
        if !self.available().await? {
            return Ok(None);
        }
        let mut entries = fs::read_dir(&self.0).await?;
        let mut newest = None;
        while let Some(entry) = entries.next_entry().await? {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !published(&name) {
                continue;
            }
            let Ok(meta) = entry.metadata().await else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            newest = newest.max(Some((meta.modified()?, name)));
        }
        Ok(newest.map(|(_, name)| name))
    }
}

pub async fn current(State(previews): State<Previews>) -> Result<Json<Value>, StatusCode> {
    let name = previews
        .latest()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let details = match &name {
        Some(name) => previews.details(name).await,
        None => None,
    };
    Ok(Json(json!({"name": name, "details": details})))
}

pub async fn media(
    State(previews): State<Previews>,
    Path(name): Path<String>,
    req: Request,
) -> Response {
    let file = previews.0.join(&name);
    if !published(&name)
        || !previews.available().await.unwrap_or(false)
        || !fs::symlink_metadata(&file)
            .await
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ServeFile::new(file).try_call(req).await {
        Ok(response) => response.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exposes_only_published_names() {
        for name in [
            "../other.mp4",
            "/source.mp4",
            ".staging.mp4",
            "draft.mp4.part",
            "assets/a.mp4",
            "audio.wav",
            "clip.html",
        ] {
            assert!(!published(name));
        }
        assert!(published("take-01_v2.mp4"));
        assert!(published("0003.webm"));
    }

    #[tokio::test]
    async fn empty_workspace_is_idle() {
        let previews = Previews(PathBuf::from("missing-preview-dir"));
        assert_eq!(previews.latest().await.unwrap(), None);
    }
}
