//! `testwise verify`: the picks checked against a full run, with a rerun that tells a miss from a test that flips on its own.

mod common;

use common::Fixture;

#[test]
fn verify_reports_a_test_that_selection_missed_and_fails() {
    let fixture = Fixture::new();
    // A test of the lowest module reads a file of another module by a path made at run time: no class, resource or declared
    // input links the two, so selection cannot see it.
    fixture.write("core/hidden.txt", "standard\n");
    fixture.write(
        "base/src/test/java/sample/base/HiddenFileTest.java",
        "package sample.base;\n\nimport static org.junit.Assert.assertEquals;\n\nimport java.nio.file.Files;\nimport java.nio.file.Path;\nimport org.junit.Test;\n\npublic class HiddenFileTest {\n    @Test\n    public void readsAFileOfAnotherModule() throws Exception {\n        assertEquals(\"standard\", Files.readString(Path.of(String.join(\"/\", \"..\", \"core\", \"hidden.txt\"))).trim());\n    }\n}\n",
    );
    let (text, code) = fixture.testwise(&["test", "--all", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");

    fixture.write("core/hidden.txt", "custom\n");
    let (json, code) = fixture.testwise(&["verify", "--json", "--no-daemon"]);
    assert_eq!(code, 1, "a real miss fails the check:\n{json}");
    let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}:\n{json}"));
    assert_eq!(value["changed_files"], 1, "{json}");
    assert_eq!(value["baseline"], "r1", "compared with the full run before the change: {json}");
    assert_eq!(value["total_classes"], 8, "{json}");
    assert_eq!(value["picked_classes"], 4, "the tests of :core: {json}");
    assert_eq!(value["misses"].as_array().unwrap().len(), 1, "{json}");
    assert_eq!(value["misses"][0]["test"], "sample.base.HiddenFileTest", "{json}");
    assert_eq!((value["misses"][0]["before"].as_str(), value["misses"][0]["now"].as_str()), (Some("passed"), Some("failed")), "{json}");
    assert_eq!(value["flaky"].as_array().unwrap().len(), 0, "{json}");

    let (why, code) = fixture.testwise(&["why", "HiddenFileTest", "--no-daemon"]);
    assert_eq!(code, 0, "{why}");
    assert!(why.contains("was not picked for the change of run r2, but its result changed in the full run: a miss in selection"), "{why}");
}

#[test]
fn a_skipped_test_that_flips_on_its_own_is_flaky_not_a_miss() {
    let fixture = Fixture::new();
    let (text, code) = fixture.testwise(&["verify", "--no-daemon"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.starts_with("There is no change to check"), "{text}");

    // Fails on its second and third run only, whatever the code: the full run of verify and Gradle's retry fail, the rerun passes.
    let counter = std::env::temp_dir().join(format!("testwise-verify-counter-{}", std::process::id()));
    let _ = std::fs::remove_file(&counter);
    let counter_text = counter.to_string_lossy().replace('\\', "/");
    fixture.write(
        "base/src/test/java/sample/base/CounterTest.java",
        &format!("package sample.base;\n\nimport static org.junit.Assert.assertTrue;\n\nimport java.nio.file.Files;\nimport java.nio.file.Path;\nimport org.junit.Test;\n\npublic class CounterTest {{\n    @Test\n    public void failsOnItsSecondAndThirdRun() throws Exception {{\n        Path file = Path.of(\"{counter_text}\");\n        int count = Files.exists(file) ? Integer.parseInt(Files.readString(file).trim()) + 1 : 1;\n        Files.writeString(file, Integer.toString(count));\n        assertTrue(\"run \" + count, count < 2 || count > 3);\n    }}\n}}\n"),
    );
    let (text, code) = fixture.testwise(&["test", "--all", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");

    let banner = "app/src/main/kotlin/sample/app/Banner.kt";
    fixture.write(banner, &format!("{}\n// a comment\n", fixture.read(banner)));
    let (text, code) = fixture.testwise(&["verify", "--no-daemon"]);
    let _ = std::fs::remove_file(&counter);
    assert_eq!(code, 0, "a test that flips on its own is not a miss:\n{text}");
    assert!(text.starts_with("verify: 1 changed file -> 1 of 8 test classes picked; all 8 ran (compared with the full run r1)"), "{text}");
    assert!(text.contains("FLAKY   sample.base.CounterTest   failed in the full run, passed on a rerun of the same code"), "{text}");
    assert!(text.contains("no misses: every test whose result changed was picked"), "{text}");
    assert!(!text.contains("MISS "), "{text}");
}

#[test]
fn a_skipped_class_that_fails_before_and_after_in_another_case_is_a_miss_shown_case_by_case() {
    let fixture = Fixture::new();
    // One case wants the hidden file to say "standard", the other "custom": the class fails before the change and after it,
    // but in another case. Compared by class, nothing changed.
    fixture.write("core/hidden.txt", "standard\n");
    fixture.write(
        "base/src/test/java/sample/base/HiddenFileTest.java",
        "package sample.base;\n\nimport static org.junit.Assert.assertEquals;\n\nimport java.nio.file.Files;\nimport java.nio.file.Path;\nimport org.junit.Test;\n\npublic class HiddenFileTest {\n    static String hidden() throws Exception {\n        return Files.readString(Path.of(String.join(\"/\", \"..\", \"core\", \"hidden.txt\"))).trim();\n    }\n\n    @Test\n    public void wantsStandard() throws Exception {\n        assertEquals(\"standard\", hidden());\n    }\n\n    @Test\n    public void wantsCustom() throws Exception {\n        assertEquals(\"custom\", hidden());\n    }\n}\n",
    );
    let (text, code) = fixture.testwise(&["test", "--all", "--no-daemon"]);
    assert_eq!(code, 1, "one case fails: {text}");

    fixture.write("core/hidden.txt", "custom\n");
    let (text, code) = fixture.testwise(&["verify", "--no-daemon"]);
    assert_eq!(code, 1, "the change of cases is a miss:\n{text}");
    assert!(text.contains("MISS    sample.base.HiddenFileTest   failed in r1, failed now and again on a rerun"), "{text}");
    assert!(text.contains("          wantsCustom: failed -> passed\n          wantsStandard: passed -> failed\n"), "{text}");
    assert!(text.contains("full run: 1 of 8 test classes failed\n"), "{text}");
}
