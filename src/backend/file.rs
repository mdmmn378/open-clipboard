//! A file-backed clipboard store.
//!
//! This backend never touches a display server, so it works identically on a
//! desktop, over SSH, in a container, or in a headless CI runner — it can never
//! produce `Error: Can't open display: (null)`.
//!
//! Layout (under the base directory):
//! ```text
//! <base>/history/00000000000000000001.clip
//! <base>/history/00000000000000000002.clip
//! ```
//! Each `.clip` file is a small header followed by the raw payload:
//! ```text
//! kind: text
//! created: 1718000000
//! bytes: 5
//! ---
//! hello
//! ```
//! The zero-padded, monotonically increasing sequence number in the filename
//! gives a total order, so the highest number is always the current entry.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::backend::ClipboardBackend;
use crate::content::{ClipItem, ClipKind};
use crate::error::{Error, Result};

/// Keep at most this many entries; older ones are pruned on each store.
const MAX_HISTORY: usize = 100;

/// Separator between the header and the payload.
const SEP: &[u8] = b"\n---\n";

pub struct FileBackend {
    history_dir: PathBuf,
}

impl FileBackend {
    /// Create a backend rooted at an explicit base directory.
    pub fn new(base: impl Into<PathBuf>) -> FileBackend {
        FileBackend {
            history_dir: base.into().join("history"),
        }
    }

    /// Create a backend at the default location, honouring:
    /// 1. `$OPEN_CLIPBOARD_DIR`
    /// 2. `$XDG_DATA_HOME/open-clipboard`
    /// 3. `$HOME/.local/share/open-clipboard`
    pub fn at_default_location() -> Result<FileBackend> {
        Ok(FileBackend::new(default_base_dir()?))
    }

    fn ensure_dir(&self) -> Result<()> {
        fs::create_dir_all(&self.history_dir)?;
        Ok(())
    }

    /// Sorted (ascending sequence) list of `(seq, path)` for stored entries.
    fn entries(&self) -> Result<Vec<(u64, PathBuf)>> {
        let mut out = Vec::new();
        let dir = match fs::read_dir(&self.history_dir) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in dir {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("clip") {
                continue;
            }
            if let Some(seq) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u64>().ok())
            {
                out.push((seq, path));
            }
        }
        out.sort_by_key(|(seq, _)| *seq);
        Ok(out)
    }

    /// Resolve a history index (0 = newest) to a stored file path.
    fn path_for_index(&self, index: usize) -> Result<Option<PathBuf>> {
        let mut entries = self.entries()?;
        entries.reverse(); // newest first
        Ok(entries.into_iter().nth(index).map(|(_, p)| p))
    }
}

impl ClipboardBackend for FileBackend {
    fn store(&self, item: ClipItem) -> Result<()> {
        self.ensure_dir()?;
        let next_seq = self
            .entries()?
            .last()
            .map(|(seq, _)| seq + 1)
            .unwrap_or(1);

        let final_path = self.history_dir.join(format!("{next_seq:020}.clip"));
        // Write to a temp file then rename for an atomic publish.
        let tmp_path = self.history_dir.join(format!(".{next_seq:020}.tmp"));
        {
            let mut f = fs::File::create(&tmp_path)?;
            f.write_all(&encode(&item))?;
            f.sync_all()?;
        }
        fs::rename(&tmp_path, &final_path)?;

        prune(&self.entries()?, MAX_HISTORY)?;
        Ok(())
    }

    fn get(&self, index: usize) -> Result<Option<ClipItem>> {
        match self.path_for_index(index)? {
            Some(path) => Ok(Some(read_entry(&path)?)),
            None => Ok(None),
        }
    }

    fn history(&self) -> Result<Vec<ClipItem>> {
        let mut entries = self.entries()?;
        entries.reverse(); // newest first
        let mut items = Vec::with_capacity(entries.len());
        for (_, path) in entries {
            items.push(read_entry(&path)?);
        }
        Ok(items)
    }

