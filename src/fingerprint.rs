//! The fingerprint of a test class: a hash of everything the test touches, written so that it is the same in every
//! folder on the machine. No absolute path of the project goes into it.

use crate::config::ProjectConfig;
use crate::file_hashes::FileHashes;
use crate::index::{DependencyIndex, TestClass};
use crate::model::ProjectModel;
use crate::util::{relative_to, sha256_file, sha256_hex, walk_all};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub struct Fingerprinter<'a> {
    model: &'a ProjectModel,
    index: &'a DependencyIndex,
    config: &'a ProjectConfig,
    /// The Gradle properties of the request: `-Pheavy` can make a class run tests that it skips without it.
    properties: &'a [String],
    file_hashes: RefCell<BTreeMap<String, String>>,
    /// The hashes of the library files on the classpaths, remembered between runs.
    library_hashes: FileHashes,
}

impl<'a> Fingerprinter<'a> {
    pub fn new(model: &'a ProjectModel, index: &'a DependencyIndex, config: &'a ProjectConfig, properties: &'a [String]) -> Fingerprinter<'a> {
        Fingerprinter { model, index, config, properties, file_hashes: RefCell::new(BTreeMap::new()), library_hashes: FileHashes::in_memory() }
    }

    /// Remembers the hashes of library files in `file` between runs, so the jars on a classpath are read only when they change.
    pub fn with_hash_cache(mut self, file: std::path::PathBuf) -> Fingerprinter<'a> {
        self.library_hashes = FileHashes::load(file);
        self
    }

    /// Writes the library hashes learned by this run to the cache file, if there is one.
    pub fn save_hash_cache(&self) {
        self.library_hashes.save();
    }

    pub fn fingerprint(&self, test: &TestClass) -> String {
        let reached = self.index.reach(&test.name.replace('.', "/"));
        let mut reach: BTreeSet<String> = reached.keys().cloned().collect();
        // A test that uses reflection may use any class of its scope, so every one of them is part of what it touches.
        if let Some(scope) = self.index.dynamic_scope(self.model, test, &reached) {
            reach.extend(self.index.classes.iter().filter(|(_, class)| scope.covers(class)).map(|(name, _)| name.clone()));
        }
        let reach: Vec<String> = reach.into_iter().collect();
        let mut parts = vec!["testwise-fingerprint-2".to_string()];
        parts.extend(reach.iter().map(|name| format!("class {name} {}", self.index.classes[name].info.hash)));
        parts.extend(self.resource_parts(test, &reach));
        parts.extend(self.edge_parts(test));
        parts.extend(self.environment_parts(test));
        parts.extend(self.property_parts());
        sha256_hex(parts.join("\n").as_bytes())
    }

    /// The resource files of every module the test reaches, and the files its task declares as inputs.
    fn resource_parts(&self, test: &TestClass, reach: &[String]) -> Vec<String> {
        let mut modules: BTreeSet<&str> = reach.iter().map(|name| self.index.classes[name].module.as_str()).collect();
        modules.insert(&test.module);
        let mut entries: BTreeSet<String> = BTreeSet::new();
        for path in modules {
            let Some(module) = self.model.module(path) else { continue };
            for set in &module.source_sets {
                if !module.is_test_set(set) || path == test.module {
                    entries.extend(set.resource_dirs.iter().cloned());
                }
            }
        }
        if let Some(task) = self.task_of(test) {
            // The folders as declared, read now: a file added to one since the model was read is an input too.
            entries.extend(task.input_roots.iter().cloned());
            entries.extend(task.input_files.iter().cloned());
        }
        let mut parts = BTreeSet::new();
        for entry in entries {
            for file in files_of(&entry) {
                parts.insert(format!("file {} {}", relative_to(&self.model.root_dir, &file), self.hash(&file)));
            }
        }
        parts.into_iter().collect()
    }

    /// The files a project listed in `testwise.toml` as affecting this test. They are links bytecode cannot show, so they must be in the fingerprint.
    fn edge_parts(&self, test: &TestClass) -> Vec<String> {
        let listed = |names: &Vec<String>| names.iter().any(|n| test.name == *n || test.name.ends_with(&format!(".{n}")));
        self.config
            .edges
            .iter()
            .filter(|(_, names)| listed(names))
            .map(|(file, _)| {
                let path = format!("{}/{file}", self.model.root_dir.trim_end_matches('/'));
                let hash = if Path::new(&path).is_file() { self.hash(&path) } else { "missing".to_string() };
                format!("edge {file} {hash}")
            })
            .collect()
    }

    fn environment_parts(&self, test: &TestClass) -> Vec<String> {
        let Some(task) = self.task_of(test) else { return Vec::new() };
        let mut parts = vec![
            format!("jdk {}", task.jdk),
            format!("framework {}", task.framework),
            format!("classpath {}", task.classpath_jars.join(",")),
            format!("jvmArgs {}", task.jvm_args.iter().map(|a| self.normalize(a)).collect::<Vec<_>>().join(" ")),
        ];
        parts.extend(task.system_properties.iter().map(|(key, value)| format!("property {key}={}", self.normalize(value))));
        // The contents of each library, under its file name only: the path differs from one checkout or machine to another.
        let mut libraries: Vec<String> = task
            .classpath_files
            .iter()
            .map(|file| format!("library {} {}", file.rsplit('/').next().unwrap_or(file), self.library_hashes.hash(file)))
            .collect();
        libraries.sort();
        parts.extend(libraries);
        parts
    }

    fn property_parts(&self) -> Vec<String> {
        let mut properties: Vec<&String> = self.properties.iter().collect();
        properties.sort();
        properties.into_iter().map(|property| format!("gradle-property {}", self.normalize(property))).collect()
    }

    fn task_of(&self, test: &TestClass) -> Option<&crate::model::TestTask> {
        self.model.module(&test.module)?.test_tasks.iter().find(|task| task.path == test.task)
    }

    fn normalize(&self, text: &str) -> String {
        without_root(text, &self.model.root_dir)
    }

    fn hash(&self, file: &str) -> String {
        self.file_hashes.borrow_mut().entry(file.to_string()).or_insert_with(|| sha256_file(Path::new(file))).clone()
    }
}

/// The text with the project folder replaced by `<root>`, whether it is written with slashes or, as Gradle's `absolutePath` does on
/// Windows, with backslashes. A path left in would make the same code in two folders fingerprint differently.
fn without_root(text: &str, root_dir: &str) -> String {
    text.replace(root_dir, "<root>").replace(&root_dir.replace('/', "\\"), "<root>")
}

fn files_of(entry: &str) -> Vec<String> {
    let path = Path::new(entry);
    if path.is_dir() {
        walk_all(path)
    } else if path.is_file() {
        vec![entry.to_string()]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_project_folder_is_left_out_in_both_spellings_and_a_longer_name_is_not_cut() {
        let root = "C:/work/copy-a";
        assert_eq!(without_root("C:/work/copy-a/data", root), "<root>/data");
        assert_eq!(without_root(r"C:\work\copy-a\data", root), r"<root>\data");
        assert_eq!(without_root(r"-Dkey=C:\work\copy-a", root), "-Dkey=<root>");
        assert_eq!(without_root(r"C:\work\other\data", root), r"C:\work\other\data");
        assert_eq!(without_root("", root), "");
    }
}
