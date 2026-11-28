//! Helpers for the tests that drive the fixture projects.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use testwise::home::Home;
use testwise::index::DependencyIndex;
use testwise::model::ProjectModel;
use testwise::util::slashed;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A copy of the sample project in a temporary folder, with a testwise home of its own, so tests never touch
/// each other or the real `~/.testwise`.
pub struct Fixture {
    pub root: PathBuf,
    pub home: Home,
    base: PathBuf,
}

impl Fixture {
    pub fn new() -> Fixture {
        Fixture::of("sample")
    }

    /// A copy of the named project under tests/fixtures.
    pub fn of(name: &str) -> Fixture {
        let base = fresh_folder("testwise-fixture");
        let root = base.join(name);
        copy_tree(&fixture_source(name), &root);
        let home = Home { dir: base.join("home") };
        Fixture { root, home, base }
    }

    /// Another checkout of the same project in another folder, sharing this one's home (as two checkouts on one machine do).
    pub fn second_copy(&self) -> Fixture {
        let base = fresh_folder("testwise-fixture");
        let root = base.join("sample");
        copy_tree(&fixture_source("sample"), &root);
        Fixture { root, home: self.home.clone(), base }
    }

    pub fn path(&self, relative: &str) -> String {
        slashed(&self.root.join(relative))
    }

    pub fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.root.join(relative)).unwrap()
    }

    pub fn write(&self, relative: &str, content: &str) {
        fs::write(self.root.join(relative), content).unwrap();
    }

    /// Reads the model, compiles, and indexes the classes.
    pub fn build(&self) -> (ProjectModel, DependencyIndex) {
        let gradle = testwise::gradle::Gradle::new(&self.root, &self.home, &[]);
        let model = gradle.read_model().expect("the model");
        let outcome = gradle.compile().expect("gradle starts");
        assert!(outcome.succeeded, "the fixture did not compile:\n{}", outcome.output);
        let index = DependencyIndex::build(&model, None);
        (model, index)
    }

    /// Runs the real `testwise` program in this fixture's folder, with this fixture's home. Returns its text output and exit code.
    pub fn testwise(&self, args: &[&str]) -> (String, i32) {
        let output = Command::new(env!("CARGO_BIN_EXE_testwise"))
            .args(args)
            .current_dir(&self.root)
            .env("TESTWISE_HOME", &self.home.dir)
            .output()
            .expect("run testwise");
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        (text, output.status.code().unwrap_or(-1))
    }

    /// Writes a small config file so the daemon in a test stops quickly and does not wait for memory this machine may not have.
    pub fn write_home_config(&self, text: &str) {
        fs::create_dir_all(&self.home.dir).unwrap();
        fs::write(self.home.config_file(), text).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // A daemon that a test started would otherwise keep running for its idle time.
        let _ = Command::new(env!("CARGO_BIN_EXE_testwise")).arg("stop").env("TESTWISE_HOME", &self.home.dir).output();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn fixture_source(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn fresh_folder(prefix: &str) -> PathBuf {
    let number = COUNTER.fetch_add(1, Ordering::SeqCst);
    let folder = std::env::temp_dir().join(format!("{prefix}-{}-{number}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    // On macOS the temporary folder is a link; Gradle reports the real path, so use the real path here too.
    // On Windows the folder is handed over by its short 8.3 name, as the temporary folder of a GitHub runner is
    // (`C:/Users/RUNNER~1/...`), which Gradle spells in full.
    if cfg!(windows) { short_form(&folder) } else { folder.canonicalize().unwrap() }
}

/// The short 8.3 form of an existing path, or the path itself where the disk keeps no short names (and on other systems).
#[cfg(windows)]
pub fn short_form(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, length: u32) -> u32;
    }
    let long: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut short = vec![0u16; 4096];
    // SAFETY: `long` is NUL-terminated and `short` holds the 4096 units that are announced.
    let written = unsafe { GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), short.len() as u32) } as usize;
    if written == 0 || written > short.len() {
        return path.to_path_buf();
    }
    PathBuf::from(std::ffi::OsString::from_wide(&short[..written]))
}

#[cfg(not(windows))]
pub fn short_form(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// The tests that failed in the last Gradle run, from the result files of every test task, and how many result files there were.
pub fn failing(model: &ProjectModel) -> (BTreeSet<String>, usize) {
    let mut failed = BTreeSet::new();
    let mut seen = 0;
    for task in model.modules.iter().flat_map(|m| &m.test_tasks) {
        for (class, result) in testwise::junit::read_directory(Path::new(&task.results_dir), None) {
            seen += 1;
            if result.failed() {
                failed.insert(class);
            }
        }
    }
    (failed, seen)
}

/// Copies a folder, leaving out build output, so a copy starts clean.
pub fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let target = to.join(&name);
        if entry.path().is_dir() {
            if !matches!(name.as_str(), "build" | ".gradle" | ".kotlin") {
                copy_tree(&entry.path(), &target);
            }
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}
