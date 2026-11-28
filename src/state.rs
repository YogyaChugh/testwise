//! What testwise remembers about one project folder: its model, the files as of the last run, the run history.

use crate::model::ProjectModel;
use crate::results::RunRecord;
use crate::select::Reason;
use crate::util::{is_build_file, relative_to, sha256_file, sha256_hex, write_atomic};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub modified: (u64, u32),
    pub hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlakyEntry {
    pub count: u32,
    pub last_run: String,
}

#[derive(Serialize, Deserialize)]
struct CachedModel {
    build_files_hash: String,
    model: ProjectModel,
}

#[derive(Default, Serialize, Deserialize)]
struct Counters {
    runs: u32,
    runs_since_full_run: u32,
}

pub struct ProjectState {
    dir: PathBuf,
    root: String,
    counters_lock: Mutex<()>,
}

impl ProjectState {
    pub fn new(dir: PathBuf, root: String) -> ProjectState {
        ProjectState { dir, root, counters_lock: Mutex::new(()) }
    }

    pub fn class_cache(&self) -> PathBuf {
        self.dir.join("classes.json")
    }

    // The model.

    /// The hash of every file that shapes the build, and of `extra`: whatever else the model depends on (the properties given to
    /// Gradle, since a property can change which tests a task has, and the script that reads the model). When it changes, the
    /// model is read again.
    pub fn build_files_hash(&self, files: &[String], extra: &[String]) -> String {
        let mut parts: Vec<String> = files
            .iter()
            .filter(|file| is_build_file(&relative_to(&self.root, file)))
            .map(|file| format!("{file} {}", sha256_file(Path::new(file))))
            .collect();
        parts.extend(extra.iter().cloned());
        sha256_hex(parts.join("\n").as_bytes())
    }

    pub fn cached_model(&self, build_files_hash: &str) -> Option<ProjectModel> {
        let cached: CachedModel = self.read("model.json")?;
        (cached.build_files_hash == build_files_hash).then_some(cached.model)
    }

    pub fn save_model(&self, build_files_hash: &str, model: &ProjectModel) {
        self.write("model.json", &CachedModel { build_files_hash: build_files_hash.to_string(), model: model.clone() });
    }

    // The files as of the last finished run.

