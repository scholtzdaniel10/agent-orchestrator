//! A small Chrome DevTools Protocol client over one WebSocket, in flat-session mode.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::error::{ScreenError, ScreenResult};

/// How long one command may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// An event from the browser.
#[derive(Debug, Clone)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    /// The page session it came from; `None` for browser-level events.
    pub session: Option<String>,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

/// One connection to a browser's DevTools endpoint.
pub struct Cdp {
    out: mpsc::UnboundedSender<Message>,
    pending: Pending,
    next: AtomicU64,
    events: broadcast::Sender<CdpEvent>,
    closed: Arc<AtomicBool>,
}

impl Cdp {
    /// Connect to `ws://127.0.0.1:<port>/devtools/browser/<id>`.
    pub async fn connect(url: &str) -> ScreenResult<Arc<Self>> {
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(256 << 20);
        config.max_frame_size = Some(256 << 20);
        let (socket, _) = tokio_tungstenite::connect_async_with_config(url, Some(config), false)
            .await
            .map_err(|err| {
                ScreenError::Unavailable(format!("could not reach the browser: {err}"))
            })?;
        let (mut sink, mut stream) = socket.split();
        let (out, mut out_rx) = mpsc::unbounded_channel::<Message>();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let (events, _) = broadcast::channel(512);
        let closed = Arc::new(AtomicBool::new(false));

        tokio::spawn(async move {
            while let Some(message) = out_rx.recv().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        let reader_pending = Arc::clone(&pending);
        let reader_events = events.clone();
        let reader_closed = Arc::clone(&closed);
        tokio::spawn(async move {
            while let Some(message) = stream.next().await {
                let text = match message {
                    Ok(Message::Text(text)) => text.to_string(),
                    Ok(Message::Binary(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => continue,
                };
                let Ok(value) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                route(&value, &reader_pending, &reader_events);
            }
            reader_closed.store(true, Ordering::SeqCst);
            // Fail everything still waiting.
            let waiting: Vec<_> = lock(&reader_pending).drain().collect();
            for (_, sender) in waiting {
                let _ = sender.send(Err("the browser closed".to_string()));
            }
        });

        Ok(Arc::new(Self {
            out,
            pending,
            next: AtomicU64::new(1),
            events,
            closed,
        }))
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Every event from now on.
    pub fn events(&self) -> broadcast::Receiver<CdpEvent> {
        self.events.subscribe()
    }

    /// Send a command and wait for its result.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> ScreenResult<Value> {
        self.call_with(method, params, session, CALL_TIMEOUT).await
    }

    pub async fn call_with(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        timeout: Duration,
    ) -> ScreenResult<Value> {
        if self.is_closed() {
            return Err(ScreenError::Closed);
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = Value::String(session.to_string());
        }
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        if self
            .out
            .send(Message::Text(message.to_string().into()))
            .is_err()
        {
            lock(&self.pending).remove(&id);
            return Err(ScreenError::Closed);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(message))) => Err(ScreenError::Failed(format!("{method}: {message}"))),
            Ok(Err(_)) => Err(ScreenError::Closed),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(ScreenError::Failed(format!(
                    "the browser did not answer {method} in {} seconds",
                    timeout.as_secs()
                )))
            }
        }
    }

    /// Send without waiting (acknowledgements).
    pub fn notify(&self, method: &str, params: Value, session: Option<&str>) {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = Value::String(session.to_string());
        }
        let _ = self.out.send(Message::Text(message.to_string().into()));
    }

    /// Close the socket.
    pub fn close(&self) {
        let _ = self.out.send(Message::Close(None));
    }
}

fn route(value: &Value, pending: &Pending, events: &broadcast::Sender<CdpEvent>) {
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        let Some(sender) = lock(pending).remove(&id) else {
            return;
        };
        let outcome = match value.get("error") {
            Some(error) => Err(error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("failed")
                .to_string()),
            None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = sender.send(outcome);
        return;
    }
    if let Some(method) = value.get("method").and_then(Value::as_str) {
        let _ = events.send(CdpEvent {
            method: method.to_string(),
            params: value.get("params").cloned().unwrap_or(Value::Null),
            session: value
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_reach_their_caller_and_events_everyone() {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let (events, mut rx) = broadcast::channel(8);
        let (tx, mut reply) = oneshot::channel();
        lock(&pending).insert(7, tx);
        route(&json!({"id": 7, "result": {"ok": true}}), &pending, &events);
        assert_eq!(reply.try_recv().unwrap(), Ok(json!({"ok": true})));

        let (tx, mut reply) = oneshot::channel();
        lock(&pending).insert(8, tx);
        route(
            &json!({"id": 8, "error": {"message": "No node"}}),
            &pending,
            &events,
        );
        assert_eq!(reply.try_recv().unwrap(), Err("No node".to_string()));

        route(
            &json!({"method": "Page.loadEventFired", "params": {}, "sessionId": "S1"}),
            &pending,
            &events,
        );
        let event = rx.try_recv().unwrap();
        assert_eq!(event.method, "Page.loadEventFired");
        assert_eq!(event.session.as_deref(), Some("S1"));
    }
}
