//! Tests that use reflection or dynamic loading reach classes no class file names, so they are treated as able to reach
//! every class of their own module and of the modules they depend on.

mod common;

use common::Fixture;
use std::collections::BTreeSet;
use testwise::config::ProjectConfig;
use testwise::select::Selector;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_test_that_loads_classes_dynamically_runs_for_any_change_in_its_modules_and_a_plain_test_stays_narrow() {
    let fixture = Fixture::of("dynamic");
    let (model, index) = fixture.build();
    let dynamic: BTreeSet<String> = index.classes.values().filter(|c| !c.info.dynamic_loading.is_empty()).map(|c| c.dotted_name()).collect();
    assert_eq!(dynamic, set(&["app.ByNameTest", "app.ServiceTest"]), "a lambda and a string concatenation load no class by a name");

    let no_inline = BTreeSet::new();
    let config = ProjectConfig::default();
    let selector = Selector::new(&model, &index, &config, &no_inline);
    let select = |path: &str| -> BTreeSet<String> {
        selector.select(&[fixture.path(path)]).picked.into_keys().map(|name| name.rsplit('.').next().unwrap().to_string()).collect()
    };
    let rows: Vec<(&str, BTreeSet<String>, BTreeSet<String>)> = vec![
        ("a class loaded by name", select("lib/src/main/java/lib/Echo.java"), set(&["EchoTest", "ByNameTest", "ServiceTest"])),
        ("a class a service uses", select("lib/src/main/java/lib/Shout.java"), set(&["ShoutTest", "ByNameTest", "ServiceTest"])),
        ("a class a plain test uses", select("lib/src/main/java/lib/Greeter.java"), set(&["GreeterTest", "PlainTest", "ByNameTest", "ServiceTest"])),
        ("a test class of the same module", select("app/src/test/java/app/PlainTest.java"), set(&["PlainTest", "ByNameTest", "ServiceTest"])),
        ("a test class of a module below, which is not on the classpath", select("lib/src/test/java/lib/GreeterTest.java"), set(&["GreeterTest"])),
    ];
    let wrong: Vec<String> = rows.iter().filter(|(_, got, want)| got != want).map(|(what, got, want)| format!("{what}: got {got:?}, wanted {want:?}")).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let reasons = &selector.select(&[fixture.path("lib/src/main/java/lib/Shout.java")]).picked["app.ServiceTest"];
    assert_eq!(reasons[0].text, "uses reflection (ServiceLoader in app.ServiceTest), so it runs for any change in :app, :lib: lib/src/main/java/lib/Shout.java changed");

    // The fingerprint covers the same classes, or the picked test would be served its old pass.
    let shout = index.classes.keys().find(|name| name.ends_with("lib/Shout")).unwrap().clone();
    let service = index.tests.iter().find(|t| t.name == "app.ServiceTest").unwrap();
    let plain = index.tests.iter().find(|t| t.name == "app.PlainTest").unwrap();
    let before = (testwise::fingerprint::Fingerprinter::new(&model, &index, &config, &[]).fingerprint(service), testwise::fingerprint::Fingerprinter::new(&model, &index, &config, &[]).fingerprint(plain));
    let mut changed = testwise::index::DependencyIndex::build(&model, None);
    changed.classes.get_mut(&shout).unwrap().info.hash = "changed".to_string();
    let after = (testwise::fingerprint::Fingerprinter::new(&model, &changed, &config, &[]).fingerprint(service), testwise::fingerprint::Fingerprinter::new(&model, &changed, &config, &[]).fingerprint(plain));
    assert_ne!(before.0, after.0, "a class in the scope of a test that uses ServiceLoader is in its fingerprint");
    assert_eq!(before.1, after.1, "a class a plain test does not reach is not in its fingerprint");
}

#[test]
fn a_broken_class_found_through_service_loader_fails_its_test_and_why_says_so() {
    let fixture = Fixture::of("dynamic");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("6 passed, 0 failed"), "{text}");

    let shout = "lib/src/main/java/lib/Shout.java";
    fixture.write(shout, &fixture.read(shout).replace("+ \"!\"", "+ \"?\""));
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.starts_with("1 changed file -> 3 of 6 test classes picked"), "{text}");
    assert!(text.contains("FAILED  ServiceTest > findsThePluginThroughServiceLoader()"), "the stored pass of the service test is not served:\n{text}");
    assert!(text.contains("FAILED  ShoutTest > shouts()"), "{text}");

    let (why, code) = fixture.testwise(&["why", "ServiceTest", "--no-daemon"]);
    assert_eq!(code, 0, "{why}");
    assert!(why.contains("uses reflection (ServiceLoader in app.ServiceTest), so it runs for any change in :app, :lib"), "{why}");
}
