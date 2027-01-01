//! One persistent renderer per project. Only the CLI can replace it.
//! A request carries the revision it belongs to, so a seek cannot cross a reload.
use axum::{
    Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use bytes::Bytes;
use serde_json::{Value, json};
use std::{collections::VecDeque, thread};
use tokio::sync::{mpsc, oneshot, watch};

pub type Reply = Result<Bytes, String>;
pub type RequestTx = mpsc::UnboundedSender<(u8, u64, oneshot::Sender<Reply>)>;

#[derive(Clone, Default)]
struct Revision {
    info: Value,
    render: Option<RequestTx>,
    error: Option<String>,
}

pub struct Publisher(watch::Sender<Revision>);

impl Publisher {
    pub fn publish(&self, info: Value, render: RequestTx) {
        self.0.send_replace(Revision {
            info,
            render: Some(render),
            error: None,
        });
    }
    pub fn failed(&self, message: String) {
        self.0.send_modify(|r| r.error = Some(message));
    }
}

pub fn routes(start: fn(Publisher)) -> Router {
    let (tx, rx) = watch::channel(Revision::default());
    thread::spawn(move || start(Publisher(tx)));
    Router::new()
        .route("/api/live", get(upgrade))
        .with_state(rx)
}

async fn upgrade(
    State(rx): State<watch::Receiver<Revision>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let origin = headers.get("origin").and_then(|h| h.to_str().ok());
    if !matches!(host.split(':').next(), Some("127.0.0.1" | "localhost"))
        || origin != Some(format!("http://{host}").as_str())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(128)
        .on_upgrade(move |socket| monitor(socket, rx))
}

async fn monitor(mut socket: WebSocket, mut rx: watch::Receiver<Revision>) {
    let mut current = rx.borrow_and_update().clone();
    loop {
        let info = json!({"film": current.info, "error": current.error});
        if socket
            .send(Message::Text(info.to_string().into()))
            .await
            .is_err()
        {
            return;
        }
        let mut pending: VecDeque<oneshot::Receiver<Reply>> = VecDeque::with_capacity(8);
        loop {
            let has_pending = !pending.is_empty();
            tokio::select! {
                biased;
                change = rx.changed() => {
                    if change.is_err() { return; }
                    current = rx.borrow_and_update().clone();
                    pending.clear();
                    break;
                }
                reply = async { pending.front_mut().unwrap().await }, if has_pending => {
                    pending.pop_front();
                    let message = match reply {
                        Ok(Ok(bytes)) => Message::Binary(bytes),
                        Ok(Err(error)) => Message::Text(json!({"failed": error}).to_string().into()),
                        Err(_) => return,
                    };
                    if socket.send(message).await.is_err() { return; }
                }
                message = socket.recv(), if pending.len() < 8 => {
                    let Some(Ok(message)) = message else { return };
                    let Message::Text(text) = message else {
                        if matches!(message, Message::Close(_)) { return; }
                        continue;
                    };
                    let Ok((revision, kind, index)) = serde_json::from_str::<(u64, u8, u64)>(&text) else { return };
                    let Some(render) = current.render.as_ref() else { continue };
                    if current.info["revision"] != revision { continue; }
                    if kind > 2 || index >= current.info["frames"].as_u64().unwrap_or(0) { return; }
                    let (tx, rx_reply) = oneshot::channel();
                    if render.send((kind, index, tx)).is_err() { return; }
                    pending.push_back(rx_reply);
                }
            }
        }
    }
}
