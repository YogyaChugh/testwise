//! Runs chosen test classes through Gradle and reads back what each one did.

use crate::gradle::{tail, Gradle};
use crate::index::TestClass;
use crate::junit;
use crate::model::ProjectModel;
use crate::results::{CaseResult, CaseStatus, ClassResult};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::SystemTime;

/// Runs `tests` once. A class with no result file gets a failed result that says so, never a silent pass. `every` is every
/// test class of the build: a task all of whose classes are to run runs as Gradle would run it, with no filter.
pub fn run(gradle: &Gradle, model: &ProjectModel, tests: &[TestClass], every: &[TestClass]) -> Result<BTreeMap<String, ClassResult>, String> {
    if tests.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut by_task: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for test in tests {
        by_task.entry(test.task.clone()).or_default().push(test.name.clone());
    }
    by_task.values_mut().for_each(|classes| {
        classes.sort();
        classes.dedup();
    });
    let whole = whole_tasks(&by_task, every);
    let started = SystemTime::now();
    let outcome = gradle.run_tests(&by_task, &whole)?;
    let mut results = BTreeMap::new();
    for (task_path, classes) in &by_task {
        let task = model.modules.iter().flat_map(|m| &m.test_tasks).find(|t| &t.path == task_path);
        let found = task.map(|t| junit::read_directory(Path::new(&t.results_dir), Some(started))).unwrap_or_default();
        // With filters, a class all of whose tests are filtered out leaves no result file. That is told from a crash only by
        // Gradle saying that the task ran and did not fail; anything less is no result, and a failure.
        let filtered = task.is_some_and(|t| t.filters_tests()) && task_ran_and_passed(&outcome.output, task_path);
        for class in classes {
            let result = match found.get(class) {
                Some(result) => result.clone(),
                None if filtered => filtered_out(class),
                None => no_result(class, &outcome.output),
            };
            results.insert(class.clone(), result);
        }
    }
    Ok(results)
}

/// The tasks of which every test class is to run. They need no filter: one plain run of the task, as Gradle would make it,
/// gives every result, and a filter of a thousand classes is work Gradle would otherwise not do.
fn whole_tasks(by_task: &BTreeMap<String, Vec<String>>, every: &[TestClass]) -> BTreeSet<String> {
    let mut all: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for test in every {
        all.entry(test.task.as_str()).or_default().insert(test.name.as_str());
    }
    by_task
        .iter()
        .filter(|(task, classes)| all.get(task.as_str()).is_some_and(|known| !known.is_empty() && known.iter().all(|name| classes.binary_search(&name.to_string()).is_ok())))
        .map(|(task, _)| task.clone())
        .collect()
}

/// True when Gradle's output shows the task running and not failing.
fn task_ran_and_passed(output: &str, task_path: &str) -> bool {
    let ran = format!("> Task {task_path}");
    let mut seen = false;
    for line in output.lines().map(str::trim) {
        if line == ran {
            seen = true;
        } else if line.starts_with(&ran) && line[ran.len()..].trim() == "FAILED" {
            return false;
        }
    }
    seen && !output.contains(&format!("Execution failed for task '{task_path}'"))
}

fn filtered_out(test_class: &str) -> ClassResult {
    let case = CaseResult {
        name: "(no test of this class runs under the task's filters)".to_string(),
        status: CaseStatus::Skipped,
        time_ms: 0,
        message: Some("Gradle ran the task and it passed, but no test of this class ran: the task's filters (tags, categories, groups or name patterns) leave them all out.".to_string()),
        stack: None,
        output: String::new(),
    };
    ClassResult { test_class: test_class.to_string(), cases: vec![case], flaky_cases: Vec::new() }
}

fn no_result(test_class: &str, gradle_output: &str) -> ClassResult {
    let failure = CaseResult {
        name: "(no result)".to_string(),
        status: CaseStatus::Failed,
        time_ms: 0,
        message: Some("Gradle wrote no result for this class. It may not have started, or the test JVM may have crashed.".to_string()),
        stack: Some(tail(gradle_output, 12)),
        output: String::new(),
    };
    ClassResult { test_class: test_class.to_string(), cases: vec![failure], flaky_cases: Vec::new() }
}

/// Runs the classes, then runs the failed ones once more. A class that passes the second time is flaky, not passed.
pub fn run_with_retry(gradle: &Gradle, model: &ProjectModel, tests: &[TestClass], every: &[TestClass]) -> Result<BTreeMap<String, ClassResult>, String> {
    let mut results = run(gradle, model, tests, every)?;
    let failed: Vec<TestClass> = tests.iter().filter(|t| results[&t.name].failed()).cloned().collect();
    if failed.is_empty() {
        return Ok(results);
    }
    let second = run(gradle, model, &failed, every)?;
    for test in &failed {
        let before = results[&test.name].clone();
        let mut after = second[&test.name].clone();
        if !after.failed() {
            let mut names: Vec<String> = before.cases.iter().filter(|c| c.status == CaseStatus::Failed).map(|c| c.name.clone()).collect();
            if names.is_empty() {
                names.push("(whole class)".to_string());
            }
            after.flaky_cases = names;
        }
        results.insert(test.name.clone(), after);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test(name: &str, task: &str) -> TestClass {
        TestClass { name: name.into(), module: ":m".into(), task: task.into() }
    }

    #[test]
    fn a_task_counts_as_passed_only_when_gradle_says_it_ran_and_did_not_fail() {
        assert!(task_ran_and_passed("> Task :lib:compileJava UP-TO-DATE\n> Task :lib:test\n\nBUILD SUCCESSFUL in 3s\n", ":lib:test"));
        assert!(!task_ran_and_passed("> Task :lib:test\n> Task :lib:test FAILED\n", ":lib:test"));
        assert!(!task_ran_and_passed("> Task :lib:test FAILED\n", ":lib:test"));
        assert!(!task_ran_and_passed("FAILURE: Build failed with an exception.\n* What went wrong:\nA problem occurred configuring project ':lib'.\n", ":lib:test"), "never ran");
        assert!(!task_ran_and_passed("> Task :lib:test\nExecution failed for task ':lib:test'.\n", ":lib:test"));
        assert!(!task_ran_and_passed("> Task :lib:testFixtures\n", ":lib:test"), "another task");
    }

    #[test]
    fn a_task_runs_whole_only_when_every_one_of_its_classes_is_to_run() {
        let every = vec![test("a.A", ":m:test"), test("a.B", ":m:test"), test("a.S", ":m:slowTest")];
        let by_task = BTreeMap::from([(":m:test".to_string(), vec!["a.A".to_string()]), (":m:slowTest".to_string(), vec!["a.S".to_string()])]);
        assert_eq!(whole_tasks(&by_task, &every), BTreeSet::from([":m:slowTest".to_string()]));
        let both = BTreeMap::from([(":m:test".to_string(), vec!["a.A".to_string(), "a.B".to_string()])]);
        assert_eq!(whole_tasks(&both, &every), BTreeSet::from([":m:test".to_string()]));
        assert!(whole_tasks(&both, &[]).is_empty(), "a task testwise knows no classes of is never run whole");
    }
}
