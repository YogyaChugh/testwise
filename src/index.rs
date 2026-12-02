//! The dependency index: which classes exist in a build, which source file each came from, and which classes each
//! test can reach. It is built from the compiled classes, not from the source, and read again only for class files
//! whose size or time changed.

use crate::classfile::{self, ClassInfo};
use crate::model::ProjectModel;
use crate::source_scan::inline_declarations;
use crate::util::walk_all;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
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
const CLASS_INFO_VERSION: u32 = 3;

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
    /// The inline functions and properties each of those files declares.
    inline_names: BTreeMap<String, BTreeSet<String>>,
    /// The class graph by number: `names[i]` is class `i` (in name order, as in `classes`), `links[i]` the classes it reaches
    /// in one step. Walking numbers instead of names keeps the reach of a thousand tests over many thousand classes fast.
    names: Vec<String>,
    ids: HashMap<String, u32>,
    links: Vec<Vec<u32>>,
}

impl DependencyIndex {
    /// Reads every class file of every source set. `cache_file` keeps what was read, so unchanged class files are not read again.
    pub fn build(model: &ProjectModel, cache_file: Option<&Path>) -> DependencyIndex {
        let cache: BTreeMap<String, CachedClass> =
            cache_file.and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let mut fresh: BTreeMap<String, CachedClass> = BTreeMap::new();
        let mut classes = BTreeMap::new();
        let mut found: Vec<(&str, &str, String)> = Vec::new();
        for module in &model.modules {
            for set in &module.source_sets {
                for dir in &set.classes_dirs {
                    found.extend(walk_all(Path::new(dir)).into_iter().filter(|f| f.ends_with(".class")).map(|file| (module.path.as_str(), set.name.as_str(), file)));
                }
            }
        }
        let read = crate::util::parallel_map(&found, |(_, _, file)| read_class(file, &cache));
        for ((module, set, file), entry) in found.into_iter().zip(read) {
            let Some(entry) = entry else { continue };
            classes.insert(entry.info.name.clone(), IndexedClass { info: entry.info.clone(), module: module.to_string(), source_set: set.to_string(), class_file: file.clone() });
            fresh.insert(file, entry);
        }
        if let Some(file) = cache_file {
            let _ = crate::util::write_atomic(file, serde_json::to_string(&fresh).unwrap_or_default().as_bytes());
        }
        let (source_to_classes, inline_names, inline_declarers) = map_sources(model, &classes);
        let tests = find_tests(model, &classes);
        DependencyIndex::assemble(classes, tests, source_to_classes, inline_names, inline_declarers)
    }

    /// The index with its class graph numbered.
    fn assemble(
        classes: BTreeMap<String, IndexedClass>,
        tests: Vec<TestClass>,
        source_to_classes: BTreeMap<String, BTreeSet<String>>,
        inline_names: BTreeMap<String, BTreeSet<String>>,
        inline_declarers: BTreeMap<String, BTreeSet<String>>,
    ) -> DependencyIndex {
        let inline_files = inline_names.keys().cloned().collect();
        let names: Vec<String> = classes.keys().cloned().collect();
        let ids: HashMap<String, u32> = names.iter().enumerate().map(|(i, name)| (name.clone(), i as u32)).collect();
        let links = names
            .iter()
            .map(|name| {
                let indexed = &classes[name];
                let mut next: BTreeSet<u32> = indexed.info.refs.iter().filter_map(|r| ids.get(r).copied()).collect();
                for call in &indexed.info.inline_calls {
                    for declarer in inline_declarers.get(call).into_iter().flatten().filter(|d| *d != name) {
                        next.extend(ids.get(declarer).copied());
                    }
                }
                next.into_iter().collect()
            })
            .collect();
        DependencyIndex { classes, tests, source_to_classes, inline_files, inline_names, names, ids, links }
    }

    /// The number of a class in the graph.
    pub fn id_of(&self, class: &str) -> Option<u32> {
        self.ids.get(class).copied()
    }

    /// The internal name of class number `id`.
    pub fn name_of(&self, id: u32) -> &str {
        &self.names[id as usize]
    }