    fn remove(&self, index: usize) -> Result<bool> {
        match self.path_for_index(index)? {
            Some(path) => {
                fs::remove_file(path)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn clear(&self) -> Result<()> {
        for (_, path) in self.entries()? {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

/// Delete the oldest entries until at most `keep` remain.
fn prune(entries: &[(u64, PathBuf)], keep: usize) -> Result<()> {
    if entries.len() <= keep {
        return Ok(());
    }
    for (_, path) in &entries[..entries.len() - keep] {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Serialize an item to its on-disk byte representation.
fn encode(item: &ClipItem) -> Vec<u8> {
    let header = format!(
        "kind: {}\ncreated: {}\nbytes: {}",
        item.kind.as_str(),
        item.created,
        item.payload.len()
    );
    let mut bytes = header.into_bytes();
    bytes.extend_from_slice(SEP);
    bytes.extend_from_slice(&item.payload);
    bytes
}

/// Read and decode a single entry file.
fn read_entry(path: &Path) -> Result<ClipItem> {
    let raw = fs::read(path)?;
    decode(&raw).map_err(|m| Error::Corrupt(format!("{}: {m}", path.display())))
}

/// Parse an item from its on-disk byte representation.
fn decode(raw: &[u8]) -> std::result::Result<ClipItem, String> {
    let sep = raw
        .windows(SEP.len())
        .position(|w| w == SEP)
        .ok_or("missing header separator")?;
    let header = std::str::from_utf8(&raw[..sep]).map_err(|_| "non-utf8 header")?;
    let payload = raw[sep + SEP.len()..].to_vec();

    let mut kind = None;
    let mut created = 0u64;
    for line in header.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "kind" => kind = ClipKind::parse(value),
            "created" => created = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    let kind = kind.ok_or("missing or unknown kind")?;
    Ok(ClipItem {
        kind,
        created,
        payload,
    })
}

/// Resolve the default base directory (public wrapper for the `path` command).
pub fn default_base_dir_public() -> Result<PathBuf> {
    default_base_dir()
}

/// Resolve the default base directory.
fn default_base_dir() -> Result<PathBuf> {
    if let Some(dir) = env_nonempty("OPEN_CLIPBOARD_DIR") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(xdg) = env_nonempty("XDG_DATA_HOME") {
        return Ok(PathBuf::from(xdg).join("open-clipboard"));
    }
    if let Some(home) = env_nonempty("HOME") {
        return Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("open-clipboard"));
    }
    Err(Error::Usage(
        "cannot determine a storage directory: set HOME or OPEN_CLIPBOARD_DIR".into(),
    ))
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// A unique temp directory for an isolated backend (cleaned up on drop).
    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> TempDir {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("open-clipboard-test-{}-{n}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn backend() -> (TempDir, FileBackend) {
        let dir = TempDir::new();
        let be = FileBackend::new(dir.0.clone());
        (dir, be)
    }

    #[test]
    fn encode_decode_roundtrip() {
        let item = ClipItem {
            kind: ClipKind::Text,
            created: 42,
            payload: b"hello\n---\nworld".to_vec(), // payload contains the separator
        };
        let decoded = decode(&encode(&item)).unwrap();
        assert_eq!(decoded.kind, ClipKind::Text);
        assert_eq!(decoded.created, 42);
        assert_eq!(decoded.payload, item.payload);
    }

    #[test]
    fn empty_clipboard_has_no_current() {
        let (_d, be) = backend();
        assert!(be.current().unwrap().is_none());
        assert!(be.history().unwrap().is_empty());
    }

    #[test]
    fn store_and_paste_newest_first() {
        let (_d, be) = backend();
        be.store(ClipItem::text("first")).unwrap();
        be.store(ClipItem::text("second")).unwrap();

        assert_eq!(be.current().unwrap().unwrap().payload, b"second");
        assert_eq!(be.get(1).unwrap().unwrap().payload, b"first");

        let hist = be.history().unwrap();
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].payload, b"second");
        assert_eq!(hist[1].payload, b"first");
    }

    #[test]
    fn remove_and_clear() {
        let (_d, be) = backend();
        be.store(ClipItem::text("a")).unwrap();
        be.store(ClipItem::text("b")).unwrap();

        assert!(be.remove(0).unwrap()); // remove "b"
        assert_eq!(be.current().unwrap().unwrap().payload, b"a");

        be.clear().unwrap();
        assert!(be.current().unwrap().is_none());
        assert!(!be.remove(0).unwrap());
    }

    #[test]
    fn files_kind_roundtrip() {
        let (_d, be) = backend();
        let paths = vec!["/tmp/a.txt".to_string(), "/tmp/b.txt".to_string()];
        be.store(ClipItem::files(&paths)).unwrap();
        let cur = be.current().unwrap().unwrap();
        assert_eq!(cur.kind, ClipKind::Files);
        assert_eq!(cur.paths(), paths);
    }

    #[test]
    fn history_is_pruned() {
        let (_d, be) = backend();
        for i in 0..(MAX_HISTORY + 10) {
            be.store(ClipItem::text(format!("entry-{i}"))).unwrap();
        }
        assert_eq!(be.history().unwrap().len(), MAX_HISTORY);
        // Newest survives, oldest pruned.
        assert_eq!(
            be.current().unwrap().unwrap().payload,
            format!("entry-{}", MAX_HISTORY + 9).into_bytes()
        );
    }
}
