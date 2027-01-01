mod agent;
mod preview;

use axum::{Router, http::HeaderValue, routing::get};
use preview::Previews;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use std::sync::Arc;
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let port = std::env::var("EDIT_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(4317);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let url = format!("http://{}/", listener.local_addr()?);
    let previews = Previews(std::env::current_dir()?.join(".edit/previews"));
    println!(
        "Monitor {url}  •  MCP {url}mcp\nReading {}",
        previews.0.display()
    );

    let agent = agent::Agent {
        previews: previews.clone(),
        url,
    };
    let service = StreamableHttpService::new(
        move || Ok(agent.clone()),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .enforce_origin_validation(),
    );
    let app = Router::new()
        .route("/api/health", get(|| async { "ready" }))
        .route("/api/preview", get(preview::current))
        .route("/api/media/{name}", get(preview::media))
        .route_service("/mcp", service)
        .with_state(previews)
        .fallback_service(ServeDir::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../build/web"
        )))
        .layer(SetResponseHeaderLayer::overriding(
            "cross-origin-resource-policy".parse().unwrap(),
            HeaderValue::from_static("same-origin"),
        ));
    axum::serve(listener, app).await
}
