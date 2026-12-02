//! Heavy tests that a tag filter leaves out unless the build is given a property. The property is not part of every
//! fingerprint: only the classes whose tags the filter touches run again when it is given or taken away.

mod common;

use common::Fixture;

fn run(fixture: &Fixture, args: &[&str]) -> serde_json::Value {
    let mut all = vec!["test", "--json", "--no-daemon"];
    all.extend(args);
    let (json, code) = fixture.testwise(&all);
    assert_eq!(code, 0, "{json}");
    serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}:\n{json}"))
}

#[test]
fn a_property_that_only_lets_heavy_tests_run_reruns_only_the_classes_with_the_tag() {
    let fixture = Fixture::of("tagged");
    // Without -Pheavy: SoakTest (marked @Slow, which carries @Tag("heavy")) has no test that runs, which is not a failure.
    let first = run(&fixture, &[]);
    assert_eq!((first["ran_classes"].as_u64(), first["passed_tests"].as_u64(), first["failed_tests"].as_u64()), (Some(3), Some(2), Some(0)), "{first}");

    // With it: the two classes that have the tag run, LightTest keeps its stored pass.
    let heavy = run(&fixture, &["-Pheavy"]);
    assert_eq!((heavy["picked_classes"].as_u64(), heavy["ran_classes"].as_u64()), (Some(2), Some(2)), "{heavy}");
    assert_eq!((heavy["passed_tests"].as_u64(), heavy["failed_tests"].as_u64()), (Some(3), Some(0)), "MixedTest's heavy case and SoakTest ran: {heavy}");

    // Without it again: every answer of the first run still stands.
    let again = run(&fixture, &[]);
    assert_eq!(again["ran_classes"].as_u64(), Some(0), "{again}");
}
