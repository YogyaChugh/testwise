//! From changed files to tests, by the table in the design. Every rule that cannot be sure picks more tests, never fewer.

use crate::config::ProjectConfig;
use crate::index::{DependencyIndex, TestClass};
use crate::model::ProjectModel;
use crate::util::{is_build_file, is_inside, relative_to};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Why a test was picked: a sentence, and when it is known the chain of classes from the test to the changed file's class.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub text: String,
    #[serde(default)]
    pub chain: Vec<String>,
}

impl Reason {
    pub fn new(text: impl Into<String>) -> Reason {
        Reason { text: text.into(), chain: Vec::new() }
    }
}

/// The tests picked for a set of changed files, each with its reasons. The others are skipped as unaffected.
pub struct Selection {
    pub picked: BTreeMap<String, Vec<Reason>>,
}

pub struct Selector<'a> {
    model: &'a ProjectModel,
    index: &'a DependencyIndex,
    config: &'a ProjectConfig,
    /// Source files that declared an inline function when the last run was made. A file that stopped declaring one is still handled as if it did.
    previous_inline_files: &'a BTreeSet<String>,
    reaches: BTreeMap<String, BTreeMap<String, Option<String>>>,
}

impl<'a> Selector<'a> {
    pub fn new(model: &'a ProjectModel, index: &'a DependencyIndex, config: &'a ProjectConfig, previous_inline_files: &'a BTreeSet<String>) -> Selector<'a> {
        let reaches = index.tests.iter().map(|test| (test.name.clone(), index.reach(&test.name.replace('.', "/")))).collect();
        Selector { model, index, config, previous_inline_files, reaches }
    }

    /// Every test, for a stated reason.
    pub fn everything(&self, reason: &str) -> Selection {
        Selection { picked: self.index.tests.iter().map(|test| (test.name.clone(), vec![Reason::new(reason)])).collect() }
    }

    pub fn select(&self, changed_files: &[String]) -> Selection {
        let mut picked: BTreeMap<String, Vec<Reason>> = BTreeMap::new();
        for file in changed_files {
            let relative = relative_to(&self.model.root_dir, file);
            if is_build_file(&relative) {
                return self.everything(&format!("build file changed: {relative}"));
            }
            let Some(module) = self.model.module_of(file) else {
                return self.everything(&format!("changed outside every module: {relative}"));
            };
            let tests_of_module: Vec<&TestClass> = self.index.tests.iter().filter(|t| t.module == module.path).collect();
            let dependents = self.model.dependents_of(&module.path);
            let tests_of_dependents: Vec<&TestClass> = self.index.tests.iter().filter(|t| dependents.contains(&t.module)).collect();
            let mut matched = false;
            let mut pick = |tests: &[&TestClass], reason: Reason| {
                for test in tests {
                    let reasons = picked.entry(test.name.clone()).or_default();
                    if !reasons.contains(&reason) {
                        reasons.push(reason.clone());
                    }
                }
            };

            if let Some(names) = self.config.edges.get(&relative) {
                matched = true;
                let named: Vec<&TestClass> =
                    self.index.tests.iter().filter(|t| names.iter().any(|n| t.name == *n || t.name.ends_with(&format!(".{n}")))).collect();
                pick(&named, Reason::new(format!("listed in testwise.toml: {relative}")));
            }
            for task in &module.test_tasks {
                if task.input_files.iter().any(|input| is_inside(input, file)) {
                    matched = true;
                    let of_task: Vec<&TestClass> = self.index.tests.iter().filter(|t| t.task == task.path).collect();
                    pick(&of_task, Reason::new(format!("input of {}: {relative}", task.path)));
                }
            }
            for set in &module.source_sets {
                let is_test_set = module.is_test_set(set);
                if set.source_dirs.iter().any(|dir| is_inside(dir, file)) {
                    matched = true;
                    let classes = self.index.classes_of_source(file);
                    let scope = if is_test_set { &tests_of_module } else { &tests_of_dependents };
                    if classes.is_empty() {
                        pick(scope, Reason::new(format!("no compiled class is known for {relative}, so every test of its module and the modules above")));
                    } else if self.previous_inline_files.contains(file) || classes.iter().any(|c| self.index.declares_inlined(c)) {
                        pick(scope, Reason::new(format!("{relative} declares a constant or an inline function, which other classes copy")));
                    } else {
                        for test in &self.index.tests {
                            let reach = &self.reaches[&test.name];
                            if let Some(hit) = classes.iter().find(|c| reach.contains_key(*c)) {
                                let chain: Vec<String> = DependencyIndex::chain(reach, hit).iter().map(|c| c.replace('/', ".")).collect();
                                pick(&[test], Reason { text: format!("{relative} is reached: {}", chain.join(" -> ")), chain });
                            }
                        }
                    }
                }
                if set.resource_dirs.iter().any(|dir| is_inside(dir, file)) {
                    matched = true;
                    let scope = if is_test_set { &tests_of_module } else { &tests_of_dependents };
                    pick(scope, Reason::new(format!("resource changed: {relative}")));
                }
            }
            if !matched {
                pick(&tests_of_module, Reason::new(format!("file inside the module: {relative}")));
            }
        }
        Selection { picked }
    }
}
