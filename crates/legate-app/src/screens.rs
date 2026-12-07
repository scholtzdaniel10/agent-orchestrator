//! Computer use in the app: the screens hub behind the orchestrator's `Screens` port, and the
//! Screens panel's pushes.

use std::sync::Arc;

use legate_computer::{Hub, OpenRequest};
use legate_core::BridgeInfo;
use legate_router::{BoxFuture, ScreenJob, Screens};
use tokio::sync::broadcast;

use crate::event::AppEvent;

/// Jobs that use a computer get their screens here.
pub(crate) struct JobScreens {
    pub hub: Arc<Hub>,
}

impl Screens for JobScreens {
    fn open(&self, job: ScreenJob) -> BoxFuture<'_, Result<BridgeInfo, String>> {
        let hub = Arc::clone(&self.hub);
        Box::pin(async move {
            let request = OpenRequest::for_job(&job.id, &job.title, &job.computer, job.access);
            // The browser starts on a worker thread, so a slow start never holds up the app.
            let opened = tokio::spawn(async move { hub.open(request).await })
                .await
                .map_err(|err| err.to_string())?;
            opened
                .map(|(_, bridge)| bridge)
                .map_err(|err| err.to_string())
        })
    }

    fn close(&self, job_id: &str) -> BoxFuture<'_, ()> {
        let hub = Arc::clone(&self.hub);
        let job_id = job_id.to_string();
        Box::pin(async move {
            let _ = tokio::spawn(async move { hub.close_for_job(&job_id).await }).await;
        })
    }
}

/// Push the screens list to the windows whenever it changes.
pub(crate) fn forward(hub: &Arc<Hub>, events: broadcast::Sender<AppEvent>) {
    let mut list = hub.watch();
    tokio::spawn(async move {
        while list.changed().await.is_ok() {
            let screens = list.borrow_and_update().clone();
            if events.send(AppEvent::Screens(screens)).is_err() {
                // Nobody listens yet; keep going for the next window.
            }
        }
    });
}
