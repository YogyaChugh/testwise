//! The fingerprint of a test class: a hash of everything the test touches, written so that it is the same in every
//! folder on the machine. No absolute path of the project goes into it.
//!
//! A Gradle property given to a run (`-Pheavy`) is not part of it as such. A property reaches a test only through what Gradle
//! gives the test JVM: its classes and processed resources, its classpath, its arguments and system properties, its
//! environment, its folder, and the filters that choose what runs. All of those are in the model, which is read again for
//! each set of properties, and so in the fingerprint. A filter on JUnit tags counts by what it does to the class: a property
//! that only lets `@Tag("heavy")` tests run changes the fingerprints of the classes with that tag, not of the others.

use crate::config::ProjectConfig;
use crate::file_hashes::FileHashes;
use crate::index::{DependencyIndex, TestClass};
use crate::model::ProjectModel;
use crate::util::{is_inside, relative_to, walk_all};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub struct Fingerprinter<'a> {
    model: &'a ProjectModel,
    index: &'a DependencyIndex,
    config: &'a ProjectConfig,
    /// The `class <name> <hash>` line of every class, by class number, written once for all tests.
    class_lines: Vec<String>,
    /// The module of every class, by class number.
    class_modules: Vec<&'a str>,
    /// The digest of each resource folder or declared input, worked out once per run however many tests have it.
    entry_digests: RefCell<BTreeMap<String, String>>,
    /// The contents hash of every file read: resources, declared inputs, listed edges and libraries. Remembered between runs
    /// by size and time, so a file is read again only when it changed.
    file_hashes: FileHashes,
}

impl<'a> Fingerprinter<'a> {
    pub fn new(model: &'a ProjectModel, index: &'a DependencyIndex, config: &'a ProjectConfig) -> Fingerprinter<'a> {
        let class_lines = index.classes.iter().map(|(name, class)| format!("class {name} {}\n", class.info.hash)).collect();
        let class_modules = index.classes.values().map(|class| class.module.as_str()).collect();
        Fingerprinter { model, index, config, class_lines, class_modules, entry_digests: RefCell::default(), file_hashes: FileHashes::in_memory() }
    }

    /// Remembers file hashes in `file` between runs, so the jars on a classpath and the resources of a module are read only when they change.
    pub fn with_hash_cache(mut self, file: std::path::PathBuf) -> Fingerprinter<'a> {
        self.file_hashes = FileHashes::load(file);
        self
    }

    /// Writes the file hashes learned by this run to the cache file, if there is one.
    pub fn save_hash_cache(&self) {
        self.file_hashes.save();
    }

