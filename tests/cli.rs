//! The commands, driven through the real `testwise` program on copies of the sample project.

mod common;

use common::Fixture;
use std::process::Command;

fn count_after(text: &str, marker: &str) -> usize {
    let start = text.find(marker).unwrap_or_else(|| panic!("'{marker}' not in:\n{text}")) + marker.len();
    text[start..].trim_start().split_whitespace().next().unwrap().parse().unwrap_or_else(|_| panic!("no number after '{marker}' in:\n{text}"))
}

#[test]
fn a_second_copy_of_the_same_code_is_answered_from_the_store() {
    let first = Fixture::new();
    let (text, code) = first.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("first run in this folder -> 7 of 7 test classes picked (0 skipped as unaffected, 0 served from the store)"), "{text}");
    assert!(text.contains("10 passed, 0 failed, 0 flaky"), "{text}");

    let second = first.second_copy();
    let (text, code) = second.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("7 served from the store"), "{text}");
    assert!(text.contains("ran 0 test classes"), "{text}");
    assert!(text.contains("10 passed"), "{text}");
}

#[test]
fn a_broken_change_fails_and_stays_failed_until_fixed() {
    let fixture = Fixture::new();
    let (_, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0);

    let pricing = "core/src/main/kotlin/sample/core/Pricing.kt";
    let original = fixture.read(pricing);
    fixture.write(pricing, &original.replace("cents * quantity", "cents * quantity * 2"));
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.starts_with("1 changed file -> 3 of 7 test classes picked (4 skipped as unaffected"), "{text}");
    assert!(text.contains("FAILED  PricingTest > totalMultipliesByQuantity()"), "{text}");
    assert!(text.contains("expected: <900> but was: <1800>"), "{text}");
    assert!(text.contains("more: testwise show "), "{text}");
    let run = text.split("(run ").nth(1).unwrap().split(',').next().unwrap().to_string();
    assert!(text.lines().count() <= 15, "the first answer stays short:\n{text}");

    let (why, code) = fixture.testwise(&["why", "PricingTest", "--no-daemon"]);
    assert_eq!(code, 0, "{why}");
    assert!(why.contains("Pricing.kt is reached: sample.core.PricingTest -> sample.core.Pricing"), "{why}");

    // Nothing changed since the failed run. It must not turn green.
    let (again, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 1, "a red run followed by no edit must stay red:\n{again}");
    assert!(again.contains("FAILED  PricingTest"), "{again}");

    // Drill down without running anything.
    let (shown, code) = fixture.testwise(&["show", &run, "t1", "--no-daemon"]);
    assert_eq!(code, 0, "{shown}");
    assert!(shown.contains("CartTest"), "{shown}");
    let (log, code) = fixture.testwise(&["log", &run, "t1", "--grep", "nothing-matches-this", "--no-daemon"]);
    assert_eq!((log.as_str(), code), ("no output\n", 0));

    fixture.write(pricing, &original);
    let (fixed, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{fixed}");
    assert!(fixed.contains("0 failed"), "{fixed}");
}

