//! Loopback monitor for a live film or a directory of completed previews.
pub mod live;
mod preview;

use axum::{
    Router,
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
    serve::ListenerExt,
};
use preview::Previews;
use std::{
    io::{Error, ErrorKind, Read, Result, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::net::TcpListener;
use tower_http::set_header::SetResponseHeaderLayer;

include!(concat!(env!("OUT_DIR"), "/web.rs"));

const PORT: u16 = 4317;

/// Serve a project until stopped. Without a port, use the first free one from 4317.
pub fn play(root: PathBuf, port: Option<u16>, start: Option<fn(live::Publisher)>) -> Result<()> {
    tokio::runtime::Runtime::new()?.block_on(serve(root, port, start))
}

async fn serve(root: PathBuf, port: Option<u16>, start: Option<fn(live::Publisher)>) -> Result<()> {
    let ports = port.map_or(PORT..=PORT + 20, |p| p..=p);
    let mut listener = None;
    // An earlier port may have become free since this project started.
    for port in ports.clone() {
        if port != 0 && playing(port, &root, start.is_some()) {
            println!("Already playing at http://127.0.0.1:{port}/");
            return Ok(());
        }
    }
    for port in ports {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Ok(found) => {
                listener = Some(found);
                break;
            }
            Err(e) if e.kind() == ErrorKind::AddrInUse => {
                if playing(port, &root, start.is_some()) {
                    println!("Already playing at http://127.0.0.1:{port}/");
                    return Ok(());
                }
            }
            Err(e) => return Err(e),
        }
    }
    let listener =
        listener.ok_or_else(|| Error::new(ErrorKind::AddrInUse, "No free port for the player"))?;
    println!(
        "Playing {} at http://{}/",
        root.display(),
        listener.local_addr()?
    );
    let project = format!("{} {}", start.is_some(), root.display());
    let player = if let Some(start) = start {
        live::routes(start).route(
            "/api/preview",
            get(|| async { axum::Json(serde_json::json!({"live": true})) }),
        )
    } else {
        Router::new()
            .route("/api/preview", get(preview::current))
            .route("/api/media/{name}", get(preview::media))
            .with_state(Previews(root.join("previews")))
    };
    let app = player
        .route("/api/project", get(|| async { project }))
        .fallback(file)
        .layer(SetResponseHeaderLayer::overriding(
            "cross-origin-resource-policy".parse().unwrap(),
            HeaderValue::from_static("same-origin"),
        ));
    // Disable Nagle on loopback WebSockets to cut tail latency ~8x.
    let listener = listener.tap_io(|stream| {
        let _ = stream.set_nodelay(true);
    });
    axum::serve(listener, app).await
}

/// Ask whoever holds a port whether it already plays this project.
fn playing(port: u16, root: &Path, live: bool) -> bool {
    let wait = Duration::from_millis(500);
    let ask = || -> Result<String> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = TcpStream::connect_timeout(&address, wait)?;
        stream.set_read_timeout(Some(wait))?;
        stream.write_all(b"GET /api/project HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n")?;
        let mut reply = String::new();
        stream.take(8192).read_to_string(&mut reply)?;
        Ok(reply)
    };
    ask().is_ok_and(|reply| {
        reply
            .split_once("\r\n\r\n")
            .is_some_and(|(_, body)| body == format!("{live} {}", root.display()))
    })
}

async fn file(uri: Uri) -> Response {
    let name = match uri.path() {
        "/" => "index.html",
        path => &path[1..],
    };
    let Some((_, bytes)) = FILES.iter().find(|(file, _)| *file == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, kind)], *bytes).into_response()
}
