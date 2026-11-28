//! The short answers: the numbers of a run and the text that goes with them.

use crate::results::{CaseStatus, RunRecord};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize)]
pub struct FailureLine {
    pub id: String,
    pub test: String,
    pub message: Option<String>,
}

/// The short answer to `testwise test`.
#[derive(Clone, Debug, Serialize)]
pub struct TestSummary {
    pub run: String,
    pub changed_files: Option<usize>,
    pub total_classes: usize,
    pub picked_classes: usize,
    pub skipped_classes: usize,
    pub served_from_store: usize,
    pub ran_classes: usize,
    pub passed_tests: usize,
    pub failed_tests: usize,
    pub flaky_tests: usize,
    pub duration_ms: u64,
    pub failures: Vec<FailureLine>,
    pub flaky: Vec<FailureLine>,
    pub missed_by_selection: Vec<String>,
    pub problem: Option<String>,
    pub full: bool,
    /// How long each step took: testwise's own work (files, index, select, fingerprint, store, results, record) and Gradle's (model, compile, gradle).
    pub timings: Vec<crate::results::Step>,
}

impl TestSummary {
    pub fn all_clear(&self) -> bool {
        self.problem.is_none() && self.failed_tests == 0 && self.missed_by_selection.is_empty()
    }
}

pub fn summarize(record: &RunRecord) -> TestSummary {
    let cases = record.numbered_cases();
    let flaky_keys: BTreeSet<(String, String)> =
        record.outcomes.iter().flat_map(|o| o.result.flaky_cases.iter().map(|case| (o.result.test_class.clone(), case.clone()))).collect();
    let is_flaky = |class: &str, case: &str| flaky_keys.contains(&(class.to_string(), case.to_string()));
    let line = |c: &crate::results::NumberedCase| FailureLine {
        id: c.id.clone(),
        test: format!("{} > {}", c.outcome.result.test_class.rsplit('.').next().unwrap_or(""), c.case.name),
        message: c.case.message.clone(),
    };
    TestSummary {
        run: record.id.clone(),
        changed_files: record.changed_files,
        total_classes: record.total,
        picked_classes: record.picked,
        skipped_classes: record.skipped,
        served_from_store: record.served,
        ran_classes: record.ran,
        passed_tests: cases.iter().filter(|c| c.case.status == CaseStatus::Passed && !is_flaky(&c.outcome.result.test_class, &c.case.name)).count(),
        failed_tests: cases.iter().filter(|c| c.case.status == CaseStatus::Failed).count(),
        flaky_tests: flaky_keys.len(),
        duration_ms: record.duration_ms,
        failures: cases.iter().filter(|c| c.case.status == CaseStatus::Failed).map(line).collect(),
        flaky: cases.iter().filter(|c| is_flaky(&c.outcome.result.test_class, &c.case.name)).map(line).collect(),
        missed_by_selection: record.missed_by_selection.clone(),
        problem: record.problem.clone(),
        full: record.full,
        timings: record.timings.clone(),
    }
}

/// The text of the design's example: a headline, one line of numbers, then one line per failure.
pub fn render(summary: &TestSummary) -> String {
    if let Some(problem) = &summary.problem {
        return problem.clone();
    }
    let mut out = format!(
        "{} -> {} of {} picked ({} skipped as unaffected, {} served from the store)\n",
        describe_changes(summary.changed_files, summary.full),
        summary.picked_classes,
        classes(summary.total_classes),
        summary.skipped_classes,
        summary.served_from_store
    );
    out.push_str(&format!(
        "ran {} in {}: {} passed, {} failed, {} flaky\n",
        classes(summary.ran_classes),
        seconds(summary.duration_ms),
        summary.passed_tests,
        summary.failed_tests,
        summary.flaky_tests
    ));
    if !(summary.failures.is_empty() && summary.flaky.is_empty() && summary.missed_by_selection.is_empty()) {
        out.push('\n');
    }
    for miss in &summary.missed_by_selection {
        out.push_str(&format!("SELECTION MISS  {miss} failed in the full run but selection had skipped it. This is a bug in selection.\n"));
    }
    for failure in &summary.failures {
        out.push_str(&format!("FAILED  {}   {}   (run {}, {})\n", failure.test, one_line(failure.message.as_deref()), summary.run, failure.id));
    }
    for flaky in &summary.flaky {
        out.push_str(&format!("FLAKY   {}   passed on retry   (run {}, {})\n", flaky.test, summary.run, flaky.id));
    }
    if let Some(first) = summary.failures.first().or(summary.flaky.first()) {
        out.push_str(&format!(
            "\nmore: testwise show {run} {id} | testwise why {id} | testwise log {run} {id}\n",
            run = summary.run,
            id = first.id
        ));
    }
    out
}

pub fn describe_changes(changed: Option<usize>, full: bool) -> String {
    match (full, changed) {
        (true, _) => "full run".to_string(),
        (false, None) => "first run in this folder".to_string(),
        (false, Some(0)) => "no changed files".to_string(),
        (false, Some(1)) => "1 changed file".to_string(),
        (false, Some(n)) => format!("{n} changed files"),
    }
}