#[test]
fn affected_shows_the_picks_and_runs_nothing() {
    let fixture = Fixture::new();
    fixture.testwise(&["test", "--no-daemon"]);
    fixture.write("app/src/main/kotlin/sample/app/Banner.kt", &format!("{}\n// a comment\n", fixture.read("app/src/main/kotlin/sample/app/Banner.kt")));
    let (text, code) = fixture.testwise(&["affected", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("1 of 7 test classes would be picked"), "{text}");
    assert!(text.contains("BannerTest"), "{text}");
    assert!(text.contains("Banner.kt is reached: sample.app.BannerTest -> sample.app.BannerTest$TheText -> sample.app.Banner"), "a nested class is on the way from its outer class: {text}");
    let (json, _) = fixture.testwise(&["affected", "--no-daemon", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["picked"][0]["test"], "sample.app.BannerTest");
}

#[test]
fn explicit_paths_and_git_refs_name_the_changes() {
    let fixture = Fixture::new();
    fixture.testwise(&["test", "--no-daemon"]);
    let (text, _) = fixture.testwise(&["affected", "--no-daemon", "app/src/main/kotlin/sample/app/Banner.kt"]);
    assert!(text.contains("1 of 7 test classes would be picked") || text.contains("1 of 7"), "{text}");

    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(&fixture.root)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    fixture.write(".gitignore", "build/\n.gradle/\n.kotlin/\n");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "start"]);
    fixture.write("base/src/main/java/sample/base/Strings.java", &format!("{}\n// changed\n", fixture.read("base/src/main/java/sample/base/Strings.java")));
    let (text, code) = fixture.testwise(&["affected", "--no-daemon", "--since", "HEAD"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("1 changed file -> 2 of 7 test classes would be picked"), "{text}");
    assert!(text.contains("StringsTest") && text.contains("ReflectiveTest"), "{text}");
}

#[test]
fn a_project_that_does_not_compile_is_never_reported_as_passing() {
    let fixture = Fixture::new();
    fixture.testwise(&["test", "--no-daemon"]);
    fixture.write("app/src/main/kotlin/sample/app/Banner.kt", "package sample.app\n\nobject Banner { fun text(): String = 42 }\n");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.starts_with("The project does not compile, so no tests ran."), "{text}");
    assert!(text.contains("Banner.kt"), "{text}");
    assert!(!text.contains("ran ") && !text.contains("0 failed"), "{text}");
}

#[test]
fn a_test_that_passes_only_on_retry_is_flaky_not_passed() {
    let fixture = Fixture::new();
    let marker = std::env::temp_dir().join(format!("testwise-flaky-marker-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let marker_text = marker.to_string_lossy().replace('\\', "/");
    fixture.write(
        "app/src/test/kotlin/sample/app/FlakyTest.kt",
        &format!(
            "package sample.app\n\nimport org.junit.jupiter.api.Test\n\nclass FlakyTest {{\n    @Test\n    fun failsOnlyTheFirstTime() {{\n        val marker = java.io.File(\"{marker_text}\")\n        if (!marker.exists()) {{\n            marker.createNewFile()\n            error(\"first attempt\")\n        }}\n    }}\n}}\n"
        ),
    );
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    let _ = std::fs::remove_file(&marker);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("0 failed, 1 flaky"), "{text}");
    assert!(text.contains("FLAKY   FlakyTest > failsOnlyTheFirstTime()   passed on retry"), "{text}");
    let (flaky, _) = fixture.testwise(&["flaky", "--no-daemon"]);
    assert!(flaky.contains("FlakyTest > failsOnlyTheFirstTime()   1x"), "{flaky}");
}

/// A test of the lowest module that reads a file of another module by a path made at run time, a link that no class file
/// and no declared input shows. The file is `core/hidden.txt`.
fn add_hidden_file_link(fixture: &Fixture) {
    fixture.write("core/hidden.txt", "standard\n");
    fixture.write(
        "base/src/test/java/sample/base/HiddenFileTest.java",
        "package sample.base;\n\nimport static org.junit.Assert.assertEquals;\n\nimport java.nio.file.Files;\nimport java.nio.file.Path;\nimport org.junit.Test;\n\npublic class HiddenFileTest {\n    @Test\n    public void readsAFileOfAnotherModule() throws Exception {\n        Path file = Path.of(String.join(\"/\", \"..\", \"core\", \"hidden.txt\"));\n        assertEquals(\"standard\", Files.readString(file).trim());\n    }\n}\n",
    );
}

#[test]
fn the_full_run_catches_a_test_that_selection_cannot_see() {
    let fixture = Fixture::new();
    add_hidden_file_link(&fixture);
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");

    fixture.write("core/hidden.txt", "custom\n");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "selection cannot see the link, so the ordinary run skips the test (this is the known limit):\n{text}");
    assert!(text.contains("skipped as unaffected"), "{text}");

    let (text, code) = fixture.testwise(&["test", "--all", "--no-daemon"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("SELECTION MISS  sample.base.HiddenFileTest"), "{text}");
    assert!(count_after(&text, "ran ") >= 8, "{text}");
}

#[test]
fn a_toml_edge_makes_the_hidden_link_visible() {
    let fixture = Fixture::new();
    add_hidden_file_link(&fixture);
    fixture.write("testwise.toml", "[edges]\n\"core/hidden.txt\" = [\"HiddenFileTest\"]\n");
    fixture.testwise(&["test", "--no-daemon"]);
    fixture.write("core/hidden.txt", "custom\n");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("FAILED  HiddenFileTest"), "{text}");
}