    /// The state of every file now, reusing a stored hash where size and time are unchanged.
    pub fn current_files(&self, files: &[String]) -> BTreeMap<String, FileState> {
        let before = self.snapshot().unwrap_or_default();
        files
            .iter()
            .map(|path| {
                let metadata = fs::metadata(path).ok();
                let size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
                let modified = metadata.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| (d.as_secs(), d.subsec_nanos())).unwrap_or((0, 0));
                let state = match before.get(path) {
                    Some(old) if old.size == size && old.modified == modified => old.clone(),
                    _ => FileState { size, modified, hash: sha256_file(Path::new(path)) },
                };
                (path.clone(), state)
            })
            .collect()
    }

    pub fn snapshot(&self) -> Option<BTreeMap<String, FileState>> {
        self.read("snapshot.json")
    }

    pub fn save_snapshot(&self, files: &BTreeMap<String, FileState>) {
        self.write("snapshot.json", files);
    }

    /// The files as of the last full run (every test ran), which `verify` compares with.
    pub fn save_full_snapshot(&self, files: &BTreeMap<String, FileState>) {
        self.write("full-snapshot.json", files);
    }

    /// The files that are new, gone or different compared with the last full run, or none if there was no such run.
    pub fn changed_since_full_run(&self, current: &BTreeMap<String, FileState>) -> Option<Vec<String>> {
        let before: BTreeMap<String, FileState> = self.read("full-snapshot.json")?;
        Some(differences(&before, current))
    }

    /// The files that are new, gone or different compared with the last finished run, or none if there was no such run.
    pub fn changed_since(&self, current: &BTreeMap<String, FileState>) -> Option<Vec<String>> {
        let before = self.snapshot()?;
        Some(differences(&before, current))
    }

    // The source files that declared an inline function at the last run.

    pub fn inline_files(&self) -> BTreeSet<String> {
        self.read("inline-files.json").unwrap_or_default()
    }

    pub fn save_inline_files(&self, files: &BTreeSet<String>) {
        self.write("inline-files.json", files);
    }

    // The runs.

    /// Takes the next run number, so two requests never share one.
    pub fn next_run_id(&self) -> String {
        let _guard = self.counters_lock.lock().unwrap();
        let mut counters: Counters = self.read("counters.json").unwrap_or_default();
        counters.runs += 1;
        self.write("counters.json", &counters);
        format!("r{}", counters.runs)
    }

    /// Counts a run and says whether it is time for a full one, every `every` runs.
    pub fn count_run(&self, full: bool, every: Option<u32>) -> bool {
        let _guard = self.counters_lock.lock().unwrap();
        let mut counters: Counters = self.read("counters.json").unwrap_or_default();
        counters.runs_since_full_run = if full { 0 } else { counters.runs_since_full_run + 1 };
        self.write("counters.json", &counters);
        every.is_some_and(|every| counters.runs_since_full_run >= every)
    }

    pub fn save_run(&self, record: &RunRecord) {
        self.write(&format!("runs/{}.json", record.id), record);
    }

    pub fn run(&self, id: &str) -> Option<RunRecord> {
        if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        self.read(&format!("runs/{id}.json"))
    }

    pub fn latest_run(&self) -> Option<RunRecord> {
        let newest = *self.run_numbers().last()?;
        self.run(&format!("r{newest}"))
    }

    /// The newest run in which every test ran, and nothing stopped it.
    pub fn latest_full_run(&self) -> Option<RunRecord> {
        self.run_numbers().into_iter().rev().filter_map(|number| self.run(&format!("r{number}"))).find(|run| run.full && run.problem.is_none())
    }

    fn run_numbers(&self) -> Vec<u32> {
        let mut numbers: Vec<u32> = fs::read_dir(self.dir.join("runs"))
            .map(|entries| entries.flatten().filter_map(|entry| entry.path().file_stem()?.to_str()?.strip_prefix('r')?.parse::<u32>().ok()).collect())
            .unwrap_or_default();
        numbers.sort();
        numbers
    }

    // The reasons behind the last answer, for `why`.

    pub fn save_selection(&self, reasons: &BTreeMap<String, Vec<Reason>>) {
        self.write("selection.json", reasons);
    }

    pub fn selection(&self) -> BTreeMap<String, Vec<Reason>> {
        self.read("selection.json").unwrap_or_default()
    }

    // Flaky tests.

    pub fn flaky(&self) -> BTreeMap<String, FlakyEntry> {
        self.read("flaky.json").unwrap_or_default()
    }

    pub fn note_flaky(&self, names: &[String], run_id: &str) {
        if names.is_empty() {
            return;
        }
        let _guard = self.counters_lock.lock().unwrap();
        let mut all = self.flaky();
        for name in names {
            let entry = all.entry(name.clone()).or_insert(FlakyEntry { count: 0, last_run: String::new() });
            entry.count += 1;
            entry.last_run = run_id.to_string();
        }
        self.write("flaky.json", &all);
    }

    fn read<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Option<T> {
        serde_json::from_str(&fs::read_to_string(self.dir.join(name)).ok()?).ok()
    }

    fn write<T: Serialize>(&self, name: &str, value: &T) {
        let _ = write_atomic(&self.dir.join(name), serde_json::to_string(value).unwrap_or_default().as_bytes());
    }
}

/// The files that are new, gone or different in `current` compared with `before`.
fn differences(before: &BTreeMap<String, FileState>, current: &BTreeMap<String, FileState>) -> Vec<String> {
    let mut changed: BTreeSet<String> = current.iter().filter(|(path, state)| before.get(*path).map(|b| &b.hash) != Some(&state.hash)).map(|(path, _)| path.clone()).collect();
    changed.extend(before.keys().filter(|path| !current.contains_key(*path)).cloned());
    changed.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_read_with_other_inputs_is_not_reused() {
        let dir = std::env::temp_dir().join(format!("testwise-state-model-{}", std::process::id()));
        let state = ProjectState::new(dir.clone(), "/p".to_string());
        let old_script = state.build_files_hash(&[], &["init-script one".to_string()]);
        let new_script = state.build_files_hash(&[], &["init-script two".to_string()]);
        let with_property = state.build_files_hash(&[], &["init-script one".to_string(), "property heavy".to_string()]);
        assert_ne!(old_script, new_script);
        assert_ne!(old_script, with_property);
        state.save_model(&old_script, &ProjectModel::default());
        assert!(state.cached_model(&old_script).is_some());
        assert!(state.cached_model(&new_script).is_none(), "a model written by another script may lack what this one needs");
        let _ = fs::remove_dir_all(dir);
    }
}
