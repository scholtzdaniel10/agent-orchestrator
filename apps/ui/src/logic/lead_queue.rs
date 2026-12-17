//! Messages typed while the Lead is replying: kept in order and sent one at a time once it is
//! free again.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedImage {
    pub name: String,
    /// The image as a `data:` URL.
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub id: u64,
    pub text: String,
    pub images: Vec<QueuedImage>,
}

/// Add a message to the end; an empty one (no text, no images) is not added.
pub fn push(queue: &mut Vec<Queued>, text: &str, images: Vec<QueuedImage>) -> bool {
    if text.trim().is_empty() && images.is_empty() {
        return false;
    }
    let id = queue.iter().map(|item| item.id).max().unwrap_or(0) + 1;
    queue.push(Queued {
        id,
        text: text.to_string(),
        images,
    });
    true
}

pub fn remove(queue: &mut Vec<Queued>, id: u64) -> Option<Queued> {
    let at = queue.iter().position(|item| item.id == id)?;
    Some(queue.remove(at))
}

/// The next message to send, unless the Lead is busy.
pub fn take_next(queue: &mut Vec<Queued>, busy: bool) -> Option<Queued> {
    (!busy && !queue.is_empty()).then(|| queue.remove(0))
}

/// Return a message the Lead could not take yet to the front.
pub fn put_back(queue: &mut Vec<Queued>, item: Queued) {
    queue.insert(0, item);
}

/// The Lead refused because a turn was already running, so the message should wait.
pub fn lead_was_busy(error: &str) -> bool {
    error.contains("lead is busy")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(name: &str) -> QueuedImage {
        QueuedImage {
            name: name.to_string(),
            data: format!("data:image/png;base64,{name}"),
        }
    }

    #[test]
    fn empty_messages_are_not_queued() {
        let mut queue = Vec::new();
        assert!(!push(&mut queue, "  \n", Vec::new()));
        assert!(queue.is_empty());
        assert!(push(&mut queue, "", vec![image("a")]));
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn messages_go_out_in_the_order_typed_and_only_when_free() {
        let mut queue = Vec::new();
        push(&mut queue, "first", Vec::new());
        push(&mut queue, "second", Vec::new());
        assert_eq!(take_next(&mut queue, true), None);
        assert_eq!(queue.len(), 2);
        let first = take_next(&mut queue, false).expect("first");
        assert_eq!(first.text, "first");
        assert_eq!(take_next(&mut queue, false).expect("second").text, "second");
        assert_eq!(take_next(&mut queue, false), None);
    }

    #[test]
    fn a_message_the_lead_was_too_busy_for_goes_back_to_the_front() {
        let mut queue = Vec::new();
        push(&mut queue, "first", Vec::new());
        push(&mut queue, "second", Vec::new());
        let first = take_next(&mut queue, false).expect("first");
        put_back(&mut queue, first);
        assert_eq!(queue[0].text, "first");
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn ids_stay_unique_after_removing() {
        let mut queue = Vec::new();
        push(&mut queue, "a", Vec::new());
        push(&mut queue, "b", Vec::new());
        let a = queue[0].id;
        assert_eq!(remove(&mut queue, a).expect("removed").text, "a");
        assert_eq!(remove(&mut queue, a), None);
        push(&mut queue, "c", Vec::new());
        assert_ne!(queue[0].id, queue[1].id);
    }

    #[test]
    fn only_the_busy_error_keeps_a_message_queued() {
        assert!(lead_was_busy("lead is busy"));
        assert!(lead_was_busy(
            "Error invoking remote method 'send_lead': lead is busy"
        ));
        assert!(!lead_was_busy("no plan is available"));
    }
}
