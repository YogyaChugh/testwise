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
        // ReflectiveTest calls Class.forName, so it may load any class of :core and :base and runs for a change to either.
        ("a main file is followed across modules", select(&["core/src/main/kotlin/sample/core/Pricing.kt"]), set(&["PricingTest", "CartTest", "ReflectiveTest"])),
        ("a Java file in the lowest module", select(&["base/src/main/java/sample/base/Strings.java"]), set(&["StringsTest", "ReflectiveTest"])),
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

    let listed: ProjectConfig = toml::from_str("build-files = [\"notes/plugin.txt\"]").unwrap();
    let selector = Selector::new(&model, &index, &listed, &no_inline);
    let everything_picked = names(selector.select(&[fixture.path("notes/plugin.txt")]).picked.into_keys());
    assert_eq!(everything_picked, everything, "a file listed under build-files is read by the build, so it runs everything");
}

fn toml_edge(file: &str, test: &str) -> ProjectConfig {
    let dir = std::env::temp_dir().join(format!("testwise-edge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("testwise.toml"), format!("[edges]\n\"{file}\" = [\"{test}\"]\n")).unwrap();
    let config = ProjectConfig::load(&dir).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    config
}

#[test]
fn a_file_belongs_to_every_module_that_compiles_it_or_reads_it() {
    let fixture = Fixture::new();
    let (mut model, _) = fixture.build();
    let no_inline = BTreeSet::new();
    let config = ProjectConfig::default();
    let everything = set(&["StringsTest", "PricingTest", "FormatTest", "ReflectiveTest", "DiscountsTest", "CartTest", "BannerTest"]);

    // The lowest module also compiles a folder of a module above it, as a build may compile a folder of another module.
    let shared_folder = fixture.path("core/src/main/kotlin");
    let base = model.modules.iter_mut().find(|m| m.path == ":base").unwrap();
    base.source_sets.iter_mut().find(|s| s.name == "main").unwrap().source_dirs.push(shared_folder);
    // The tests of the top module read a folder of another module (its build file says so). Gradle gives the folder as it was
    // declared, and a file added to it after the model was read is an input too.
    let app_task = &model.module(":app").unwrap().test_tasks[0];
    assert_eq!(app_task.input_roots, vec![fixture.path("core/data")], "the declared folder, as declared");
    assert_eq!(app_task.input_files, vec![fixture.path("core/data/rates.txt")], "the files in it when the model was read");
    std::fs::write(fixture.root.join("core/data/added-later.txt"), "x").unwrap();

    let index = testwise::index::DependencyIndex::build(&model, None);
    let selector = Selector::new(&model, &index, &config, &no_inline);
    let select = |path: &str| names(selector.select(&[fixture.path(path)]).picked.into_keys());

    assert_eq!(select("core/src/main/kotlin/sample/core/Rates.kt"), everything, "a constant in a folder that the lowest module compiles too reaches the lowest module's tests");
    assert_eq!(select("core/data/added-later.txt"), set(&["BannerTest", "CartTest"]), "a file under a declared input folder is an input, whichever module the folder is in");

    // The fingerprint sees the added file too, so a stored pass is not served for it.
    let fingerprinter = testwise::fingerprint::Fingerprinter::new(&model, &index, &config);
    let banner = index.tests.iter().find(|t| t.name.ends_with("BannerTest")).unwrap();
    let with_file = fingerprinter.fingerprint(banner);
    std::fs::remove_file(fixture.root.join("core/data/added-later.txt")).unwrap();
    let without_file = testwise::fingerprint::Fingerprinter::new(&model, &index, &config).fingerprint(banner);
    assert_ne!(with_file, without_file, "a file added to a declared input folder changes the fingerprint");

    // A Gradle property reaches a test through the model read with it: here -Poptional sets a system property of :app's tests.
    let read_with = |property: &str| testwise::gradle::Gradle::new(&fixture.root, &fixture.home, &[property.to_string()]).read_model().unwrap();
    let with_property = testwise::fingerprint::Fingerprinter::new(&read_with("optional"), &index, &config).fingerprint(banner);
    assert_ne!(without_file, with_property, "a property that changes what the tests are given changes the fingerprint");
    // A property the build does not use for the tests gives the same fingerprint, so a stored pass still counts.
    let with_unused = testwise::fingerprint::Fingerprinter::new(&read_with("unused"), &index, &config).fingerprint(banner);
    assert_eq!(without_file, with_unused, "a property that changes nothing the tests are given changes no fingerprint");
}

