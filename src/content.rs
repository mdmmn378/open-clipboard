//! Clipboard content model.
//!
//! A [`ClipItem`] is one unit stored on the clipboard. Today it can hold plain
//! text or a list of file paths; the [`ClipKind`] enum is the single place to
//! extend support to new content types (images, URLs, ...) in the future.

use std::time::{SystemTime, UNIX_EPOCH};

/// The kind of payload an entry carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    /// Raw UTF-8 (or arbitrary bytes) text.
    Text,
    /// A newline-separated list of absolute file paths.
    Files,
}

impl ClipKind {
    /// Stable string used in the on-disk header.
    pub fn as_str(self) -> &'static str {
        match self {
            ClipKind::Text => "text",
            ClipKind::Files => "files",
        }
    }

    /// Parse a user- or disk-provided kind string.
    pub fn parse(s: &str) -> Option<ClipKind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "text" | "txt" | "t" => Some(ClipKind::Text),
            "files" | "file" | "f" => Some(ClipKind::Files),
            _ => None,
        }
    }
}

/// A single clipboard entry: a typed payload plus the time it was created.
#[derive(Debug, Clone)]
pub struct ClipItem {
    pub kind: ClipKind,
    /// Creation time, unix seconds.
    pub created: u64,
    /// Raw bytes of the payload. Interpretation depends on `kind`.
    pub payload: Vec<u8>,
}

impl ClipItem {
    /// Build a text entry.
    pub fn text(data: impl Into<Vec<u8>>) -> ClipItem {
        ClipItem {
            kind: ClipKind::Text,
            created: now(),
            payload: data.into(),
        }
    }

    /// Build a "files" entry from a list of paths.
    pub fn files(paths: &[String]) -> ClipItem {
        ClipItem {
            kind: ClipKind::Files,
            created: now(),
            payload: paths.join("\n").into_bytes(),
        }
    }

    /// The file paths held by a `Files` entry (empty for other kinds).
    ///
    /// Extension point for upcoming file operations (open/move/copy entries).
    #[allow(dead_code)]
    pub fn paths(&self) -> Vec<String> {
        if self.kind != ClipKind::Files {
            return Vec::new();
        }
        String::from_utf8_lossy(&self.payload)
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .collect()
    }

    /// A one-line, control-character-free preview truncated to `width`.
    pub fn preview(&self, width: usize) -> String {
        let text = String::from_utf8_lossy(&self.payload);
        let flat: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let flat = flat.trim();
        let mut out: String = flat.chars().take(width).collect();
        if flat.chars().count() > width {
            out.push('…');
        }
        out
    }
}

/// Guess a file's MIME type from its extension.
///
/// Used to decide how to place a file on the system clipboard: images are
/// copied as raw bytes (so browsers paste them), everything else falls back to
/// a `text/uri-list` reference. Unknown extensions map to a generic binary type.
pub fn guess_mime(path: &str) -> &'static str {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "text" | "log" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "json" => "application/json",
        "xml" => "application/xml",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        _ => "application/octet-stream",
    }
}

/// Is this MIME type a raster image the system clipboard can serve to browsers?
pub fn is_image(mime: &str) -> bool {
    mime.starts_with("image/") && mime != "image/svg+xml"
}

/// Current time in unix seconds (saturating to 0 before the epoch).
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_guessing() {
        assert_eq!(guess_mime("/a/b/photo.PNG"), "image/png");
        assert_eq!(guess_mime("shot.jpeg"), "image/jpeg");
        assert_eq!(guess_mime("doc.pdf"), "application/pdf");
        assert_eq!(guess_mime("notes"), "application/octet-stream");
    }

    #[test]
    fn image_detection() {
        assert!(is_image("image/png"));
        assert!(is_image(guess_mime("a.gif")));
        assert!(!is_image("application/pdf"));
        assert!(!is_image("image/svg+xml")); // not a raster image
    }

    #[test]
    fn files_paths_roundtrip() {
        let item = ClipItem::files(&["/x/a".into(), "/x/b".into()]);
        assert_eq!(item.kind, ClipKind::Files);
        assert_eq!(item.paths(), vec!["/x/a".to_string(), "/x/b".to_string()]);
    }
}
