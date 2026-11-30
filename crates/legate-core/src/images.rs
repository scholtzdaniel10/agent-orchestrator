//! Images attached to a Lead message.
//!
//! Every CLI Legate drives can open a file, so an image travels as a file: Legate saves it and
//! the prompt names it, one `[Attached image: <path>]` line each, after the message. The same
//! lines come back when a session is read again (`claude_history`), where they become the
//! message's `images` instead of text.

use serde_json::Value;

const OPEN: &str = "[Attached image: ";
const CLOSE: char = ']';

/// The key a message's attached image paths sit under in `LeadMessage::extra`.
pub const IMAGES_KEY: &str = "images";

/// `text` with a line naming each image, for the CLI. Unchanged when there are none.
pub fn attach_images(text: &str, paths: &[String]) -> String {
    if paths.is_empty() {
        return text.to_string();
    }
    let lines = paths
        .iter()
        .map(|path| format!("{OPEN}{path}{CLOSE}"))
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        lines
    } else {
        format!("{text}\n\n{lines}")
    }
}

/// The message without its image lines, and the paths those lines named.
pub fn split_attached_images(text: &str) -> (String, Vec<String>) {
    let mut paths = Vec::new();
    let kept = text
        .lines()
        .filter(|line| {
            let line = line.trim();
            match line
                .strip_prefix(OPEN)
                .and_then(|rest| rest.strip_suffix(CLOSE))
            {
                Some(path) if !path.trim().is_empty() => {
                    paths.push(path.trim().to_string());
                    false
                }
                _ => true,
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if paths.is_empty() {
        return (text.to_string(), paths);
    }
    (kept.trim_end().to_string(), paths)
}

/// The image paths as the value stored under [`IMAGES_KEY`].
pub fn images_value(paths: &[String]) -> Value {
    Value::Array(paths.iter().cloned().map(Value::String).collect())
}

#[cfg(test)]
mod tests {
    use super::{attach_images, split_attached_images};

    #[test]
    fn images_go_out_as_lines_and_come_back_as_paths() {
        let paths = vec![
            r"C:\data\attachments\a.png".to_string(),
            "/tmp/b.jpg".to_string(),
        ];
        let prompt = attach_images("What is wrong here?", &paths);
        assert_eq!(
            prompt,
            "What is wrong here?\n\n[Attached image: C:\\data\\attachments\\a.png]\n[Attached image: /tmp/b.jpg]"
        );
        assert_eq!(
            split_attached_images(&prompt),
            ("What is wrong here?".to_string(), paths)
        );
    }

    #[test]
    fn an_image_alone_and_no_image_at_all() {
        let paths = vec!["/tmp/a.png".to_string()];
        assert_eq!(attach_images("  ", &paths), "[Attached image: /tmp/a.png]");
        assert_eq!(
            split_attached_images("[Attached image: /tmp/a.png]"),
            (String::new(), paths)
        );
        assert_eq!(attach_images("hi", &[]), "hi");
        assert_eq!(
            split_attached_images("a [Attached image: x] inside a line stays\n"),
            (
                "a [Attached image: x] inside a line stays\n".to_string(),
                Vec::new()
            )
        );
    }
}
