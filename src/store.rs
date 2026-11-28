//! Test results by fingerprint, shared by every checkout on the machine. One small JSON file per result,
//! written to a temporary name first and moved into place, so a reader never sees half a file.

use crate::results::ClassResult;
use crate::util::{walk_all, write_atomic};
use std::fs;
use std::path::PathBuf;

pub struct ResultStore {
    dir: PathBuf,
}

impl ResultStore {
    pub fn new(dir: PathBuf) -> ResultStore {
        ResultStore { dir }
    }

    pub fn get(&self, fingerprint: &str) -> Option<ClassResult> {
        serde_json::from_str(&fs::read_to_string(self.file_for(fingerprint)).ok()?).ok()
    }

    pub fn put(&self, fingerprint: &str, result: &ClassResult) {
        let text = serde_json::to_string(result).unwrap_or_default();
        let _ = write_atomic(&self.file_for(fingerprint), text.as_bytes());
    }

    /// `put` for many results, on several threads: on Windows each new file waits for the virus scanner, and one after
    /// another a few hundred results took more than a second.
    pub fn put_all(&self, results: &[(&str, &ClassResult)]) {
        if results.is_empty() {
            return;
        }
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8).min(results.len());
        std::thread::scope(|scope| {
            for part in results.chunks(results.len().div_ceil(threads)) {
                scope.spawn(move || part.iter().for_each(|(fingerprint, result)| self.put(fingerprint, result)));
            }
        });
    }

    pub fn count(&self) -> usize {
        self.stored().len()
    }

    pub fn size_bytes(&self) -> u64 {
        self.stored().iter().filter_map(|file| fs::metadata(file).ok()).map(|meta| meta.len()).sum()
    }

    fn stored(&self) -> Vec<String> {
        walk_all(&self.dir).into_iter().filter(|file| file.ends_with(".json")).collect()
    }

    fn file_for(&self, fingerprint: &str) -> PathBuf {
        self.dir.join(&fingerprint[..2.min(fingerprint.len())]).join(format!("{fingerprint}.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::results::{CaseResult, CaseStatus};

    #[test]
    fn what_is_put_comes_back_and_a_missing_key_is_none() {
        let dir = std::env::temp_dir().join(format!("testwise-store-test-{}", std::process::id()));
        let store = ResultStore::new(dir.clone());
        let result = ClassResult {
            test_class: "a.B".into(),
            cases: vec![CaseResult { name: "c".into(), status: CaseStatus::Passed, time_ms: 1, message: None, stack: None, output: String::new() }],
            flaky_cases: vec![],
        };
        assert!(store.get("abcdef").is_none());
        store.put("abcdef", &result);
        assert_eq!(store.get("abcdef").unwrap().test_class, "a.B");
        assert_eq!(store.count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn many_results_put_at_once_all_come_back() {
        let dir = std::env::temp_dir().join(format!("testwise-store-many-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = ResultStore::new(dir.clone());
        let results: Vec<(String, ClassResult)> = (0..37)
            .map(|i| {
                let case = CaseResult { name: "c".into(), status: CaseStatus::Passed, time_ms: 1, message: None, stack: None, output: String::new() };
                (format!("{i:02}fingerprint"), ClassResult { test_class: format!("a.T{i}"), cases: vec![case], flaky_cases: vec![] })
            })
            .collect();
        store.put_all(&results.iter().map(|(f, r)| (f.as_str(), r)).collect::<Vec<_>>());
        assert_eq!(store.count(), 37);
        for (fingerprint, result) in &results {
            assert_eq!(store.get(fingerprint).unwrap().test_class, result.test_class);
        }
        store.put_all(&[]);
        let _ = fs::remove_dir_all(dir);
    }
}
