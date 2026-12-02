//! What testwise knows about a Gradle build: its modules, their source sets and their test tasks.
//! The init script writes this as JSON; the field names match it.

use crate::util::{is_inside, Canonicalizer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectModel {
    pub root_dir: String,
    pub modules: Vec<Module>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Module {
    pub path: String,
    pub dir: String,
    pub source_sets: Vec<SourceSet>,
    pub test_tasks: Vec<TestTask>,
    pub project_deps: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceSet {
    pub name: String,
    pub source_dirs: Vec<String>,
    pub resource_dirs: Vec<String>,
    pub classes_dirs: Vec<String>,
    /// Where Gradle puts the processed resources (`processResources` can fill in values, even from a `-P` property).
    pub resources_dir: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TestTask {
    pub name: String,
    pub path: String,
    pub framework: String,
    pub test_classes_dirs: Vec<String>,
    /// The names of the files on the classpath (the project's own jars included).
    pub classpath_jars: Vec<String>,
    /// The files on the classpath that the build does not make: jars from the Gradle cache, local jars. A file keeps its
    /// name when its contents change (a `-SNAPSHOT`, a jar replaced in place), so the fingerprint holds their contents.
    pub classpath_files: Vec<String>,
    pub input_files: Vec<String>,
    /// The files and folders the task declared as inputs, as written (`inputFiles` lists what was in them when the model was read;
    /// a file added later is under a root but not in that list).
    pub input_roots: Vec<String>,
    pub jvm_args: Vec<String>,
    pub system_properties: std::collections::BTreeMap<String, String>,
    pub jdk: String,
    pub results_dir: String,
    /// Every argument of the test JVM, those of argument providers and system properties included. None when Gradle could not say.
    pub all_jvm_args: Option<Vec<String>>,
    /// The environment variables the build sets for the tests, where they differ from Gradle's own.
    pub environment: std::collections::BTreeMap<String, String>,
    pub working_dir: String,
    /// The test filter of the build script (`filter { includeTestsMatching(...) }`).
    pub include_patterns: Vec<String>,
    pub exclude_patterns: Vec<String>,
    /// The test framework's own filters, by name: `includeTags`, `excludeTags`, `includeEngines`, `includeCategories`, ...
    pub framework_filters: std::collections::BTreeMap<String, Vec<String>>,
}

impl TestTask {
    /// True when `file` is one of the task's declared inputs, or lies under a folder it declared.
    pub fn reads(&self, file: &str) -> bool {
        self.input_roots.iter().chain(&self.input_files).any(|input| is_inside(input, file))
    }

    /// True when the build filters which tests the task runs: by JUnit tags, categories, groups, engines or name patterns.
    pub fn filters_tests(&self) -> bool {
        !self.include_patterns.is_empty() || !self.exclude_patterns.is_empty() || self.framework_filters.values().any(|values| !values.is_empty())
    }
}

impl ProjectModel {
    /// The model with every folder and file path in the one form `util::slashed` gives. Gradle writes a path the way the build
    /// was started (a short 8.3 name stays short, a link stays a link), and the changed files testwise compares it with are
    /// brought to the disk's own spelling.
    pub fn canonical(mut self) -> ProjectModel {
        let mut canon = Canonicalizer::default();
        let mut each = |paths: &mut [String]| {
            // An empty path means "none"; it must not become the current folder.
            for path in paths.iter_mut().filter(|path| !path.is_empty()) {
                *path = canon.slashed(Path::new(path.as_str()));
            }
        };
        each(std::slice::from_mut(&mut self.root_dir));
        for module in &mut self.modules {
            each(std::slice::from_mut(&mut module.dir));
            for set in &mut module.source_sets {
                each(&mut set.source_dirs);
                each(&mut set.resource_dirs);
                each(&mut set.classes_dirs);
                each(set.resources_dir.as_mut_slice());
            }
            for task in &mut module.test_tasks {
                each(&mut task.test_classes_dirs);
                each(&mut task.input_files);
                each(&mut task.input_roots);
                each(std::slice::from_mut(&mut task.results_dir));
                each(std::slice::from_mut(&mut task.working_dir));
            }
        }
        self
    }

    pub fn module(&self, path: &str) -> Option<&Module> {
        self.modules.iter().find(|module| module.path == path)
    }

    /// The module whose folder is the deepest one containing `path`, or none if the path is outside all of them.
    pub fn module_of(&self, path: &str) -> Option<&Module> {
        self.modules.iter().filter(|module| is_inside(&module.dir, path)).max_by_key(|module| module.dir.len())
    }

    /// The module itself and every module it depends on, directly or through others.
    pub fn dependencies_of(&self, module_path: &str) -> BTreeSet<String> {
        let mut result: BTreeSet<String> = BTreeSet::from([module_path.to_string()]);
        let mut queue = vec![module_path.to_string()];
        while let Some(current) = queue.pop() {
            for dep in self.module(&current).map(|m| m.project_deps.clone()).unwrap_or_default() {
                if result.insert(dep.clone()) {
                    queue.push(dep);
                }
            }
        }
        result
    }

    /// The module itself and every module that depends on it, directly or through others.
    pub fn dependents_of(&self, module_path: &str) -> BTreeSet<String> {
        let mut result: BTreeSet<String> = BTreeSet::from([module_path.to_string()]);
        loop {
            let before = result.len();
            for module in &self.modules {
                if !result.contains(&module.path) && module.project_deps.iter().any(|dep| result.contains(dep)) {
                    result.insert(module.path.clone());
                }
            }
            if result.len() == before {
                return result;
            }
        }
    }
}

impl Module {
    pub fn is_test_set(&self, set: &SourceSet) -> bool {
        self.test_tasks.iter().any(|task| set.classes_dirs.iter().any(|dir| task.test_classes_dirs.contains(dir)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(path: &str, dir: &str, deps: &[&str]) -> Module {
        Module {
            path: path.into(),
            dir: dir.into(),
            project_deps: deps.iter().map(|d| d.to_string()).collect(),
            ..Module::default()
        }
    }

    fn model() -> ProjectModel {
        ProjectModel {
            root_dir: "/r".into(),
            modules: vec![module(":", "/r", &[]), module(":base", "/r/base", &[]), module(":core", "/r/core", &[":base"]), module(":app", "/r/app", &[":core"])],
        }
    }

    #[test]
    fn dependents_follow_the_chain_and_include_the_module() {
        let all = model().dependents_of(":base");
        assert_eq!(all.into_iter().collect::<Vec<_>>(), vec![":app", ":base", ":core"]);
        assert_eq!(model().dependents_of(":app").len(), 1);
    }

    #[test]
    fn dependencies_follow_the_chain_down_and_include_the_module() {
        assert_eq!(model().dependencies_of(":app").into_iter().collect::<Vec<_>>(), vec![":app", ":base", ":core"]);
        assert_eq!(model().dependencies_of(":base").into_iter().collect::<Vec<_>>(), vec![":base"]);
    }

    #[test]
    fn the_deepest_module_owns_a_path() {
        let model = model();
        assert_eq!(model.module_of("/r/core/src/A.kt").unwrap().path, ":core");
        assert_eq!(model.module_of("/r/notes.txt").unwrap().path, ":");
        assert!(model.module_of("/elsewhere/x").is_none());
    }
}
