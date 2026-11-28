//! The dependency index: which classes exist in a build, which source file each came from, and which classes each
//! test can reach. It is built from the compiled classes, not from the source, and read again only for class files
//! whose size or time changed.

use crate::classfile::{self, ClassInfo};
use crate::model::ProjectModel;
use crate::source_scan::inline_declarations;
use crate::util::walk_all;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// A class together with the place it lives in.
#[derive(Clone, Debug)]
pub struct IndexedClass {
    pub info: ClassInfo,
    pub module: String,
    pub source_set: String,
    pub class_file: String,
}

impl IndexedClass {
    /// The name with dots, as test frameworks and Gradle spell it.
    pub fn dotted_name(&self) -> String {
        self.info.name.replace('/', ".")
    }
}

/// A test class and the Gradle task that runs it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TestClass {
    pub name: String,
    pub module: String,
    pub task: String,
}

/// The version of what is read from a class file. A cached entry of another version is read again, so a class file
/// that has not changed since an older testwise read it still gets every fact this version looks for.
const CLASS_INFO_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct CachedClass {
    #[serde(default)]
    version: u32,
    size: u64,
    modified: (u64, u32),
    info: ClassInfo,
}

pub struct DependencyIndex {
    pub classes: BTreeMap<String, IndexedClass>,
    pub tests: Vec<TestClass>,
    source_to_classes: BTreeMap<String, BTreeSet<String>>,
    /// Source files that declare an `inline` function or property.
    pub inline_files: BTreeSet<String>,
    /// For each inline function name, the classes compiled from the files that declare it.
    inline_declarers: BTreeMap<String, BTreeSet<String>>,
}

impl DependencyIndex {
    /// Reads every class file of every source set. `cache_file` keeps what was read, so unchanged class files are not read again.
    pub fn build(model: &ProjectModel, cache_file: Option<&Path>) -> DependencyIndex {
        let cache: BTreeMap<String, CachedClass> =
            cache_file.and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let mut fresh: BTreeMap<String, CachedClass> = BTreeMap::new();
        let mut classes = BTreeMap::new();
        for module in &model.modules {
            for set in &module.source_sets {
                for dir in &set.classes_dirs {
                    for file in walk_all(Path::new(dir)).into_iter().filter(|f| f.ends_with(".class")) {
                        let Some(entry) = read_class(&file, &cache) else { continue };
                        classes.insert(
                            entry.info.name.clone(),
                            IndexedClass { info: entry.info.clone(), module: module.path.clone(), source_set: set.name.clone(), class_file: file.clone() },
                        );
                        fresh.insert(file, entry);
                    }
                }
            }
        }
        if let Some(file) = cache_file {
            let _ = crate::util::write_atomic(file, serde_json::to_string(&fresh).unwrap_or_default().as_bytes());
        }
        let (source_to_classes, inline_files, inline_declarers) = map_sources(model, &classes);
        let tests = find_tests(model, &classes);
        DependencyIndex { classes, tests, source_to_classes, inline_files, inline_declarers }
    }

    /// The classes compiled from `source_file` (an absolute path). Empty when none is known.
    pub fn classes_of_source(&self, source_file: &str) -> BTreeSet<String> {
        self.source_to_classes.get(source_file).cloned().unwrap_or_default()
    }

    /// A class whose value other classes may have copied into themselves: it declares a constant, or comes from a file that declares an inline function.
    pub fn declares_inlined(&self, class: &str) -> bool {
        let Some(indexed) = self.classes.get(class) else { return false };
        indexed.info.declares_constant || self.source_of(class).is_some_and(|source| self.inline_files.contains(&source))
    }

    fn source_of(&self, class: &str) -> Option<String> {
        self.source_to_classes.iter().find(|(_, names)| names.contains(class)).map(|(source, _)| source.clone())
    }

    /// Every project class `start` can reach, with the class it was reached from (`None` for `start` itself).
    pub fn reach(&self, start: &str) -> BTreeMap<String, Option<String>> {
        let mut parent: BTreeMap<String, Option<String>> = BTreeMap::new();
        parent.insert(start.to_string(), None);
        let mut queue = VecDeque::from([start.to_string()]);
        while let Some(current) = queue.pop_front() {
            for next in self.links_of(&current) {
                if !parent.contains_key(&next) {
                    parent.insert(next.clone(), Some(current.clone()));
                    queue.push_back(next);
                }
            }
        }
        parent
    }