/// "1 test class", "7 test classes".
fn classes(count: usize) -> String {
    format!("{count} test {}", if count == 1 { "class" } else { "classes" })
}

fn one_line(message: Option<&str>) -> String {
    let text = message.and_then(|m| m.lines().find(|l| !l.trim().is_empty())).unwrap_or("").trim();
    if text.chars().count() > 100 {
        format!("{}...", text.chars().take(97).collect::<String>())
    } else {
        text.to_string()
    }
}

fn seconds(millis: u64) -> String {
    if millis < 10_000 {
        format!("{:.1} s", millis as f64 / 1000.0)
    } else {
        format!("{} s", millis / 1000)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AffectedTest {
    pub test: String,
    pub reasons: Vec<String>,
    pub in_store: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct AffectedSummary {
    pub changed_files: Option<usize>,
    pub total_classes: usize,
    pub picked: Vec<AffectedTest>,
    pub skipped_classes: usize,
}

pub fn render_affected(summary: &AffectedSummary) -> String {
    let from_store = summary.picked.iter().filter(|p| p.in_store).count();
    let mut out = format!(
        "{} -> {} of {} would be picked ({} skipped as unaffected, {} would be served from the store)\n",
        describe_changes(summary.changed_files, false),
        summary.picked.len(),
        classes(summary.total_classes),
        summary.skipped_classes,
        from_store
    );
    for picked in &summary.picked {
        let note = if picked.in_store { " (in the store)" } else { "" };
        out.push_str(&format!("  {}{}   {}\n", picked.test.rsplit('.').next().unwrap_or(""), note, picked.reasons.first().map(String::as_str).unwrap_or("")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::results::{CaseResult, ClassOutcome, ClassResult};

    fn case(name: &str, status: CaseStatus, message: Option<&str>) -> CaseResult {
        CaseResult { name: name.into(), status, time_ms: 0, message: message.map(str::to_string), stack: None, output: String::new() }
    }

    fn record(outcomes: Vec<ClassOutcome>) -> RunRecord {
        RunRecord {
            id: "r17".into(),
            started_at: 0,
            duration_ms: 18_400,
            changed_files: Some(3),
            total: 5,
            picked: outcomes.len(),
            skipped: 5 - outcomes.len(),
            served: 0,
            ran: outcomes.len(),
            full: false,
            outcomes,
            missed_by_selection: vec![],
            problem: None,
            timings: vec![],
        }
    }

    fn outcome(class: &str, cases: Vec<CaseResult>, flaky: Vec<&str>) -> ClassOutcome {
        ClassOutcome {
            result: ClassResult { test_class: class.into(), cases, flaky_cases: flaky.into_iter().map(str::to_string).collect() },
            fingerprint: "f".into(),
            served: false,
            reasons: vec![],
        }
    }

    #[test]
    fn the_text_has_a_headline_numbers_failures_and_a_way_to_ask_for_more() {
        let run = record(vec![
            outcome("x.OrderTotalTest", vec![case("ok", CaseStatus::Passed, None), case("appliesDiscountOnce", CaseStatus::Failed, Some("expected:<90> but was:<81>"))], vec![]),
            outcome("x.CacheTest", vec![case("evictsOldest", CaseStatus::Passed, None)], vec!["evictsOldest"]),
        ]);
        let text = render(&summarize(&run));
        assert!(text.starts_with("3 changed files -> 2 of 5 test classes picked (3 skipped as unaffected, 0 served from the store)\n"), "{text}");
        assert!(text.contains("ran 2 test classes in 18 s: 1 passed, 1 failed, 1 flaky"), "{text}");
        assert!(text.contains("FAILED  OrderTotalTest > appliesDiscountOnce   expected:<90> but was:<81>   (run r17, t3)"), "{text}");
        assert!(text.contains("FLAKY   CacheTest > evictsOldest   passed on retry   (run r17, t1)"), "{text}");
        assert!(text.contains("more: testwise show r17 t3 | testwise why t3 | testwise log r17 t3"), "{text}");
        assert!(text.lines().count() <= 15);
    }

    #[test]
    fn a_green_run_is_two_lines() {
        let run = record(vec![outcome("x.ATest", vec![case("a", CaseStatus::Passed, None)], vec![])]);
        let summary = summarize(&run);
        assert!(summary.all_clear());
        assert_eq!(render(&summary).lines().count(), 2);
        assert!(render(&summary).contains("ran 1 test class in "), "one class is not plural");
        assert_eq!(describe_changes(Some(0), false), "no changed files");
    }

    #[test]
    fn a_selection_miss_is_shown_loudly_and_is_not_all_clear() {
        let mut run = record(vec![outcome("x.ATest", vec![case("a", CaseStatus::Passed, None)], vec![])]);
        run.missed_by_selection = vec!["x.BTest".into()];
        let summary = summarize(&run);
        assert!(!summary.all_clear());
        assert!(render(&summary).contains("SELECTION MISS  x.BTest"));
    }
}
