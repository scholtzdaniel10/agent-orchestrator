//! Terminal resizes, applied away from the caller's thread.
//!
//! On Windows a ConPTY resize can wait on the console host for a long time, or for good. The
//! host calls `resize` from the backend's one thread, so a resize that never returned froze
//! every button in the app (hang reports named `resize_terminal`). Here a resize only records
//! the wanted size; a worker thread per terminal applies it. Sizes asked for while the worker
//! is busy collapse into the newest one, and a size the terminal already has is skipped, so a
//! window dragged across monitors (dozens of resizes a second) costs a handful of real ones.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::syncutil::lock;

/// The sizes one terminal is waiting for and has.
#[derive(Debug, Default)]
pub(crate) struct Resizes {
    /// The newest size asked for and not applied yet.
    pending: Mutex<Option<(u16, u16)>>,
    /// The size the terminal has now.
    applied: Mutex<Option<(u16, u16)>>,
    /// Whether a worker is draining `pending`.
    busy: AtomicBool,
}

impl Resizes {
    /// Starts out knowing the size the terminal was opened with.
    pub(crate) fn opened_at(cols: u16, rows: u16) -> Arc<Self> {
        Arc::new(Self {
            applied: Mutex::new(Some((cols, rows))),
            ..Self::default()
        })
    }

    /// Records `cols` × `rows` as wanted. Returns `true` when the caller must start a worker
    /// (none is running); `false` when the running one will pick the size up.
    pub(crate) fn want(&self, cols: u16, rows: u16) -> bool {
        *lock(&self.pending) = Some((cols, rows));
        !self.busy.swap(true, Ordering::SeqCst)
    }

    /// The worker's loop: applies the newest wanted size until none is left. `apply` does the
    /// real resize and says whether it worked.
    pub(crate) fn drain(&self, mut apply: impl FnMut(u16, u16) -> bool) {
        loop {
            let next = lock(&self.pending).take();
            let Some(size) = next else {
                self.busy.store(false, Ordering::SeqCst);
                // A size may have come in between the take and the store, after its caller saw
                // this worker still busy. Pick it up unless a new worker already did.
                if lock(&self.pending).is_some() && !self.busy.swap(true, Ordering::SeqCst) {
                    continue;
                }
                return;
            };
            if *lock(&self.applied) == Some(size) {
                continue;
            }
            if apply(size.0, size.1) {
                *lock(&self.applied) = Some(size);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Resizes;

    #[test]
    fn the_first_want_starts_a_worker_and_later_ones_join_it() {
        let resizes = Resizes::opened_at(80, 24);
        assert!(resizes.want(100, 30), "nothing running yet");
        assert!(!resizes.want(120, 40), "the worker will pick this up");
        let mut applied = Vec::new();
        resizes.drain(|cols, rows| {
            applied.push((cols, rows));
            true
        });
        assert_eq!(applied, vec![(120, 40)], "only the newest size is applied");
        assert!(
            resizes.want(90, 20),
            "the worker finished, so a new one starts"
        );
    }

    #[test]
    fn a_size_the_terminal_already_has_is_skipped() {
        let resizes = Resizes::opened_at(80, 24);
        assert!(resizes.want(80, 24));
        let mut calls = 0;
        resizes.drain(|_, _| {
            calls += 1;
            true
        });
        assert_eq!(calls, 0);
    }

    #[test]
    fn a_failed_resize_is_tried_again_next_time() {
        let resizes = Resizes::opened_at(80, 24);
        assert!(resizes.want(100, 30));
        resizes.drain(|_, _| false);
        assert!(resizes.want(100, 30));
        let mut calls = 0;
        resizes.drain(|_, _| {
            calls += 1;
            true
        });
        assert_eq!(calls, 1, "the size never took, so it is not skipped");
    }

    #[test]
    fn a_size_wanted_while_the_worker_drains_is_applied_by_it() {
        let resizes = Resizes::opened_at(80, 24);
        assert!(resizes.want(100, 30));
        let mut applied = Vec::new();
        let mut asked = false;
        resizes.drain(|cols, rows| {
            applied.push((cols, rows));
            if !asked {
                asked = true;
                assert!(!resizes.want(110, 35), "the worker is still busy");
            }
            true
        });
        assert_eq!(applied, vec![(100, 30), (110, 35)]);
    }
}
