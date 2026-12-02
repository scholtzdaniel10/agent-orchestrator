//! The live view: each screen as an MJPEG stream an `<img>` can show, on `127.0.0.1` behind a
//! secret path. Pictures only flow while someone watches.

use std::convert::Infallible;
use std::net::Ipv4Addr;
use std::sync::{Arc, Weak};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::error::{ScreenError, ScreenResult};
use crate::hub::{Entry, Hub};
use crate::screen::Shot;

const BOUNDARY: &str = "legateframe";

pub(crate) struct LiveServer {
    port: u16,
    secret: String,
    task: JoinHandle<()>,
}

#[derive(Clone)]
struct Live {
    hub: Weak<Hub>,
    secret: String,
    port: u16,
}

impl LiveServer {
    pub(crate) async fn start(hub: Weak<Hub>) -> ScreenResult<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(ScreenError::failed)?;
        let port = listener.local_addr().map_err(ScreenError::failed)?.port();
        let secret = format!(
            "{}{}{}",
            crate::hub::short_token()?,
            crate::hub::short_token()?,
            crate::hub::short_token()?
        );
        let state = Live {
            hub,
            secret: secret.clone(),
            port,
        };
        let app = Router::new()
            .route("/{secret}/{id}/live", get(stream))
            .route("/{secret}/{id}/shot", get(shot))
            .with_state(state);
        let task = tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, app).await {
                tracing::warn!("live view server stopped: {err}");
            }
        });
        Ok(Self { port, secret, task })
    }

    /// `http://127.0.0.1:<port>/<secret>`.
    pub(crate) fn base(&self) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, self.secret)
    }

    pub(crate) fn stop(self) {
        self.task.abort();
    }
}

/// Only Legate's own pages on this computer: the right secret, and a local Host (a web page
/// that points a domain name at 127.0.0.1 sends its own name).
fn allowed(live: &Live, secret: &str, headers: &HeaderMap) -> bool {
    if !constant_eq(secret.as_bytes(), live.secret.as_bytes()) {
        return false;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    host == format!("127.0.0.1:{}", live.port) || host == format!("localhost:{}", live.port)
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn entry(live: &Live, id: &str) -> Option<(Arc<Hub>, Arc<Entry>)> {
    let hub = live.hub.upgrade()?;
    let entry = hub.entry(id).ok()?;
    Some((hub, entry))
}

async fn shot(
    State(live): State<Live>,
    Path((secret, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !allowed(&live, &secret, &headers) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(hub) = live.hub.upgrade() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match hub.shot(&id).await {
        Ok(shot) => {
            let mut response = Body::from(shot.jpeg.clone()).into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// Leaves when the stream is dropped (the `<img>` went away).
struct Viewer {
    hub: Arc<Hub>,
    entry: Arc<Entry>,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.hub.viewer_left(&self.entry);
    }
}

async fn stream(
    State(live): State<Live>,
    Path((secret, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !allowed(&live, &secret, &headers) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some((hub, entry)) = entry(&live, &id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut frames = entry.frames.subscribe();
    hub.viewer_joined(&entry).await;
    let first = frames.borrow_and_update().clone();
    let viewer = Viewer { hub, entry };
    let body = futures_util::stream::unfold(
        (frames, viewer, first),
        |(mut frames, viewer, pending)| async move {
            let frame = match pending {
                Some(frame) => frame,
                None => loop {
                    if frames.changed().await.is_err() {
                        return None;
                    }
                    if let Some(frame) = frames.borrow_and_update().clone() {
                        break frame;
                    }
                },
            };
            Some((
                Ok::<Bytes, Infallible>(part(&frame)),
                (frames, viewer, None),
            ))
        },
    );
    let mut response = Body::from_stream(body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("multipart/x-mixed-replace; boundary=legateframe"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// One MJPEG part.
fn part(shot: &Shot) -> Bytes {
    let mut out = format!(
        "--{BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
        shot.jpeg.len()
    )
    .into_bytes();
    out.extend_from_slice(&shot.jpeg);
    out.extend_from_slice(b"\r\n");
    Bytes::from(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_frame_one_jpeg_each() {
        let bytes = part(&Shot {
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9],
            width: 1,
            height: 1,
        });
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.starts_with(
                "--legateframe\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\n\r\n"
            )
        );
        assert!(bytes.ends_with(&[0xFF, 0xD9, b'\r', b'\n']));
    }

    #[test]
    fn only_local_hosts_with_the_secret_get_in() {
        let live = Live {
            hub: Weak::new(),
            secret: "abc".to_string(),
            port: 4000,
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:4000"));
        assert!(allowed(&live, "abc", &headers));
        assert!(!allowed(&live, "abd", &headers));
        headers.insert(header::HOST, HeaderValue::from_static("evil.test:4000"));
        assert!(!allowed(&live, "abc", &headers));
    }
}