    /// How far a test can reach through reflection or dynamic loading, if any class it reaches loads classes that way.
    /// Such a test may use any class of its own module and any main class of the modules it depends on.
    pub fn dynamic_scope(&self, model: &ProjectModel, test: &TestClass, reach: &BTreeMap<String, Option<String>>) -> Option<DynamicScope> {
        let (class, indexed) = reach.keys().filter_map(|name| self.classes.get(name).map(|c| (name, c))).find(|(_, c)| !c.info.dynamic_loading.is_empty())?;
        let modules = model.dependencies_of(&test.module);
        let test_sets: BTreeSet<(String, String)> = model
            .modules
            .iter()
            .flat_map(|m| m.source_sets.iter().filter(|s| m.is_test_set(s)).map(move |s| (m.path.clone(), s.name.clone())))
            .collect();
        Some(DynamicScope { user: class.replace('/', "."), calls: indexed.info.dynamic_loading.clone(), own_module: test.module.clone(), modules, test_sets })
    }

    /// The chain from the start of `reach` to `target`, both included, or empty if `target` was not reached.
    pub fn chain(reach: &BTreeMap<String, Option<String>>, target: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = Some(target.to_string()).filter(|name| reach.contains_key(name));
        while let Some(name) = current {
            current = reach.get(&name).cloned().flatten();
            chain.push(name);
        }
        chain.reverse();
        chain
    }

    fn links_of(&self, name: &str) -> Vec<String> {
        let Some(indexed) = self.classes.get(name) else { return Vec::new() };
        let mut links: BTreeSet<String> = indexed.info.refs.iter().filter(|r| self.classes.contains_key(*r)).cloned().collect();
        for call in &indexed.info.inline_calls {
            if let Some(declarers) = self.inline_declarers.get(call) {
                links.extend(declarers.iter().filter(|d| d.as_str() != name).cloned());
            }
        }
        links.into_iter().collect()
    }
}

/// What a test that uses reflection or dynamic loading may reach: every class of its own module, and every main class of
/// the modules it depends on (their test classes are not on its classpath).
#[derive(Clone, Debug)]
pub struct DynamicScope {
    /// The first class the test reaches that loads classes dynamically, with dots.
    pub user: String,
    /// What that class calls: `Class.forName`, `ServiceLoader`, ...
    pub calls: Vec<String>,
    own_module: String,
    /// The test's module and every module it depends on, directly or through others.
    pub modules: BTreeSet<String>,
    test_sets: BTreeSet<(String, String)>,
}

impl DynamicScope {
    pub fn covers(&self, class: &IndexedClass) -> bool {
        class.module == self.own_module || (self.modules.contains(&class.module) && !self.test_sets.contains(&(class.module.clone(), class.source_set.clone())))
    }

    /// The sentence for `why`.
    pub fn describe(&self) -> String {
        format!("uses reflection ({} in {}), so it runs for any change in {}", self.calls.join(", "), self.user, self.modules.iter().cloned().collect::<Vec<_>>().join(", "))
    }
}

fn read_class(file: &str, cache: &BTreeMap<String, CachedClass>) -> Option<CachedClass> {
    let metadata = fs::metadata(file).ok()?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let stamp = (modified.as_secs(), modified.subsec_nanos());
    if let Some(cached) = cache.get(file).filter(|c| c.version == CLASS_INFO_VERSION && c.size == metadata.len() && c.modified == stamp) {
        return Some(CachedClass { version: CLASS_INFO_VERSION, size: cached.size, modified: cached.modified, info: cached.info.clone() });
    }
    let info = classfile::parse(&fs::read(file).ok()?).ok()?;
    Some(CachedClass { version: CLASS_INFO_VERSION, size: metadata.len(), modified: stamp, info })
}

type SourceMaps = (BTreeMap<String, BTreeSet<String>>, BTreeSet<String>, BTreeMap<String, BTreeSet<String>>);