    pub fn fingerprint(&self, test: &TestClass) -> String {
        let mut reach = self.index.reach_ids(&test.name.replace('.', "/"));
        // A test that uses reflection may use any class of its scope, so every one of them is part of what it touches.
        if let Some(scope) = self.index.dynamic_scope(self.model, test, &reach) {
            reach.extend(self.index.classes.values().enumerate().filter(|(_, class)| scope.covers(class)).map(|(id, _)| id as u32));
            reach.sort_unstable();
            reach.dedup();
        }
        let mut hasher = Sha256::new();
        hasher.update(b"testwise-fingerprint-3\n");
        for id in &reach {
            hasher.update(self.class_lines[*id as usize].as_bytes());
        }
        let mut modules: BTreeSet<&str> = reach.iter().map(|id| self.class_modules[*id as usize]).collect();
        modules.insert(&test.module);
        let parts = [self.resource_parts(test, &modules), self.edge_parts(test), self.environment_parts(test)];
        for part in parts.iter().flatten() {
            hasher.update(part.as_bytes());
            hasher.update(b"\n");
        }
        hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The resource folders of every module the test reaches, and the files and folders its task declares as inputs, each
    /// as one digest of the files in it.
    fn resource_parts(&self, test: &TestClass, modules: &BTreeSet<&str>) -> Vec<String> {
        let mut entries: BTreeSet<&str> = BTreeSet::new();
        for path in modules {
            let Some(module) = self.model.module(path) else { continue };
            for set in &module.source_sets {
                if !module.is_test_set(set) || *path == test.module {
                    entries.extend(set.resource_dirs.iter().map(String::as_str));
                    // As processed for the tests: `processResources` may fill in values the sources do not hold.
                    entries.extend(set.resources_dir.iter().map(String::as_str));
                }
            }
        }
        let mut parts: Vec<String> = entries.into_iter().map(|entry| format!("files {} {}", relative_to(&self.model.root_dir, entry), self.entry_digest(entry, &[]))).collect();
        if let Some(task) = self.task_of(test) {
            // The folders as declared, read now: a file added to one since the model was read is an input too. What
            // testwise.toml says other tests read is left out of this test's part.
            let root = self.model.root_dir.trim_end_matches('/');
            let not_read: Vec<String> =
                self.config.inputs.iter().filter(|(_, names)| !ProjectConfig::names(names, &test.name)).map(|(key, _)| format!("{root}/{}", key.trim_end_matches('/'))).collect();
            let inputs: BTreeSet<&str> = task.input_roots.iter().chain(&task.input_files).map(String::as_str).collect();
            for entry in inputs {
                if not_read.iter().any(|key| is_inside(key, entry)) {
                    continue;
                }
                parts.push(format!("input {} {}", relative_to(&self.model.root_dir, entry), self.entry_digest(entry, &not_read)));
            }
        }
        parts
    }

    /// One digest of every file in a folder (or of one file), but those under `left_out`: their paths and contents. Worked
    /// out once per run.
    fn entry_digest(&self, entry: &str, left_out: &[String]) -> String {
        let key = format!("{entry}\n{}", left_out.join("\n"));
        if let Some(known) = self.entry_digests.borrow().get(&key) {
            return known.clone();
        }
        let mut hasher = Sha256::new();
        for file in files_of(entry).into_iter().filter(|file| !left_out.iter().any(|out| is_inside(out, file))) {
            hasher.update(format!("{} {}\n", relative_to(&self.model.root_dir, &file), self.file_hashes.hash(&file)).as_bytes());
        }
        let digest: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        self.entry_digests.borrow_mut().insert(key, digest.clone());
        digest
    }

    /// The files a project listed in `testwise.toml` as affecting this test. They are links bytecode cannot show, so they must be in the fingerprint.
    fn edge_parts(&self, test: &TestClass) -> Vec<String> {
        self.config
            .edges
            .iter()
            .filter(|(_, names)| ProjectConfig::names(names, &test.name))
            .map(|(file, _)| format!("edge {file} {}", self.file_hashes.hash(&format!("{}/{file}", self.model.root_dir.trim_end_matches('/')))))
            .collect()
    }

    fn environment_parts(&self, test: &TestClass) -> Vec<String> {
        let Some(task) = self.task_of(test) else { return Vec::new() };
        let jvm_args = task.all_jvm_args.as_ref().filter(|args| !args.is_empty()).unwrap_or(&task.jvm_args);
        let mut parts = vec![
            format!("jdk {}", task.jdk),
            format!("framework {}", task.framework),
            format!("classpath {}", task.classpath_jars.join(",")),
            format!("jvmArgs {}", jvm_args.iter().map(|a| self.normalize(a)).collect::<Vec<_>>().join(" ")),
            format!("workingDir {}", self.normalize(&task.working_dir)),
            format!("includePatterns {}", task.include_patterns.join(" ")),
            format!("excludePatterns {}", task.exclude_patterns.join(" ")),
        ];
        parts.extend(task.system_properties.iter().map(|(key, value)| format!("property {key}={}", self.normalize(value))));
        parts.extend(task.environment.iter().map(|(key, value)| format!("environment {key}={}", self.normalize(value))));
        parts.extend(self.filter_parts(test, task));
        // The contents of each library, under its file name only: the path differs from one checkout or machine to another.
        let mut libraries: Vec<String> =
            task.classpath_files.iter().map(|file| format!("library {} {}", file.rsplit('/').next().unwrap_or(file), self.file_hashes.hash(file))).collect();
        libraries.sort();
        parts.extend(libraries);
        parts
    }

    /// The framework's filters. A JUnit tag filter counts by what it does to this class: a tag expression that names none of
    /// the class's tags leaves it as it is, so it is left out. Where the class's tags cannot be told, the whole filter counts.
    fn filter_parts(&self, test: &TestClass, task: &crate::model::TestTask) -> Vec<String> {
        let tags = if task.framework.starts_with("JUnitPlatform") { self.index.tags_of(&test.name) } else { None };
        task.framework_filters
            .iter()
            .map(|(name, values)| match (&tags, name.as_str()) {
                (Some(tags), "includeTags" | "excludeTags") => {
                    let touching: Vec<&str> = values.iter().map(String::as_str).filter(|expression| !is_plain_tag(expression) || tags.contains(expression.trim())).collect();
                    // An include list that names none of the class's tags still keeps all of its tests from running.
                    let any = if name == "includeTags" && !values.is_empty() { " (some)" } else { "" };
                    format!("filter {name}{any} {}", touching.join(" "))
                }
                _ => format!("filter {name} {}", values.join(" ")),
            })
            .collect()
    }

    fn task_of(&self, test: &TestClass) -> Option<&crate::model::TestTask> {
        self.model.module(&test.module)?.test_tasks.iter().find(|task| task.path == test.task)
    }

    fn normalize(&self, text: &str) -> String {
        without_root(text, &self.model.root_dir)
    }
}

/// A tag name, not an expression such as `fast & !slow`.
fn is_plain_tag(expression: &str) -> bool {
    let expression = expression.trim();
    !expression.is_empty() && !expression.contains(['&', '|', '!', '(', ')', ' '])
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
    fn a_tag_expression_is_told_from_a_tag_name() {
        assert!(is_plain_tag("heavy"));
        assert!(is_plain_tag(" heavy "));
        assert!(!is_plain_tag("heavy & !slow"));
        assert!(!is_plain_tag("(a | b)"));
        assert!(!is_plain_tag(""));
    }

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
