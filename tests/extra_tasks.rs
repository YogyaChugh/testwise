//! A second test task with a source set of its own (`extraTest`): a change in it, in the main code both tasks test, or in the
//! ordinary tests picks the right classes of the right task, and testwise runs and reads that task's results.

mod common;

use common::{failing, Fixture};
use std::collections::BTreeSet;
use std::process::Command;

fn short(names: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    names.into_iter().map(|name| name.rsplit('.').next().unwrap().to_string()).collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Runs both test tasks with plain Gradle, no testwise in between: the judge of what a change breaks.
fn plain_run_of_both_tasks(fixture: &Fixture) {
    let wrapper = fixture.root.join(if cfg!(windows) { "gradlew.bat" } else { "gradlew" });
    // A failing test fails the build; the result files are what counts.
    Command::new(wrapper).args(["test", "extraTest", "--rerun", "--continue", "--console=plain"]).current_dir(&fixture.root).output().expect("run gradle");
}

#[test]
fn a_change_picks_and_runs_the_right_classes_of_a_second_test_task() {
    let fixture = Fixture::of("extra-set");
    let (text, code) = fixture.testwise(&["test", "--all", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("ran 3 test classes"), "both tasks ran: {text}");
    let model = testwise::gradle::Gradle::new(&fixture.root, &fixture.home, &[]).read_model().unwrap();
    let tasks: Vec<&str> = model.modules.iter().flat_map(|m| &m.test_tasks).map(|t| t.path.as_str()).collect();
    assert_eq!(tasks, vec![":lib:extraTest", ":lib:test"]);

    let changes: [(&str, &str, &str, &[&str]); 4] = [
        ("lib/src/main/java/extra/Greeter.java", "\"Hello, \"", "\"Hi, \"", &["GreeterTest", "GreeterSlowTest"]),
        ("lib/src/main/java/extra/Farewell.java", "\"Bye, \"", "\"Ciao, \"", &["FarewellSlowTest"]),
        ("lib/src/extraTest/java/extra/GreeterSlowTest.java", "\"Hello, world\"", "\"Hello, World\"", &["GreeterSlowTest"]),
        ("lib/src/test/java/extra/GreeterTest.java", "\"Hello, Ann\"", "\"Hello, Bob\"", &["GreeterTest"]),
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
            wrong.push(format!("{file}: picked {picked:?}, expected {expected:?}"));
        }
        plain_run_of_both_tasks(&fixture);
        let (failed, seen) = failing(&model);
        assert_eq!(seen, 3, "both tasks left their results for {file}");
        let failed = short(failed);
        assert!(!failed.is_empty(), "the change to {file} broke no test, so the check proves nothing");
        if !failed.is_subset(&picked) {
            wrong.push(format!("{file}: failed {failed:?} but picked {picked:?}"));
        }
        fixture.write(file, &original);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // testwise runs the second task itself and reads its results: a break in the main code fails the classes of both tasks.
    let greeter = "lib/src/main/java/extra/Greeter.java";
    fixture.write(greeter, &fixture.read(greeter).replace("\"Hello, \"", "\"Hi, \""));
    let (json, code) = fixture.testwise(&["test", "--json", "--no-daemon"]);
    assert_eq!(code, 1, "{json}");
    let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}:\n{json}"));
    assert_eq!(value["ran_classes"], 2, "{json}");
    assert_eq!(value["failed_tests"], 2, "{json}");
    assert!(json.contains("GreeterSlowTest") && json.contains("greetsTheWholeWorld"), "{json}");
}
