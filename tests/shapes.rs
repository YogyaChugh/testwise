//! Selection on the build shapes the sample does not have: a diamond and a chain of modules, `api` and `implementation`
//! dependencies, Java and Kotlin in one module and across modules, test fixtures, a test resource, and generated sources.
//! For each kind of change: the expected picks, and the mutation check (break it, run every test with plain Gradle, and
//! require that every test that fails was picked, and fails the same way when only the picked tests run).

mod common;

use common::{failing, Fixture};
use std::collections::BTreeSet;
use testwise::config::ProjectConfig;
use testwise::gradle::Gradle;
use testwise::index::DependencyIndex;
use testwise::runner;
use testwise::select::Selector;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

const ALL: [&str; 9] = ["UnitsTest", "AreaTest", "ReportTest", "LeftTest", "RightTest", "TopTest", "FixtureTest", "ResourceTest", "GeneratedTest"];

/// One breaking change per kind of file, the text to find, what to put in its place, and the tests selection must pick.
const CHANGES: &[(&str, &str, &str, &[&str])] = &[
    // The bottom of a chain of four modules: everything above it that reaches it.
    ("base/src/main/java/shapes/base/Units.java", "mm / 10.0", "mm / 5.0", &["UnitsTest", "AreaTest", "ReportTest", "LeftTest", "RightTest", "TopTest", "FixtureTest", "ResourceTest"]),
    // Java used by Kotlin in the same module.
    ("core/src/main/java/shapes/core/Scale.java", "Units.toCm(20.0)", "Units.toCm(30.0)", &["AreaTest", "ReportTest", "LeftTest", "RightTest", "TopTest", "FixtureTest", "ResourceTest"]),
    // Kotlin used by Java in the same module and in the module above.
    ("core/src/main/kotlin/shapes/core/Area.kt", "side * side * Scale.factor()", "side * side * Scale.factor() + 1", &["AreaTest", "ReportTest", "LeftTest", "RightTest", "TopTest", "FixtureTest", "ResourceTest"]),
    // Reached by :top only through :right, whose dependency on :core is implementation, not api.
    ("core/src/main/java/shapes/core/Report.java", "\"area=\"", "\"area:\"", &["ReportTest", "RightTest", "TopTest", "ResourceTest"]),
    // A test fixture of :core, used by a test of :core and a test of :top.
    ("core/src/testFixtures/java/shapes/core/Samples.java", "return 3.0", "return 4.0", &["ReportTest", "FixtureTest"]),
    // One side of the diamond.
    ("left/src/main/java/shapes/left/Left.java", "+ 1", "+ 2", &["LeftTest", "TopTest", "ResourceTest"]),
    ("right/src/main/kotlin/shapes/right/Right.kt", "Report.of(2.0)", "Report.of(3.0)", &["RightTest", "TopTest", "ResourceTest"]),
    // The top of the diamond.
    ("top/src/main/java/shapes/top/Top.java", "\" \"", "\" / \"", &["TopTest", "ResourceTest"]),
    // A test resource: the tests of its module.
    ("top/src/test/resources/expected-summary.txt", "area=8.0", "area=9.0", &["TopTest", "FixtureTest", "ResourceTest"]),
    // The annotation processor: the class it writes changes, in a module that reaches it only through annotationProcessor.
    ("processor/src/main/java/shapes/processor/GreetingProcessor.java", "SUFFIX = \"!\"", "SUFFIX = \"?\"", &["GeneratedTest"]),
    // The annotated source the generated class is made from.
    ("gen/src/main/java/shapes/gen/Hello.java", "@Greet(\"hello\")", "@Greet(\"hi\")", &["GeneratedTest"]),
];

#[test]
fn every_test_whose_result_changes_is_picked_in_each_shape() {
    let fixture = Fixture::of("shapes");
    let (model, index) = fixture.build();
    let short = |names: &mut dyn Iterator<Item = String>| -> BTreeSet<String> { names.map(|name| name.rsplit('.').next().unwrap().to_string()).collect() };
    assert_eq!(short(&mut index.tests.iter().map(|t| t.name.clone())), set(&ALL), "the tests found in the classes");

    let gradle = Gradle::new(&fixture.root, &fixture.home, &[]);
    assert!(gradle.run_all_tests().unwrap().succeeded, "the unbroken fixture must pass");
    let (failed, seen) = failing(&model);
    assert!(failed.is_empty() && seen == ALL.len(), "baseline: {failed:?}, {seen} result files");

    let config = ProjectConfig::default();
    let no_inline = BTreeSet::new();
    let mut wrong = Vec::new();
    for (file, find, replace, expected) in CHANGES {
        let original = fixture.read(file);
        assert!(original.contains(find), "{file} does not contain '{find}'");
        fixture.write(file, &original.replacen(find, replace, 1));

        let compiled = gradle.compile().unwrap();
        assert!(compiled.succeeded, "{file} did not compile after the change:\n{}", compiled.output);
        let index = DependencyIndex::build(&model, None);
        let selection = Selector::new(&model, &index, &config, &no_inline).select(&[fixture.path(file)]);
        let picked = short(&mut selection.picked.keys().cloned());
        if picked != set(expected) {
            wrong.push(format!("{file}: picked {picked:?}, expected {:?}", set(expected)));
        }

        // The judge: every test, plain Gradle.
        gradle.run_all_tests().unwrap();
        let (failed, seen) = failing(&model);
        assert_eq!(seen, ALL.len(), "the full run left {seen} result files for {file}");
        assert!(!failed.is_empty(), "the change to {file} broke no test, so the check proves nothing");
        let not_picked: Vec<&String> = failed.iter().filter(|class| !selection.picked.contains_key(*class)).collect();
        if !not_picked.is_empty() {
            wrong.push(format!("{file}: failed but not picked: {not_picked:?}"));
        }

        // The picked tests alone must fail the same way.
        let tests: Vec<_> = index.tests.iter().filter(|t| selection.picked.contains_key(&t.name)).cloned().collect();
        let results = runner::run(&gradle, &model, &tests, &index.tests).unwrap();
        let failed_alone: BTreeSet<String> = results.values().filter(|r| r.failed()).map(|r| r.test_class.clone()).collect();
        let failed_picked: BTreeSet<String> = failed.iter().filter(|c| selection.picked.contains_key(*c)).cloned().collect();
        if failed_alone != failed_picked {
            wrong.push(format!("{file}: alone {failed_alone:?}, in the full run {failed_picked:?}"));
        }
        fixture.write(file, &original);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