/// Matches each class with the source file it came from: the `SourceFile` name inside the package folders if that file
/// exists, otherwise any file of the same source set with that name. Also finds the files that declare inline functions.
fn map_sources(model: &ProjectModel, classes: &BTreeMap<String, IndexedClass>) -> SourceMaps {
    let mut by_set: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut inline_files = BTreeSet::new();
    let mut inline_names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for module in &model.modules {
        for set in &module.source_sets {
            let mut files = Vec::new();
            for dir in &set.source_dirs {
                files.extend(walk_all(Path::new(dir)));
            }
            for file in files.iter().filter(|f| f.ends_with(".kt")) {
                let names = inline_declarations(&fs::read_to_string(file).unwrap_or_default());
                if !names.is_empty() {
                    inline_files.insert(file.clone());
                    for name in names {
                        inline_names.entry(name).or_default().insert(file.clone());
                    }
                }
            }
            by_set.insert((module.path.clone(), set.name.clone()), files);
        }
    }
    let mut source_to_classes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for indexed in classes.values() {
        let Some(source_name) = &indexed.info.source_file else { continue };
        let files = by_set.get(&(indexed.module.clone(), indexed.source_set.clone())).map(Vec::as_slice).unwrap_or(&[]);
        let package = indexed.info.name.rsplit_once('/').map(|(package, _)| package).unwrap_or("");
        let wanted = if package.is_empty() { source_name.clone() } else { format!("{package}/{source_name}") };
        let exact: Vec<&String> = files.iter().filter(|f| f.ends_with(&format!("/{wanted}"))).collect();
        let chosen: Vec<&String> = if exact.is_empty() { files.iter().filter(|f| f.rsplit('/').next() == Some(source_name.as_str())).collect() } else { exact };
        for file in chosen {
            source_to_classes.entry(file.clone()).or_default().insert(indexed.info.name.clone());
        }
    }
    let mut declarers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, files) in inline_names {
        for file in files {
            declarers.entry(name.clone()).or_default().extend(source_to_classes.get(&file).cloned().unwrap_or_default());
        }
    }
    (source_to_classes, inline_files, declarers)
}

/// Every non-abstract top-level class in a test task's class folders that has a test method itself or through a superclass.
fn find_tests(model: &ProjectModel, classes: &BTreeMap<String, IndexedClass>) -> Vec<TestClass> {
    let mut tests = BTreeSet::new();
    for module in &model.modules {
        for task in &module.test_tasks {
            for indexed in classes.values().filter(|c| c.module == module.path) {
                let in_task = task.test_classes_dirs.iter().any(|dir| indexed.class_file.starts_with(&format!("{dir}/")));
                if in_task && is_test(indexed, classes) {
                    tests.insert(TestClass { name: indexed.dotted_name(), module: module.path.clone(), task: task.path.clone() });
                }
            }
        }
    }
    tests.into_iter().collect()
}

/// A top-level class is a test when it has test methods, itself or through a superclass, or when a class nested in it has
/// (JUnit 5's `@Nested`). Nested classes are never tests of their own: they run, and are reported, with the class around them.
fn is_test(candidate: &IndexedClass, classes: &BTreeMap<String, IndexedClass>) -> bool {
    let simple = candidate.info.name.rsplit('/').next().unwrap_or("");
    if candidate.info.is_abstract || simple.contains('$') {
        return false;
    }
    let nested_prefix = format!("{}$", candidate.info.name);
    let mut nested = classes.range(nested_prefix.clone()..).take_while(|(name, _)| name.starts_with(&nested_prefix)).map(|(_, class)| class);
    has_test_methods(candidate, classes) || nested.any(|class| has_test_methods(class, classes))
}

/// True when the class or one of its superclasses in the project has a test method.
fn has_test_methods(candidate: &IndexedClass, classes: &BTreeMap<String, IndexedClass>) -> bool {
    let mut current = Some(candidate);
    let mut seen = BTreeSet::new();
    while let Some(class) = current {
        if !seen.insert(class.info.name.clone()) {
            return false;
        }
        if class.info.has_test_methods {
            return true;
        }
        current = class.info.super_name.as_ref().and_then(|name| classes.get(name));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, has_test_methods: bool, super_name: Option<&str>) -> (String, IndexedClass) {
        let info = ClassInfo {
            name: name.to_string(),
            hash: String::new(),
            source_file: None,
            super_name: super_name.map(str::to_string),
            is_abstract: false,
            refs: Vec::new(),
            has_test_methods,
            declares_constant: false,
            inline_calls: Vec::new(),
            dynamic_loading: Vec::new(),
        };
        (name.to_string(), IndexedClass { info, module: ":m".into(), source_set: "test".into(), class_file: format!("/b/{name}.class") })
    }

    #[test]
    fn a_class_whose_tests_are_all_nested_is_a_test_and_the_nested_classes_are_not() {
        let classes: BTreeMap<String, IndexedClass> = [
            class("p/OnlyNestedTest", false, None),
            class("p/OnlyNestedTest$Inner", true, None),
            class("p/OnlyNestedTest$Inner$Deeper", false, None),
            class("p/HelperLookalike", false, None),
            class("p/HelperLookalike$Lambda$1", false, None),
            class("p/PlainTest", true, None),
            class("p/Sub", false, Some("p/PlainTest")),
        ]
        .into_iter()
        .collect();
        let tests: Vec<&str> = classes.values().filter(|c| is_test(c, &classes)).map(|c| c.info.name.as_str()).collect();
        assert_eq!(tests, vec!["p/OnlyNestedTest", "p/PlainTest", "p/Sub"]);
    }
}