#[test]
fn a_folder_without_a_gradle_project_gets_a_plain_message() {
    let folder = std::env::temp_dir().join(format!("testwise-empty-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_testwise"))
        .args(["test", "--no-daemon"])
        .current_dir(&folder)
        .env("TESTWISE_HOME", folder.join("home"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let _ = std::fs::remove_dir_all(&folder);
    assert!(text.starts_with("No Gradle project found"), "{text}");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_gradle_property_reaches_gradle_and_optional_tests_run_only_when_asked() {
    let fixture = Fixture::new();
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("10 passed"), "the optional test is skipped by default:\n{text}");

    let (text, code) = fixture.testwise(&["test", "-Poptional", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    // The property sets a system property of :app's tests only: their two classes run again, CartTest's optional case
    // with them, and the five other classes keep the answers of the run without it.
    assert!(text.contains("2 of 7 test classes picked") && text.contains("ran 2 test classes"), "-Poptional reached the build:\n{text}");
    assert!(text.contains("3 passed, 0 failed"), "the optional case ran and passed:\n{text}");

    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("0 of 7 test classes picked") && text.contains("ran 0 test classes"), "the answers of the first run are still in the store, so nothing is picked:
{text}");
}

#[test]
fn a_run_of_every_class_does_not_put_them_on_the_command_line() {
    // A build with hundreds of test classes would overflow the command line of a batch file on Windows, so the classes to run
    // go to Gradle in a file that the init script reads.
    let fixture = Fixture::new();
    let (json, code) = fixture.testwise(&["test", "--all", "--no-daemon", "--json"]);
    assert_eq!(code, 0, "{json}");
    // The answer says how long each step took, so the cost of testwise's own work can be told from Gradle's.
    let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}:\n{json}"));
    let steps: Vec<&str> = value["timings"].as_array().unwrap().iter().map(|step| step["step"].as_str().unwrap()).collect();
    assert_eq!(steps, vec!["files", "model", "compile", "index", "select", "fingerprint", "store", "gradle", "results", "record"], "{json}");
    let total: u64 = value["timings"].as_array().unwrap().iter().map(|step| step["ms"].as_u64().unwrap()).sum();
    assert!(total <= value["duration_ms"].as_u64().unwrap(), "the steps fit in the run: {json}");
    let selection_file = std::fs::read_dir(fixture.home.dir.join("projects")).unwrap().flatten().next().unwrap().path().join("selection.txt");
    let selection = std::fs::read_to_string(&selection_file).unwrap();
    assert_eq!(selection, "", "every class of every task runs, so each task runs as Gradle runs it, with no filter");
    assert_eq!(value["ran_classes"], 7, "{json}");

    // One test class of :core changes: it runs, with the test of :core that uses reflection, both named in the file.
    let test = "core/src/test/kotlin/sample/core/DiscountsTest.kt";
    fixture.write(test, &fixture.read(test).replace("class DiscountsTest {", "class DiscountsTest {\n    @Test\n    fun alsoRuns() {\n    }\n"));
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("ran 2 test classes"), "{text}");
    let selection = std::fs::read_to_string(&selection_file).unwrap();
    assert_eq!(selection, ":core:test\tsample.core.DiscountsTest\n:core:test\tsample.core.ReflectiveTest\n", "the classes went to Gradle in a file:\n{selection}");
}

#[test]
fn a_test_task_with_a_source_set_of_its_own_is_compiled_and_found_on_the_first_run() {
    // Gradle's testClasses builds only the source set named test; the classes of another test task would be missing from the
    // first answer, so none of them would be picked or run.
    let fixture = Fixture::of("extra-set");
    let (text, code) = fixture.testwise(&["affected", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("3 of 3 test classes would be picked"), "{text}");
    assert!(text.contains("GreeterSlowTest"), "{text}");
}
