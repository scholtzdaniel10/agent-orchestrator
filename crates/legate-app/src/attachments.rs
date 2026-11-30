//! Images attached to a Lead message, kept as files in `<data dir>/attachments`.
//!
//! The window sends each image as a `data:` URL. Here it is checked (a picture type, a sane
//! size), decoded and written under a fresh name; the Lead passes the path to the CLI. The
//! window reads one back only from this folder, to show it in the chat.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;

/// The most images one message may carry.
pub const MAX_IMAGES: usize = 6;
/// The largest image accepted, in bytes.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// One image as the window sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ImageUpload {
    /// The file's own name, when it had one (only used in error messages).
    #[serde(default)]
    pub name: String,
    /// `data:<type>;base64,<bytes>`.
    pub data: String,
}

const TYPES: [(&str, &str); 4] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
];

/// The folder attachments live in.
pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("attachments")
}

/// Checks and writes `uploads` to `dir`. Returns their paths, in order.
pub fn save(dir: &Path, uploads: &[ImageUpload]) -> Result<Vec<String>, String> {
    if uploads.len() > MAX_IMAGES {
        return Err(format!("At most {MAX_IMAGES} images go with one message."));
    }
    let decoded = uploads.iter().map(decode).collect::<Result<Vec<_>, _>>()?;
    if decoded.is_empty() {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(dir).map_err(|err| format!("Could not keep the image: {err}"))?;
    decoded
        .into_iter()
        .map(|(ext, bytes)| {
            let path = dir.join(format!("{}.{ext}", uuid::Uuid::new_v4()));
            std::fs::write(&path, bytes)
                .map_err(|err| format!("Could not keep the image: {err}"))?;
            Ok(path.to_string_lossy().into_owned())
        })
        .collect()
}

fn decode(upload: &ImageUpload) -> Result<(&'static str, Vec<u8>), String> {
    let name = if upload.name.trim().is_empty() {
        "The image"
    } else {
        upload.name.trim()
    };
    let rest = upload
        .data
        .strip_prefix("data:")
        .ok_or_else(|| format!("{name} could not be read."))?;
    let (mime, payload) = rest
        .split_once(";base64,")
        .ok_or_else(|| format!("{name} could not be read."))?;
    let ext = TYPES
        .iter()
        .find(|(kind, _)| kind.eq_ignore_ascii_case(mime))
        .map(|(_, ext)| *ext)
        .ok_or_else(|| format!("{name} is not a PNG, JPEG, GIF or WebP picture."))?;
    // A rough size check before decoding: base64 is four characters per three bytes.
    if payload.len() / 4 * 3 > MAX_IMAGE_BYTES + 3 {
        return Err(format!("{name} is larger than 10 MB."));
    }
    let bytes = STANDARD
        .decode(payload.trim())
        .map_err(|_| format!("{name} could not be read."))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!("{name} is larger than 10 MB."));
    }
    Ok((ext, bytes))
}

/// The attachment at `path`, as a `data:` URL for the window. Only files inside `dir`.
pub fn read_data_url(dir: &Path, path: &str) -> Result<String, String> {
    let missing = || "That image is no longer there.".to_string();
    let dir = dir.canonicalize().map_err(|_| missing())?;
    let file = Path::new(path).canonicalize().map_err(|_| missing())?;
    if !file.starts_with(&dir) {
        return Err("Only Legate's own attachments can be shown.".to_string());
    }
    let ext = file
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mime = TYPES
        .iter()
        .find(|(_, known)| *known == ext)
        .map(|(mime, _)| *mime)
        .ok_or_else(missing)?;
    let bytes = std::fs::read(&file).map_err(|_| missing())?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::{ImageUpload, MAX_IMAGES, read_data_url, save};

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("legate-attach-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn png(name: &str) -> ImageUpload {
        // "\x89PNG" and a few bytes; the content is not inspected.
        ImageUpload {
            name: name.into(),
            data: "data:image/png;base64,iVBORw0KGgo=".into(),
        }
    }

    #[test]
    fn an_image_is_saved_and_read_back() {
        let dir = temp("roundtrip");
        let paths = save(&dir, &[png("shot.png")]).unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with(".png"));
        assert_eq!(
            read_data_url(&dir, &paths[0]).unwrap(),
            "data:image/png;base64,iVBORw0KGgo="
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_pictures_in_reason_are_kept() {
        let dir = temp("refuse");
        let text = ImageUpload {
            name: "notes.txt".into(),
            data: "data:text/plain;base64,aGk=".into(),
        };
        assert!(save(&dir, &[text]).unwrap_err().contains("notes.txt"));
        let broken = ImageUpload {
            name: String::new(),
            data: "data:image/png;base64,***".into(),
        };
        assert_eq!(
            save(&dir, &[broken]).unwrap_err(),
            "The image could not be read."
        );
        let many = vec![png("a.png"); MAX_IMAGES + 1];
        assert!(save(&dir, &many).is_err());
        assert!(
            !dir.exists(),
            "nothing is written when a message is refused"
        );
    }

    #[test]
    fn only_attachments_can_be_read_back() {
        let dir = temp("outside");
        std::fs::create_dir_all(&dir).unwrap();
        let outside =
            std::env::temp_dir().join(format!("legate-attach-out-{}.png", std::process::id()));
        std::fs::write(&outside, b"x").unwrap();
        assert!(read_data_url(&dir, &outside.to_string_lossy()).is_err());
        assert!(read_data_url(&dir, &dir.join("gone.png").to_string_lossy()).is_err());
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
