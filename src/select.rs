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
    /// What each test reaches, by class number in ascending order.
    reaches: BTreeMap<String, Vec<u32>>,
    /// The tests that use reflection or dynamic loading, with what they may reach that way.
    dynamic: BTreeMap<String, DynamicScope>,
    /// The classes whose bytecode changed since the files were last compared, by number, when that is known.
    recompiled: Option<BTreeSet<u32>>,
}

impl<'a> Selector<'a> {
    pub fn new(model: &'a ProjectModel, index: &'a DependencyIndex, config: &'a ProjectConfig, previous_inline_files: &'a BTreeSet<String>) -> Selector<'a> {
        let reaches: BTreeMap<String, Vec<u32>> = index.tests.iter().map(|test| (test.name.clone(), index.reach_ids(&test.name.replace('.', "/")))).collect();
        let dynamic = index.tests.iter().filter_map(|test| Some((test.name.clone(), index.dynamic_scope(model, test, &reaches[&test.name])?))).collect();
        Selector { model, index, config, previous_inline_files, reaches, dynamic, recompiled: None }
    }

    /// Tells the selector which classes have new bytecode since the state the changed files are measured against. A class that
    /// copied a constant or an inline function of a changed file is compiled again, so with this a change to such a file picks
    /// the tests that reach the classes that copied it, instead of every test of its module and the modules above.
    pub fn with_recompiled(mut self, classes: BTreeSet<u32>) -> Selector<'a> {
        self.recompiled = Some(classes);
        self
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
                        let of_task = self.index.tests.iter().filter(|t| t.task == task.path);
                        match self.config.readers_of(&relative) {
                            Some((key, names)) => {
                                let readers: Vec<&TestClass> = of_task.filter(|t| ProjectConfig::names(names, &t.name)).collect();
                                pick(&readers, Reason::new(format!("input of {}: {relative}, read by the tests testwise.toml lists for {key}", task.path)));
                            }
                            None => {
                                let all: Vec<&TestClass> = of_task.collect();
                                let text = format!("input of {}: {relative} (every test of the task; [inputs] in testwise.toml can name the ones that read it)", task.path);
                                pick(&all, Reason::new(text));
                            }
                        }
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
        self.pick_recompiled(changed_files, &mut picked);
        Selection { picked }
    }

    /// The tests that reach a class whose bytecode changed although its own source did not change: it copied a constant or an
    /// inline function that did, or it was made by a tool from something that did.
    fn pick_recompiled(&self, changed_files: &[String], picked: &mut BTreeMap<String, Vec<Reason>>) {
        let Some(recompiled) = &self.recompiled else { return };
        let of_changed: BTreeSet<u32> = changed_files.iter().flat_map(|file| self.index.classes_of_source(file)).filter_map(|c| self.index.id_of(&c)).collect();
        let targets: BTreeSet<u32> = recompiled.difference(&of_changed).copied().collect();
        if targets.is_empty() {
            return;
        }
        for test in &self.index.tests {
            let reach = &self.reaches[&test.name];
            if !targets.iter().any(|id| reach.binary_search(id).is_ok()) {
                continue;
            }
            let chain: Vec<String> = self.index.chain_to(&test.name.replace('.', "/"), &targets).iter().map(|c| c.replace('/', ".")).collect();
            let reason = Reason { text: format!("{} was compiled again with new bytecode: {}", chain.last().cloned().unwrap_or_default(), chain.join(" -> ")), chain };
            let reasons = picked.entry(test.name.clone()).or_default();
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
    }

    fn tests_of(&self, modules: &BTreeSet<String>) -> Vec<&TestClass> {
        self.index.tests.iter().filter(|t| modules.contains(&t.module)).collect()
    }

    /// The tests a changed source file affects: those that reach a class compiled from it, or all of `scope` where that cannot be told.
    fn pick_for_source(&self, file: &str, relative: &str, scope: &[&TestClass], pick: &mut impl FnMut(&[&TestClass], Reason)) {
        let classes = self.index.classes_of_source(file);
        let copied = self.previous_inline_files.contains(file) || classes.iter().any(|c| self.index.declares_inlined(c));
        if classes.is_empty() {
            pick(scope, Reason::new(format!("no compiled class is known for {relative}, so every test of its module and the modules above")));
        } else if copied && self.recompiled.is_none() {
            // Which classes copied it cannot be told without knowing which were compiled again.
            let copied = self.index.copied_from(file, &classes);
            let what = if copied.is_empty() { "a constant or an inline function".to_string() } else { copied.join(", ") };
            pick(scope, Reason::new(format!("{relative} declares {what}, which other classes copy into their own code")));
        } else {
            let mut reached = false;
            let ids: BTreeSet<u32> = classes.iter().filter_map(|c| self.index.id_of(c)).collect();
            for test in &self.index.tests {
                let reach = &self.reaches[&test.name];
                if ids.iter().any(|id| reach.binary_search(id).is_ok()) {
                    reached = true;
                    let chain: Vec<String> = self.index.chain_to(&test.name.replace('.', "/"), &ids).iter().map(|c| c.replace('/', ".")).collect();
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
            // A class that only holds constants is named by no class that uses them: the classes that copied them, compiled
            // again, are the link, and `pick_recompiled` picks the tests that reach them.
            let copies_reached = copied
                && self.recompiled.as_ref().is_some_and(|recompiled| {
                    let copies: Vec<u32> = recompiled.difference(&ids).copied().collect();
                    self.reaches.values().any(|reach| copies.iter().any(|id| reach.binary_search(id).is_ok()))
                });
            if !reached && !copies_reached {
                // Code that no test uses may still shape what the tests read (it can write a generated file) or be loaded by a name made at run time.
                pick(scope, Reason::new(format!("no test reaches the classes compiled from {relative}, so every test of its module and the modules above")));
            }
        }
    }
}
