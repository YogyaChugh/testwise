//! The contents hash of large files that are read again and again, such as the library jars on a test classpath. A hash is
//! kept with the file's size and modification time and reused only while both are unchanged, so a run does not read
//! hundreds of megabytes of libraries each time. The cache is shared by every project folder on the machine, as the Gradle
//! cache that holds most of those jars is.

use crate::util::write_atomic;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A file changed this recently may change again within the same tick of the file system's clock, keeping its size and its
/// time. Its hash is used, but not remembered, so the next run reads it again.
const SETTLED_AFTER: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    size: u64,
    modified: (u64, u32),
    hash: String,
}

/// Hashes files by their contents, remembering each hash by path, size and modification time.
pub struct FileHashes {
    file: Option<PathBuf>,
    entries: RefCell<BTreeMap<String, Entry>>,
    /// The entries worked out by this instance, which `save` adds to whatever the file holds by then.
    fresh: RefCell<BTreeMap<String, Entry>>,
    /// The answer for each path asked about by this instance. One run looks at a file once, however many tests have it.
    answered: RefCell<BTreeMap<String, String>>,
}

impl FileHashes {
    /// A cache that lives only as long as this value.
    pub fn in_memory() -> FileHashes {
        FileHashes { file: None, entries: RefCell::default(), fresh: RefCell::default(), answered: RefCell::default() }
    }

    /// A cache kept in `file`. A missing or unreadable file is an empty cache.
    pub fn load(file: PathBuf) -> FileHashes {
        let entries = read_entries(&file);
        FileHashes { file: Some(file), entries: RefCell::new(entries), fresh: RefCell::default(), answered: RefCell::default() }
    }

    /// The sha256 of the file's contents, or `missing` when there is no such file.
    pub fn hash(&self, path: &str) -> String {
        if let Some(known) = self.answered.borrow().get(path) {
            return known.clone();
        }
        let hash = self.look_up(path);
        self.answered.borrow_mut().insert(path.to_string(), hash.clone());
        hash
    }

    fn look_up(&self, path: &str) -> String {
        let Ok(metadata) = fs::metadata(path) else { return "missing".to_string() };
        if !metadata.is_file() {
            return "missing".to_string();
        }
        let modified_at = metadata.modified().ok();
        let modified = modified_at.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| (d.as_secs(), d.subsec_nanos())).unwrap_or((0, 0));
        if let Some(entry) = self.entries.borrow().get(path).filter(|e| e.size == metadata.len() && e.modified == modified) {
            return entry.hash.clone();
        }
        let Some(hash) = hash_contents(Path::new(path)) else { return "unreadable".to_string() };
        let settled = modified_at.is_some_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age >= SETTLED_AFTER));
        if settled {
            let entry = Entry { size: metadata.len(), modified, hash: hash.clone() };
            self.entries.borrow_mut().insert(path.to_string(), entry.clone());
            self.fresh.borrow_mut().insert(path.to_string(), entry);
        }
        hash
    }

    /// Writes what this instance learned to the cache file, merged with what another run may have written meanwhile.
    /// Entries for files that no longer exist are dropped, so the file does not grow with every library ever used.
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        if self.fresh.borrow().is_empty() {
            return;
        }
        let mut all = read_entries(file);
        all.extend(self.fresh.borrow().iter().map(|(path, entry)| (path.clone(), entry.clone())));
        all.retain(|path, _| Path::new(path).is_file());
        let _ = write_atomic(file, serde_json::to_string(&all).unwrap_or_default().as_bytes());
        self.fresh.borrow_mut().clear();
    }
}

fn read_entries(file: &Path) -> BTreeMap<String, Entry> {
    fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// The sha256 of a file, read in pieces so a large jar is not held in memory whole.
fn hash_contents(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).ok()?;
    let digest = hasher.finalize();
    Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::sha256_hex;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("testwise-file-hashes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_time(path: &Path, seconds: u64) {
        fs::File::options().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)).unwrap();
    }

    #[test]
    fn the_hash_is_of_the_contents_and_a_change_of_contents_changes_it() {
        let dir = scratch("contents");
        let jar = dir.join("lib.jar");
        let path = jar.to_string_lossy().to_string();
        fs::write(&jar, b"first contents").unwrap();
        let hashes = FileHashes::in_memory();
        let first = hashes.hash(&path);
        assert_eq!(first, sha256_hex(b"first contents"));
        fs::write(&jar, b"other contents, same name").unwrap();
        assert_eq!(hashes.hash(&path), first, "one run looks at a file once");
        assert_ne!(FileHashes::in_memory().hash(&path), first, "new contents under the same name give a new hash in the next run");
        assert_eq!(hashes.hash(&dir.join("absent.jar").to_string_lossy()), "missing");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_settled_file_is_read_once_and_remembered_by_path_size_and_time() {
        let dir = scratch("remembered");
        let cache = dir.join("file-hashes.json");
        let jar = dir.join("lib.jar");
        let path = jar.to_string_lossy().to_string();
        fs::write(&jar, b"aaaa").unwrap();
        set_time(&jar, 1_600_000_000);
        let hashes = FileHashes::load(cache.clone());
        let first = hashes.hash(&path);
        hashes.save();

        // Same size and same time: the remembered hash is used, so the file is not read. (This is the bargain the cache makes.)
        fs::write(&jar, b"bbbb").unwrap();
        set_time(&jar, 1_600_000_000);
        assert_eq!(FileHashes::load(cache.clone()).hash(&path), first, "the saved cache is used by the next run");

        // Another time: read again.
        set_time(&jar, 1_600_000_100);
        assert_eq!(FileHashes::load(cache.clone()).hash(&path), sha256_hex(b"bbbb"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_changed_just_now_is_not_remembered() {
        let dir = scratch("recent");
        let cache = dir.join("file-hashes.json");
        let jar = dir.join("lib.jar");
        let path = jar.to_string_lossy().to_string();
        fs::write(&jar, b"aaaa").unwrap();
        let hashes = FileHashes::load(cache.clone());
        hashes.hash(&path);
        hashes.save();
        assert!(!cache.exists(), "a file this fresh could change again without its time moving");
        let _ = fs::remove_dir_all(dir);
    }
}
