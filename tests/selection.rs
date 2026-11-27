//! Selection on the sample project: each row of the design's table, checked against real compiled classes.

mod common;

use common::Fixture;
use std::collections::BTreeSet;
use testwise::config::ProjectConfig;
use testwise::select::Selector;

fn names(picked: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    picked.into_iter().map(|name| name.rsplit('.').next().unwrap().to_string()).collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn every_row_of_the_selection_table() {
    let fixture = Fixture::new();
    let (model, index) = fixture.build();
    let no_inline = BTreeSet::new();
    let config = ProjectConfig::default();
    let selector = Selector::new(&model, &index, &config, &no_inline);
    let select = |paths: &[&str]| -> BTreeSet<String> {
        let files: Vec<String> = paths.iter().map(|p| fixture.path(p)).collect();
        names(selector.select(&files).picked.into_keys())
    };

    let everything = set(&["StringsTest", "PricingTest", "FormatTest", "ReflectiveTest", "DiscountsTest", "CartTest", "BannerTest"]);
    let above_base = set(&["PricingTest", "FormatTest", "ReflectiveTest", "DiscountsTest", "CartTest", "BannerTest"]);
    let core_tests = set(&["PricingTest", "FormatTest", "ReflectiveTest", "DiscountsTest"]);

    assert_eq!(names(index.tests.iter().map(|t| t.name.clone())), everything, "the tests found in the classes");

    let rows: Vec<(&str, BTreeSet<String>, BTreeSet<String>)> = vec![
        ("a main file reaches only the tests that use it", select(&["app/src/main/kotlin/sample/app/Banner.kt"]), set(&["BannerTest"])),
        ("a main file is followed across modules", select(&["core/src/main/kotlin/sample/core/Pricing.kt"]), set(&["PricingTest", "CartTest"])),
        ("a Java file in the lowest module", select(&["base/src/main/java/sample/base/Strings.java"]), set(&["StringsTest"])),
        ("a test source file picks that test", select(&["app/src/test/kotlin/sample/app/BannerTest.kt"]), set(&["BannerTest"])),
        ("a constant in a test helper runs the tests of its module", select(&["core/src/test/kotlin/sample/core/TestData.kt"]), core_tests.clone()),
        ("a Kotlin const val runs every test above it", select(&["core/src/main/kotlin/sample/core/Rates.kt"]), above_base.clone()),
        ("a Java constant runs every test above it and its own", select(&["base/src/main/java/sample/base/Limits.java"]), everything.clone()),
        ("an inline function runs every test above it", select(&["core/src/main/kotlin/sample/core/Format.kt"]), above_base.clone()),
        ("a class named in a string is a reference", select(&["core/src/main/kotlin/sample/core/Plugin.kt"]), set(&["ReflectiveTest"])),
        ("a resource runs the module's tests and those above", select(&["core/src/main/resources/sample/core/discounts.properties"]), above_base.clone()),
        ("a build file runs everything", select(&["core/build.gradle.kts"]), everything.clone()),
        ("gradle.properties runs everything", select(&["gradle.properties"]), everything.clone()),
        ("a file outside every module runs everything", names(selector.select(&["/somewhere/else/notes.txt".to_string()]).picked.into_keys()), everything.clone()),
        ("a new source file with no class falls back to its module", select(&["core/src/main/kotlin/sample/core/BrandNew.kt"]), above_base.clone()),
        ("another file in a module runs that module's tests", select(&["app/README.md"]), set(&["BannerTest", "CartTest"])),
    ];
    let wrong: Vec<String> = rows.iter().filter(|(_, got, want)| got != want).map(|(what, got, want)| format!("{what}: got {got:?}, wanted {want:?}")).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let chain = selector.select(&[fixture.path("core/src/main/kotlin/sample/core/Pricing.kt")]);
    let reason = &chain.picked["sample.app.CartTest"][0];
    assert_eq!(reason.chain, vec!["sample.app.CartTest", "sample.app.Cart", "sample.core.Pricing"], "the reason names the chain of classes");

    let with_edge: ProjectConfig = toml_edge("notes/plugin.txt", "BannerTest");
    let selector = Selector::new(&model, &index, &with_edge, &no_inline);
    let edge = names(selector.select(&[fixture.path("notes/plugin.txt")]).picked.into_keys());
    assert_eq!(edge, set(&["BannerTest"]), "an edge in testwise.toml picks the named test");
}

fn toml_edge(file: &str, test: &str) -> ProjectConfig {
    let dir = std::env::temp_dir().join(format!("testwise-edge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("testwise.toml"), format!("[edges]\n\"{file}\" = [\"{test}\"]\n")).unwrap();
    let config = ProjectConfig::load(&dir).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    config
}