    /// Every project class `start` can reach, itself included, by number in ascending order (which is name order).
    pub fn reach_ids(&self, start: &str) -> Vec<u32> {
        let Some(first) = self.id_of(start) else { return Vec::new() };
        let mut seen = vec![false; self.names.len()];
        seen[first as usize] = true;
        let mut found = vec![first];
        let mut at = 0;
        while at < found.len() {
            let current = found[at];
            at += 1;
            for &next in &self.links[current as usize] {
                if !seen[next as usize] {
                    seen[next as usize] = true;
                    found.push(next);
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// The shortest chain of classes from `start` to the first of `targets` it reaches, both ends included; empty if none.
    pub fn chain_to(&self, start: &str, targets: &BTreeSet<u32>) -> Vec<String> {
        let Some(first) = self.id_of(start) else { return Vec::new() };
        let mut parent: Vec<Option<u32>> = vec![None; self.names.len()];
        let mut seen = vec![false; self.names.len()];
        seen[first as usize] = true;
        let mut queue = VecDeque::from([first]);
        while let Some(current) = queue.pop_front() {
            if targets.contains(&current) {
                let mut chain = vec![self.names[current as usize].clone()];
                let mut at = current;
                while let Some(up) = parent[at as usize] {
                    chain.push(self.names[up as usize].clone());
                    at = up;
                }
                chain.reverse();
                return chain;
            }
            for &next in &self.links[current as usize] {
                if !seen[next as usize] {
                    seen[next as usize] = true;
                    parent[next as usize] = Some(current);
                    queue.push_back(next);
                }
            }
        }
        Vec::new()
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

    /// What `source_file` (compiled to `classes`) declares that other classes copy: its constants, as `Class.NAME`, and its
    /// inline functions and properties, as `name()`. For the reason given when that copying decides the pick.
    pub fn copied_from(&self, source_file: &str, classes: &BTreeSet<String>) -> Vec<String> {
        let mut found: Vec<String> = classes
            .iter()
            .filter_map(|class| self.classes.get(class))
            .flat_map(|class| {
                let simple = class.info.name.rsplit('/').next().unwrap_or("").to_string();
                class.info.constants.iter().map(move |constant| format!("{simple}.{constant}"))
            })
            .collect();
        found.extend(self.inline_names.get(source_file).into_iter().flatten().map(|name| format!("{name}()")));
        found
    }

    /// The JUnit tags a test class runs with: those on it and its methods, its superclasses, its interfaces, its nested
    /// classes (they run with it), and those an annotation of the project carries (`@Slow` marked `@Tag("slow")`). None when
    /// that cannot be told: the class has an annotation, a superclass or an interface from a library outside the packages of
    /// Java, Kotlin and JUnit, which could carry a tag testwise cannot see.
    pub fn tags_of(&self, test_class: &str) -> Option<BTreeSet<String>> {
        const KNOWN: [&str; 7] = ["java/", "javax/", "jdk/", "sun/", "kotlin/", "org/junit/", "org/jetbrains/annotations/"];
        let start = test_class.replace('.', "/");
        let nested = format!("{start}$");
        let mut stack: Vec<String> = vec![start.clone()];
        stack.extend(self.classes.range(nested.clone()..).take_while(|(name, _)| name.starts_with(&nested)).map(|(name, _)| name.clone()));
        let mut seen = BTreeSet::new();
        let mut tags = BTreeSet::new();
        while let Some(name) = stack.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            match self.classes.get(&name) {
                Some(class) => {
                    tags.extend(class.info.tags.iter().cloned());
                    stack.extend(class.info.annotations.iter().cloned());
                    stack.extend(class.info.interfaces.iter().cloned());
                    stack.extend(class.info.super_name.iter().cloned());
                }
                None if KNOWN.iter().any(|package| name.starts_with(package)) => {}
                None => return None,
            }
        }
        Some(tags)
    }

    /// Every class by name with the hash of its bytecode, to compare a later build with.
    pub fn class_hashes(&self) -> BTreeMap<String, String> {
        self.classes.iter().map(|(name, class)| (name.clone(), class.info.hash.clone())).collect()
    }

    /// The classes, by number, whose bytecode is not what it was in `before`, or that are new. A class that copied a constant
    /// or an inline function whose value changed is compiled again with the new value, so it is among them.
    pub fn changed_classes(&self, before: &BTreeMap<String, String>) -> BTreeSet<u32> {
        self.classes.values().enumerate().filter(|(_, class)| before.get(&class.info.name) != Some(&class.info.hash)).map(|(id, _)| id as u32).collect()
    }

    /// How far a test can reach through reflection or dynamic loading, if any class it reaches (`reach`, by number) loads
    /// classes that way. Such a test may use any class of its own module and any main class of the modules it depends on.
    pub fn dynamic_scope(&self, model: &ProjectModel, test: &TestClass, reach: &[u32]) -> Option<DynamicScope> {
        let (class, indexed) = reach.iter().map(|id| (self.name_of(*id), &self.classes[self.name_of(*id)])).find(|(_, c)| !c.info.dynamic_loading.is_empty())?;
        let modules = model.dependencies_of(&test.module);
        let test_sets: BTreeSet<(String, String)> = model
            .modules
            .iter()
            .flat_map(|m| m.source_sets.iter().filter(|s| m.is_test_set(s)).map(move |s| (m.path.clone(), s.name.clone())))
            .collect();
        Some(DynamicScope { user: class.replace('/', "."), calls: indexed.info.dynamic_loading.clone(), own_module: test.module.clone(), modules, test_sets })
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

type SourceMaps = (BTreeMap<String, BTreeSet<String>>, BTreeMap<String, BTreeSet<String>>, BTreeMap<String, BTreeSet<String>>);

/// Matches each class with the source file it came from: the `SourceFile` name inside the package folders if that file
/// exists, otherwise any file of the same source set with that name. Also finds the files that declare inline functions.
fn map_sources(model: &ProjectModel, classes: &BTreeMap<String, IndexedClass>) -> SourceMaps {
    let mut by_set: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut inline_files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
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
                    inline_files.insert(file.clone(), names.iter().cloned().collect());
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
            constants: Vec::new(),
            tags: Vec::new(),
            annotations: Vec::new(),
            interfaces: Vec::new(),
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
