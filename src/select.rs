//! From changed files to tests, by the table in the design. Every rule that cannot be sure picks more tests, never fewer.

use crate::config::ProjectConfig;
use crate::index::{DependencyIndex, DynamicScope, TestClass};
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
    /// The tests that use reflection or dynamic loading, with what they may reach that way.
    dynamic: BTreeMap<String, DynamicScope>,
}

impl<'a> Selector<'a> {
    pub fn new(model: &'a ProjectModel, index: &'a DependencyIndex, config: &'a ProjectConfig, previous_inline_files: &'a BTreeSet<String>) -> Selector<'a> {
        let reaches: BTreeMap<String, BTreeMap<String, Option<String>>> =
            index.tests.iter().map(|test| (test.name.clone(), index.reach(&test.name.replace('.', "/")))).collect();
        let dynamic = index.tests.iter().filter_map(|test| Some((test.name.clone(), index.dynamic_scope(model, test, &reaches[&test.name])?))).collect();
        Selector { model, index, config, previous_inline_files, reaches, dynamic }
    }

    /// Every test, for a stated reason.
    pub fn everything(&self, reason: &str) -> Selection {
        Selection { picked: self.index.tests.iter().map(|test| (test.name.clone(), vec![Reason::new(reason)])).collect() }
    }

    pub fn select(&self, changed_files: &[String]) -> Selection {
        let mut picked: BTreeMap<String, Vec<Reason>> = BTreeMap::new();
        for file in changed_files {
            let relative = relative_to(&self.model.root_dir, file);
            if is_build_file(&relative) || self.config.build_files.contains(&relative) {
                return self.everything(&format!("build file changed: {relative}"));
            }
            let Some(owner) = self.model.module_of(file) else {
                return self.everything(&format!("changed outside every module: {relative}"));
            };
            let mut pick = |tests: &[&TestClass], reason: Reason| {
                for test in tests {
                    let reasons = picked.entry(test.name.clone()).or_default();
                    if !reasons.contains(&reason) {
                        reasons.push(reason.clone());
                    }
                }
            };
            let mut matched = false;

            if let Some(names) = self.config.edges.get(&relative) {
                matched = true;
                let named: Vec<&TestClass> =
                    self.index.tests.iter().filter(|t| names.iter().any(|n| t.name == *n || t.name.ends_with(&format!(".{n}")))).collect();
                pick(&named, Reason::new(format!("listed in testwise.toml: {relative}")));
            }
            // A file belongs to every module that compiles it or declares it as an input, not only to the module whose folder it is in:
            // a module may compile a source folder of another, and a test task may read files of any module.
            for module in &self.model.modules {
                for task in &module.test_tasks {
                    if task.reads(file) {
                        matched = true;
                        let of_task: Vec<&TestClass> = self.index.tests.iter().filter(|t| t.task == task.path).collect();
                        pick(&of_task, Reason::new(format!("input of {}: {relative}", task.path)));
                    }
                }
                let tests_of_module = self.tests_of(&BTreeSet::from([module.path.clone()]));
                let tests_of_dependents = self.tests_of(&self.model.dependents_of(&module.path));
                for set in &module.source_sets {
                    let scope = if module.is_test_set(set) { &tests_of_module } else { &tests_of_dependents };
                    if set.source_dirs.iter().any(|dir| is_inside(dir, file)) {
                        matched = true;
                        self.pick_for_source(file, &relative, scope, &mut pick);
                    }
                    if set.resource_dirs.iter().any(|dir| is_inside(dir, file)) {
                        matched = true;
                        pick(scope, Reason::new(format!("resource changed: {relative}")));
                    }
                }
            }
            if !matched {
                pick(&self.tests_of(&BTreeSet::from([owner.path.clone()])), Reason::new(format!("file inside the module: {relative}")));
            }
        }
        Selection { picked }
    }

    fn tests_of(&self, modules: &BTreeSet<String>) -> Vec<&TestClass> {
        self.index.tests.iter().filter(|t| modules.contains(&t.module)).collect()
    }

    /// The tests a changed source file affects: those that reach a class compiled from it, or all of `scope` where that cannot be told.
    fn pick_for_source(&self, file: &str, relative: &str, scope: &[&TestClass], pick: &mut impl FnMut(&[&TestClass], Reason)) {
        let classes = self.index.classes_of_source(file);
        if classes.is_empty() {
            pick(scope, Reason::new(format!("no compiled class is known for {relative}, so every test of its module and the modules above")));
        } else if self.previous_inline_files.contains(file) || classes.iter().any(|c| self.index.declares_inlined(c)) {
            pick(scope, Reason::new(format!("{relative} declares a constant or an inline function, which other classes copy")));
        } else {
            let mut reached = false;
            for test in &self.index.tests {
                let reach = &self.reaches[&test.name];
                if let Some(hit) = classes.iter().find(|c| reach.contains_key(*c)) {
                    reached = true;
                    let chain: Vec<String> = DependencyIndex::chain(reach, hit).iter().map(|c| c.replace('/', ".")).collect();
                    pick(&[test], Reason { text: format!("{relative} is reached: {}", chain.join(" -> ")), chain });
                }
            }
            // A test that loads classes by a name made at run time, or through a registry, may use any of these classes.
            for test in &self.index.tests {
                let Some(scope) = self.dynamic.get(&test.name) else { continue };
                if classes.iter().any(|c| self.index.classes.get(c).is_some_and(|class| scope.covers(class))) {
                    pick(&[test], Reason::new(format!("{}: {relative} changed", scope.describe())));
                }
            }
            if !reached {
                // Code that no test uses may still shape what the tests read (it can write a generated file) or be loaded by a name made at run time.
                pick(scope, Reason::new(format!("no test reaches the classes compiled from {relative}, so every test of its module and the modules above")));
            }
        }
    }
}
