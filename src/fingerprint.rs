//! The fingerprint of a test class: a hash of everything the test touches, written so that it is the same in every
//! folder on the machine. No absolute path of the project goes into it.

use crate::config::ProjectConfig;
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
}

impl<'a> Fingerprinter<'a> {
    pub fn new(model: &'a ProjectModel, index: &'a DependencyIndex, config: &'a ProjectConfig, properties: &'a [String]) -> Fingerprinter<'a> {
        Fingerprinter { model, index, config, properties, file_hashes: RefCell::new(BTreeMap::new()) }
    }

    pub fn fingerprint(&self, test: &TestClass) -> String {
        let reach: Vec<String> = self.index.reach(&test.name.replace('.', "/")).into_keys().collect();
        let mut parts = vec!["testwise-fingerprint-1".to_string()];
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
        text.replace(&self.model.root_dir, "<root>")
    }

    fn hash(&self, file: &str) -> String {
        self.file_hashes.borrow_mut().entry(file.to_string()).or_insert_with(|| sha256_file(Path::new(file))).clone()
    }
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
