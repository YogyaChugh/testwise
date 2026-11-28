//! Where testwise keeps its files: the result store, the per-folder state and the daemon's address.

use crate::util::{sha256_hex, slashed};
use std::path::{Path, PathBuf};

/// `~/.testwise`, or the folder named by the `TESTWISE_HOME` environment variable (the tests use that).
#[derive(Clone, Debug)]
pub struct Home {
    pub dir: PathBuf,
}

impl Home {
    pub fn from_environment() -> Home {
        if let Some(path) = std::env::var_os("TESTWISE_HOME").filter(|value| !value.is_empty()) {
            return Home { dir: PathBuf::from(path) };
        }
        let user = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default();
        Home { dir: PathBuf::from(user).join(".testwise") }
    }

    pub fn store(&self) -> PathBuf {
        self.dir.join("store")
    }

    pub fn daemon_file(&self) -> PathBuf {
        self.dir.join("daemon.json")
    }

    pub fn daemon_log(&self) -> PathBuf {
        self.dir.join("daemon.log")
    }

    pub fn init_script(&self) -> PathBuf {
        self.dir.join("init").join("model.init.gradle")
    }

    /// The contents hashes of library files, by path, size and time, shared by every project folder.
    pub fn file_hashes(&self) -> PathBuf {
        self.dir.join("file-hashes.json")
    }

    pub fn config_file(&self) -> PathBuf {
        self.dir.join("config.toml")
    }

    /// The folder that holds what testwise remembers about one project folder.
    pub fn project_dir(&self, root: &Path) -> PathBuf {
        let id = sha256_hex(slashed(root).as_bytes());
        self.dir.join("projects").join(&id[..16])
    }
}