#[test]
fn the_model_is_the_same_before_and_after_the_build_has_run() {
    // The first request in a fresh checkout reads the model before anything is built. Whatever the build makes later (the jar of
    // a project the tests depend on) must not change what the model says, or the fingerprints of that first run would never
    // match those of any later run, or of another checkout.
    let fixture = Fixture::new();
    let gradle = testwise::gradle::Gradle::new(&fixture.root, &fixture.home, &[]);
    let before = gradle.read_model().expect("the model before the build");
    assert!(gradle.compile().expect("gradle starts").succeeded);
    let after = gradle.read_model().expect("the model after the build");
    let classpath = |model: &testwise::model::ProjectModel, module: &str| model.module(module).unwrap().test_tasks[0].classpath_jars.clone();
    assert_eq!(classpath(&before, ":app"), classpath(&after, ":app"));
    assert!(classpath(&before, ":app").contains(&"core.jar".to_string()), "the jar of a project dependency, built or not");

    // The libraries whose contents go into the fingerprint: the same list before and after, and never a jar the build makes.
    let libraries = |model: &testwise::model::ProjectModel, module: &str| model.module(module).unwrap().test_tasks[0].classpath_files.clone();
    assert_eq!(libraries(&before, ":app"), libraries(&after, ":app"));
    assert!(libraries(&before, ":app").iter().any(|file| file.ends_with(".jar") && file.contains("junit-jupiter-api")), "{:?}", libraries(&before, ":app"));
    assert!(!libraries(&before, ":app").iter().any(|file| file.ends_with("/core.jar") || file.ends_with("/base.jar")), "{:?}", libraries(&before, ":app"));
}

#[test]
fn the_tests_that_read_a_declared_input_can_be_named_and_then_only_they_run_for_it() {
    let fixture = Fixture::new();
    let (model, index) = fixture.build();
    let no_inline = BTreeSet::new();
    let select = |config: &ProjectConfig, path: &str| names(Selector::new(&model, &index, config, &no_inline).select(&[fixture.path(path)]).picked.into_keys());
    // :app's test task declares core/data as an input. Without a word from the project, every test of the task reads it.
    assert_eq!(select(&ProjectConfig::default(), "core/data/rates.txt"), set(&["BannerTest", "CartTest"]));

    fixture.write("testwise.toml", "[inputs]\n\"core/data/rates.txt\" = [\"CartTest\"]\n");
    let listed = ProjectConfig::load(&fixture.root).unwrap();
    assert_eq!(select(&listed, "core/data/rates.txt"), set(&["CartTest"]), "the project says only CartTest reads it");
    fixture.write("core/data/other.txt", "x");
    assert_eq!(select(&listed, "core/data/other.txt"), set(&["BannerTest", "CartTest"]), "a file of the folder nobody named is read by every test");

    // The fingerprints agree: only CartTest's holds the file, so BannerTest keeps its stored pass when it changes.
    let fingerprints = |config: &ProjectConfig| {
        let fingerprinter = testwise::fingerprint::Fingerprinter::new(&model, &index, config);
        let of = |name: &str| fingerprinter.fingerprint(index.tests.iter().find(|t| t.name.ends_with(name)).unwrap());
        (of("BannerTest"), of("CartTest"))
    };
    let (banner, cart) = fingerprints(&listed);
    let (plain_banner, plain_cart) = fingerprints(&ProjectConfig::default());
    fixture.write("core/data/rates.txt", "changed\n");
    let (banner_after, cart_after) = fingerprints(&listed);
    assert_eq!(banner, banner_after, "BannerTest does not read rates.txt, says testwise.toml");
    assert_ne!(cart, cart_after);
    let (plain_banner_after, plain_cart_after) = fingerprints(&ProjectConfig::default());
    assert_ne!(plain_banner, plain_banner_after, "without [inputs], every test of the task holds every input");
    assert_ne!(plain_cart, plain_cart_after);
}
