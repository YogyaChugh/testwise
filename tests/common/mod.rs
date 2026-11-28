//! Helpers for the tests that drive the fixture projects.

#![allow(dead_code)]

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
    if cfg!(windows) { folder } else { folder.canonicalize().unwrap() }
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
