//! The mutation check. For each production file of the sample project: break it, run every test with plain Gradle
//! (no selection, no store: the judge), and require that every test that fails was picked by selection. Then run only
//! the picked tests and require that they fail in exactly the same way. A test that fails but was not picked is a
//! hole in selection, and this check fails.

mod common;

use common::Fixture;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;
use testwise::config::ProjectConfig;
use testwise::index::DependencyIndex;
use testwise::gradle::Gradle;
use testwise::junit;
use testwise::model::ProjectModel;
use testwise::runner;
use testwise::select::Selector;
use testwise::util::walk_all;

/// One breaking change per production file: the text to find and what to put in its place.
const MUTATIONS: &[(&str, &str, &str)] = &[
    ("base/src/main/java/sample/base/Strings.java", "Character.toUpperCase(word.charAt(0))", "Character.toLowerCase(word.charAt(0))"),
    ("base/src/main/java/sample/base/Limits.java", "MAX_ITEMS = 5", "MAX_ITEMS = 6"),
    ("core/src/main/kotlin/sample/core/Rates.kt", "TAX_PERCENT = 20", "TAX_PERCENT = 25"),
    ("core/src/main/kotlin/sample/core/Pricing.kt", "cents * quantity", "cents * quantity * 2"),
    ("core/src/main/kotlin/sample/core/Format.kt", "padStart(2, '0')", "padStart(3, '0')"),
    ("core/src/main/kotlin/sample/core/Plugin.kt", "\"standard\"", "\"custom\""),
    ("core/src/main/kotlin/sample/core/Discounts.kt", "getProperty(\"bulk\").toInt()", "getProperty(\"bulk\").toInt() + 1"),
    ("core/src/main/resources/sample/core/discounts.properties", "bulk=10", "bulk=15"),
    ("app/src/main/kotlin/sample/app/Cart.kt", "cents += Pricing.total(unitCents, quantity)", "cents += Pricing.total(unitCents, quantity) + 1"),
    ("app/src/main/kotlin/sample/app/Banner.kt", "\"Welcome\"", "\"Hello\""),
];

/// Every file a person wrote for production, found from the folders, so a new file without a mutation fails the check.
fn production_files(fixture: &Fixture, model: &ProjectModel) -> BTreeSet<String> {
    let mut files = BTreeSet::new();
    for module in &model.modules {
        for set in module.source_sets.iter().filter(|set| !module.is_test_set(set)) {
            for dir in set.source_dirs.iter().chain(&set.resource_dirs) {
                files.extend(walk_all(Path::new(dir)));
            }
        }
    }
    files.into_iter().map(|file| file.strip_prefix(&format!("{}/", fixture.path(""))).map(str::to_string).unwrap_or(file)).collect()
}

/// The tests that failed in the last Gradle run, from the result files of every test task.
fn failing(model: &ProjectModel) -> (BTreeSet<String>, usize) {
    let mut failed = BTreeSet::new();
    let mut seen = 0;
    for task in model.modules.iter().flat_map(|m| &m.test_tasks) {
        for (class, result) in junit::read_directory(Path::new(&task.results_dir), None) {
            seen += 1;
            if result.failed() {
                failed.insert(class);
            }
        }
    }
    (failed, seen)
}

#[test]
fn every_failing_test_was_picked() {
    let fixture = Fixture::new();
    let (model, _) = fixture.build();
    let gradle = Gradle::new(&fixture.root, &fixture.home, &[]);

    let covered: BTreeSet<String> = MUTATIONS.iter().map(|(file, _, _)| file.to_string()).collect();
    let all = production_files(&fixture, &model);
    assert_eq!(all, covered, "every production file needs a mutation, and every mutation a file");

    let baseline = Instant::now();
    assert!(gradle.run_all_tests().unwrap().succeeded, "the unbroken sample must pass");
    let full_run_seconds = baseline.elapsed().as_secs_f64();
    let (failed, seen) = failing(&model);
    assert!(failed.is_empty() && seen == 7, "baseline: {failed:?}, {seen} result files");

    let config = ProjectConfig::default();
    let no_inline = BTreeSet::new();
    let mut table = Vec::new();
    let mut misses = Vec::new();
    for (file, find, replace) in MUTATIONS {
        let original = fixture.read(file);
        assert!(original.contains(find), "{file} does not contain '{find}'");
        fixture.write(file, &original.replacen(find, replace, 1));

        let compiled = gradle.compile().unwrap();
        assert!(compiled.succeeded, "{file} did not compile after the change:\n{}", compiled.output);
        let index = DependencyIndex::build(&model, None);
        let selection = Selector::new(&model, &index, &config, &no_inline).select(&[fixture.path(file)]);

        // The judge: every test, plain Gradle.
        let started = Instant::now();
        gradle.run_all_tests().unwrap();
        let full_seconds = started.elapsed().as_secs_f64();
        let (failed, seen) = failing(&model);
        assert_eq!(seen, 7, "the full run left {seen} result files for {file}");
        assert!(!failed.is_empty(), "the change to {file} broke no test, so the check proves nothing");
        let not_picked: Vec<&String> = failed.iter().filter(|class| !selection.picked.contains_key(*class)).collect();
        if !not_picked.is_empty() {
            misses.push(format!("{file}: failed but not picked: {not_picked:?}"));
        }

        // The picked tests alone must fail the same way.
        let picked: Vec<_> = index.tests.iter().filter(|t| selection.picked.contains_key(&t.name)).cloned().collect();
        let started = Instant::now();
        let results = runner::run(&gradle, &model, &picked).unwrap();
        let picked_seconds = started.elapsed().as_secs_f64();
        let failed_when_picked: BTreeSet<String> = results.values().filter(|r| r.failed()).map(|r| r.test_class.clone()).collect();
        let failed_picked_part: BTreeSet<String> = failed.iter().filter(|c| selection.picked.contains_key(*c)).cloned().collect();
        assert_eq!(failed_when_picked, failed_picked_part, "running only the picked tests for {file}");

        table.push(format!("{file}: picked {} of 7, {} fail, picked run {picked_seconds:.1} s, full run {full_seconds:.1} s", picked.len(), failed.len()));
        fixture.write(file, &original);
    }
    eprintln!("unbroken full run: {full_run_seconds:.1} s");
    for row in &table {
        eprintln!("{row}");
    }
    assert!(misses.is_empty(), "selection missed failing tests:\n{}", misses.join("\n"));
}
