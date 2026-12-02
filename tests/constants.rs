//! Values other classes copy into their own bytecode: constants (Kotlin `const val`, Java `static final`) and inline
//! functions. The classes that copied one do not name the class it came from, so a change to it is found through the
//! classes compiled again with the new value.

mod common;

use common::{failing, Fixture};
use std::collections::BTreeSet;
use testwise::config::ProjectConfig;
use testwise::select::Selector;

fn short(names: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    names.into_iter().map(|name| name.rsplit('.').next().unwrap().to_string()).collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

const ALL: [&str; 5] = ["BoxTest", "DoublerTest", "GreetingTest", "PlainTest", "QuotaTest"];

#[test]
fn without_a_record_of_the_last_build_a_constant_picks_its_module_and_above_and_a_comment_is_not_a_declaration() {
    let fixture = Fixture::of("constants");
    let (model, index) = fixture.build();
    let config = ProjectConfig::default();
    let no_inline = BTreeSet::new();
    let selector = Selector::new(&model, &index, &config, &no_inline);

    // "// Kept plain, not inline" above `fun greeting()` is a comment, not an inline function.
    let greeting = selector.select(&[fixture.path("lib/src/main/kotlin/fixture/lib/Greeting.kt")]);
    assert_eq!(short(greeting.picked.into_keys()), set(&["GreetingTest"]));

    // With nothing to compare the bytecode with, which classes copied MAX cannot be told: every test of :lib and above.
    let limits = selector.select(&[fixture.path("lib/src/main/kotlin/fixture/lib/Limits.kt")]);
    let reasons: Vec<String> = limits.picked.values().flatten().map(|r| r.text.clone()).collect();
    assert_eq!(short(limits.picked.into_keys()), set(&ALL));
    assert!(reasons.iter().any(|r| r.contains("declares Limits.MAX, which other classes copy")), "the reason names the constant: {reasons:?}");
}

#[test]
fn a_changed_constant_or_inline_function_picks_only_the_tests_of_the_classes_that_copied_it() {
    let fixture = Fixture::of("constants");
    let (text, code) = fixture.testwise(&["test", "--all", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    let gradle = testwise::gradle::Gradle::new(&fixture.root, &fixture.home, &[]);
    let model = gradle.read_model().unwrap();

    let changes: [(&str, &str, &str, &[&str]); 4] = [
        ("lib/src/main/kotlin/fixture/lib/Limits.kt", "MAX = 5", "MAX = 6", &["QuotaTest"]),
        ("lib/src/main/java/fixture/lib/Sizes.java", "SMALL = 2", "SMALL = 3", &["BoxTest"]),
        ("lib/src/main/kotlin/fixture/lib/Math.kt", "x * 2", "x * 3", &["DoublerTest"]),
        ("lib/src/main/kotlin/fixture/lib/Greeting.kt", "\"hello\"", "\"hi\"", &["GreetingTest"]),
    ];
    let mut wrong = Vec::new();
    for (file, find, replace, expected) in changes {
        let original = fixture.read(file);
        assert!(original.contains(find), "{file} does not contain '{find}'");
        fixture.write(file, &original.replacen(find, replace, 1));

        let (json, code) = fixture.testwise(&["affected", "--json", "--no-daemon"]);
        assert_eq!(code, 0, "{json}");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}:\n{json}"));
        let picked = short(value["picked"].as_array().unwrap().iter().map(|t| t["test"].as_str().unwrap().to_string()));
        if picked != set(expected) {
            wrong.push(format!("{file}: picked {picked:?}, expected {expected:?}\n{json}"));
        }
        // Every test whose result the change breaks is picked: run them all with plain Gradle and look.
        gradle.run_all_tests().unwrap();
        let (failed, seen) = failing(&model);
        assert_eq!(seen, ALL.len(), "every test ran for {file}");
        let failed = short(failed);
        assert!(!failed.is_empty(), "the change to {file} broke no test, so the check proves nothing");
        if !failed.is_subset(&picked) {
            wrong.push(format!("{file}: failed {failed:?} but picked {picked:?}"));
        }
        fixture.write(file, &original);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // The reason says which class was compiled again.
    let limits = "lib/src/main/kotlin/fixture/lib/Limits.kt";
    fixture.write(limits, &fixture.read(limits).replace("MAX = 5", "MAX = 7"));
    let (why, code) = {
        let (text, code) = fixture.testwise(&["affected", "--no-daemon"]);
        assert_eq!(code, 0, "{text}");
        fixture.testwise(&["why", "QuotaTest", "--no-daemon"])
    };
    assert_eq!(code, 0, "{why}");
    assert!(why.contains("fixture.app.Quota was compiled again with new bytecode: fixture.app.QuotaTest -> fixture.app.Quota"), "{why}");
}
