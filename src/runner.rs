//! Runs chosen test classes through Gradle and reads back what each one did.

use crate::gradle::{tail, Gradle};
use crate::index::TestClass;
use crate::junit;
use crate::model::ProjectModel;
use crate::results::{CaseResult, CaseStatus, ClassResult};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

/// Runs `tests` once. A class with no result file gets a failed result that says so, never a silent pass.
pub fn run(gradle: &Gradle, model: &ProjectModel, tests: &[TestClass]) -> Result<BTreeMap<String, ClassResult>, String> {
    if tests.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut by_task: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for test in tests {
        by_task.entry(test.task.clone()).or_default().push(test.name.clone());
    }
    by_task.values_mut().for_each(|classes| classes.sort());
    let started = SystemTime::now();
    let outcome = gradle.run_tests(&by_task)?;
    let mut results = BTreeMap::new();
    for (task_path, classes) in &by_task {
        let task = model.modules.iter().flat_map(|m| &m.test_tasks).find(|t| &t.path == task_path);
        let found = task.map(|t| junit::read_directory(Path::new(&t.results_dir), Some(started))).unwrap_or_default();
        for class in classes {
            results.insert(class.clone(), found.get(class).cloned().unwrap_or_else(|| no_result(class, &outcome.output)));
        }
    }
    Ok(results)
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
pub fn run_with_retry(gradle: &Gradle, model: &ProjectModel, tests: &[TestClass]) -> Result<BTreeMap<String, ClassResult>, String> {
    let mut results = run(gradle, model, tests)?;
    let failed: Vec<TestClass> = tests.iter().filter(|t| results[&t.name].failed()).cloned().collect();
    if failed.is_empty() {
        return Ok(results);
    }
    let second = run(gradle, model, &failed)?;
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
