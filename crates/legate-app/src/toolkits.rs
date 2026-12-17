//! Legate's code tools for job runs, behind the orchestrator's `Toolkits` port: one loopback MCP
//! server per running job, opening only the folder the job runs in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use legate_bridge::{Bridge, serve_bridge, toolkit::toolkit_tools};
use legate_core::BridgeInfo;
use legate_router::Toolkits;

#[derive(Default)]
pub(crate) struct JobToolkits {
    open: RefCell<HashMap<String, Bridge>>,
}

impl Toolkits for JobToolkits {
    fn open(&self, job_id: &str, folder: &str) -> Option<BridgeInfo> {
        let root = Path::new(folder);
        if !root.is_dir() {
            return None;
        }
        match serve_bridge(toolkit_tools(root.to_path_buf())) {
            Ok(bridge) => {
                let info = bridge.info().clone();
                self.open.borrow_mut().insert(job_id.to_string(), bridge);
                Some(info)
            }
            Err(err) => {
                tracing::warn!("code tools for job {job_id} did not start: {err}");
                None
            }
        }
    }

    fn close(&self, job_id: &str) {
        // Dropping the bridge stops its server.
        self.open.borrow_mut().remove(job_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_job_folder_gets_its_own_tools_and_a_missing_one_none() {
        let toolkits = JobToolkits::default();
        let folder = std::env::temp_dir();
        let info = toolkits
            .open("job-1", &folder.to_string_lossy())
            .expect("tools on a real folder");
        assert!(info.url.starts_with("http://127.0.0.1:"));
        assert_eq!(
            info.tools,
            ["outline", "read_symbol", "find_symbol", "references"]
        );
        assert!(toolkits.open("job-2", "Z:/no/such/folder").is_none());
        toolkits.close("job-1");
        assert!(toolkits.open.borrow().is_empty());
    }
}
