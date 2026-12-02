//! `testwise verify`: checks the picks against a full run. Every test runs; a test that selection skipped and whose result
//! is not what it was in the last full run is a suspected miss. Results are compared case by case, so a class that still
//! fails, but in another case, counts as changed. A suspect runs once more on the same code: the cases that keep their new
//! result are a miss; the cases that flip back are flaky.

use crate::results::{CaseStatus, ClassResult};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
}

impl Outcome {
    pub fn of(result: &ClassResult) -> Outcome {
        if result.failed() {
            Outcome::Failed
        } else {
            Outcome::Passed
        }
    }

    fn word(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
        }
    }
}

/// A test case whose result is not the same in two runs. `None` means the case was not in that run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CaseChange {
    pub case: String,
    pub before: Option<CaseStatus>,
    pub now: Option<CaseStatus>,
}

/// A test selection skipped although its result changed.
#[derive(Clone, Debug, Serialize)]
pub struct Miss {
    pub test: String,
    /// Its result in the last full run, if there was one.
    pub before: Option<Outcome>,
    pub now: Outcome,
    /// The cases whose result changed and kept their new result on a rerun.
    pub cases: Vec<CaseChange>,
}

/// A test whose result changed between two runs of the same code.
#[derive(Clone, Debug, Serialize)]
pub struct Unsteady {
    pub test: String,
    pub note: String,
    /// The cases that differed: `before` in the first of the two runs, `now` in the second.
    pub cases: Vec<CaseChange>,
}

#[derive(Clone, Debug, Serialize)]
pub struct VerifySummary {
    pub run: String,
    pub changed_files: usize,
    pub total_classes: usize,
    pub picked_classes: usize,
    /// The full run the results were compared with.
    pub baseline: Option<String>,
    /// The classes that failed in the full run and did not pass when run separately.
    pub failed_classes: usize,
    /// The classes that failed in the full run but passed when run separately (alone with the picked tests, or on the
    /// rerun). They are flaky, not failed.
    pub failed_only_in_full_run: usize,
    pub misses: Vec<Miss>,
    pub flaky: Vec<Unsteady>,
    pub duration_ms: u64,
}

fn statuses(result: &ClassResult) -> BTreeMap<&str, CaseStatus> {
    result.cases.iter().map(|case| (case.name.as_str(), case.status)).collect()
}

/// The cases whose result differs between `before` and `now`, in name order. With nothing to compare with, the failing cases.
pub fn case_changes(before: Option<&ClassResult>, now: &ClassResult) -> Vec<CaseChange> {
    let now_statuses = statuses(now);
    let Some(before) = before else {
        return now_statuses
            .iter()
            .filter(|(_, status)| **status == CaseStatus::Failed)
            .map(|(case, status)| CaseChange { case: case.to_string(), before: None, now: Some(*status) })
            .collect();
    };
    let before_statuses = statuses(before);
    let names: BTreeSet<&str> = before_statuses.keys().chain(now_statuses.keys()).copied().collect();
    names
        .into_iter()
        .filter_map(|case| {
            let (first, second) = (before_statuses.get(case).copied(), now_statuses.get(case).copied());
            (first != second).then(|| CaseChange { case: case.to_string(), before: first, now: second })
        })
        .collect()
}

/// True when a class failed in the full run but passed when it ran separately: its result depends on what ran with it, so
/// it is reported as flaky and not counted as failed.
pub fn passed_separately(full: &ClassResult, separate: Option<&ClassResult>) -> bool {
    full.failed() && separate.is_some_and(|result| !result.failed() && !result.cases.is_empty())
}

/// The tests selection skipped whose result in the full run is not their result in the last full run, case by case. With no
/// earlier result, a skipped test that fails now is suspect. A test that already passed on Gradle's retry is flaky, not suspect.
pub fn suspects(tests: &[String], picked: &BTreeSet<String>, before: &BTreeMap<String, ClassResult>, full: &BTreeMap<String, ClassResult>) -> Vec<String> {
    tests
        .iter()
        .filter(|test| !picked.contains(*test))
        .filter(|test| full.get(*test).is_some_and(|result| !result.flaky() && !case_changes(before.get(*test), result).is_empty()))
        .cloned()
        .collect()
}

/// Sorts the suspects by their rerun on the same code: a case with the same result again is missed, a case with another
/// result is flaky. One class can have both.
pub fn judge(
    suspects: &[String],
    before: &BTreeMap<String, ClassResult>,
    full: &BTreeMap<String, ClassResult>,
    rerun: &BTreeMap<String, ClassResult>,
) -> (Vec<Miss>, Vec<Unsteady>) {
    let mut misses = Vec::new();
    let mut flaky = Vec::new();
    for test in suspects {
        let now = &full[test];
        let again = rerun.get(test).map(statuses).unwrap_or_default();
        let (stable, flipped): (Vec<CaseChange>, Vec<CaseChange>) =
            case_changes(before.get(test), now).into_iter().partition(|change| again.get(change.case.as_str()).copied() == change.now);
        if !stable.is_empty() {
            misses.push(Miss { test: test.clone(), before: before.get(test).map(Outcome::of), now: Outcome::of(now), cases: stable });
        }
        if !flipped.is_empty() {
            let again_outcome = rerun.get(test).map(Outcome::of).unwrap_or(Outcome::Failed);
            let note = if again_outcome != Outcome::of(now) {
                format!("{} in the full run, {} on a rerun of the same code", Outcome::of(now).word(), again_outcome.word())
            } else {
                "some cases changed in the full run and changed back on a rerun of the same code".to_string()
            };
            let cases = flipped.into_iter().map(|change| CaseChange { before: change.now, now: again.get(change.case.as_str()).copied(), case: change.case }).collect();
            flaky.push(Unsteady { test: test.clone(), note, cases });
        }
    }
    (misses, flaky)
}

/// Tests whose result was not the same in two runs of the same code: passed only on Gradle's retry in the full run, or
/// differed between the run of the picked tests alone and the full run.
pub fn unsteady(picked: &BTreeSet<String>, alone: &BTreeMap<String, ClassResult>, full: &BTreeMap<String, ClassResult>) -> Vec<Unsteady> {
    let retried = |result: &ClassResult| -> Vec<CaseChange> {
        result.flaky_cases.iter().map(|case| CaseChange { case: case.clone(), before: Some(CaseStatus::Failed), now: Some(CaseStatus::Passed) }).collect()
    };
    let mut found = Vec::new();
    for (test, result) in full {
        if result.flaky() {
            found.push(Unsteady { test: test.clone(), note: "failed in the full run, passed on its retry".to_string(), cases: retried(result) });
        } else if let Some(first) = alone.get(test).filter(|_| picked.contains(test)) {
            let cases = case_changes(Some(first), result);
            if !cases.is_empty() {
                let note = if Outcome::of(first) != Outcome::of(result) {
                    format!("{} when the picked tests ran alone, {} in the full run", Outcome::of(first).word(), Outcome::of(result).word())
                } else {
                    "some cases differ between the run of the picked tests alone and the full run".to_string()
                };
                found.push(Unsteady { test: test.clone(), note, cases });
            } else if first.flaky() {
                found.push(Unsteady { test: test.clone(), note: "failed when the picked tests ran alone, passed on its retry".to_string(), cases: retried(first) });
            }
        }
    }
    found
}

fn status_word(status: Option<CaseStatus>) -> &'static str {
    match status {
        Some(CaseStatus::Passed) => "passed",
        Some(CaseStatus::Failed) => "failed",
        Some(CaseStatus::Skipped) => "skipped",
        None => "absent",
    }
}

/// At most ten case lines under a class line, then how many more there are.
fn case_lines(cases: &[CaseChange]) -> String {
    let mut out: String = cases.iter().take(10).map(|change| format!("          {}: {} -> {}\n", change.case, status_word(change.before), status_word(change.now))).collect();
    if cases.len() > 10 {
        out.push_str(&format!("          ... and {} more\n", cases.len() - 10));
    }
    out
}

pub fn render(summary: &VerifySummary) -> String {
    let changed = match summary.changed_files {
        1 => "1 changed file".to_string(),
        n => format!("{n} changed files"),
    };
    let compared = match &summary.baseline {
        Some(run) => format!("compared with the full run {run}"),
        None => "no earlier full run here, so a skipped test that fails counts as a miss".to_string(),
    };
    let mut out = format!(
        "verify: {changed} -> {} of {} test classes picked; all {} ran ({compared})\n",
        summary.picked_classes, summary.total_classes, summary.total_classes
    );
    out.push_str(&format!("full run: {} of {} test classes failed", summary.failed_classes, summary.total_classes));
    if summary.failed_only_in_full_run > 0 {
        out.push_str(&format!(" ({} more failed only in the full run and passed when run separately: flaky, below)", summary.failed_only_in_full_run));
    }
    out.push('\n');
    if !summary.misses.is_empty() || !summary.flaky.is_empty() {
        out.push('\n');
    }
    for miss in &summary.misses {
        let short = miss.test.rsplit('.').next().unwrap_or(&miss.test);
        let before = match (miss.before, &summary.baseline) {
            (Some(outcome), Some(run)) => format!("{} in {run}, ", outcome.word()),
            _ => String::new(),
        };
        out.push_str(&format!("MISS    {}   {before}{} now and again on a rerun; selection skipped it   (testwise why {short})\n", miss.test, miss.now.word()));
        out.push_str(&case_lines(&miss.cases));
    }
    for flaky in &summary.flaky {
        out.push_str(&format!("FLAKY   {}   {}\n", flaky.test, flaky.note));
        out.push_str(&case_lines(&flaky.cases));
    }
    if summary.misses.is_empty() {
        out.push_str("\nno misses: every test whose result changed was picked\n");
    } else {
        let count = summary.misses.len();
        out.push_str(&format!("\n{count} {}: selection skipped a test whose result changed. This is a bug in selection, or a link to list in testwise.toml.\n", if count == 1 { "miss" } else { "misses" }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::results::{CaseResult, CaseStatus};

    fn result(test: &str, status: CaseStatus, flaky: bool) -> ClassResult {
        let case = CaseResult { name: "c".into(), status, time_ms: 0, message: None, stack: None, output: String::new() };
        ClassResult { test_class: test.into(), cases: vec![case], flaky_cases: if flaky { vec!["c".into()] } else { vec![] } }
    }

    fn results(items: &[(&str, CaseStatus, bool)]) -> BTreeMap<String, ClassResult> {
        items.iter().map(|(test, status, flaky)| (test.to_string(), result(test, *status, *flaky))).collect()
    }

    /// A class with the given cases and their results.
    fn cases(test: &str, items: &[(&str, CaseStatus)]) -> ClassResult {
        let cases = items.iter().map(|(name, status)| CaseResult { name: name.to_string(), status: *status, time_ms: 0, message: None, stack: None, output: String::new() }).collect();
        ClassResult { test_class: test.into(), cases, flaky_cases: vec![] }
    }

    #[test]
    fn a_skipped_test_whose_result_changed_is_suspect_and_a_rerun_tells_a_miss_from_a_flaky_test() {
        use CaseStatus::*;
        let tests: Vec<String> = ["Picked", "Same", "Broke", "Fixed", "Flips", "RetryFlaky", "NewFail"].iter().map(|s| s.to_string()).collect();
        let picked = BTreeSet::from(["Picked".to_string()]);
        let before = results(&[("Picked", Passed, false), ("Same", Passed, false), ("Broke", Passed, false), ("Fixed", Failed, false), ("Flips", Passed, false), ("RetryFlaky", Passed, false)]);
        let full = results(&[
            ("Picked", Failed, false),
            ("Same", Passed, false),
            ("Broke", Failed, false),
            ("Fixed", Passed, false),
            ("Flips", Failed, false),
            ("RetryFlaky", Passed, true),
            ("NewFail", Failed, false),
        ]);
        let found = suspects(&tests, &picked, &before, &full);
        assert_eq!(found, vec!["Broke", "Fixed", "Flips", "NewFail"], "a picked test is never a miss, and a test flaky on Gradle's retry is not suspect");

        let rerun = results(&[("Broke", Failed, false), ("Fixed", Passed, false), ("Flips", Passed, false), ("NewFail", Failed, false)]);
        let (misses, flaky) = judge(&found, &before, &full, &rerun);
        let missed: Vec<(&str, Option<Outcome>, Outcome)> = misses.iter().map(|m| (m.test.as_str(), m.before, m.now)).collect();
        assert_eq!(missed, vec![("Broke", Some(Outcome::Passed), Outcome::Failed), ("Fixed", Some(Outcome::Failed), Outcome::Passed), ("NewFail", None, Outcome::Failed)]);
        assert_eq!(misses[0].cases, vec![CaseChange { case: "c".into(), before: Some(Passed), now: Some(Failed) }]);
        assert_eq!(flaky.len(), 1);
        assert_eq!((flaky[0].test.as_str(), flaky[0].note.as_str()), ("Flips", "failed in the full run, passed on a rerun of the same code"));
    }

    #[test]
    fn a_class_that_fails_before_and_after_but_in_another_case_has_changed() {
        use CaseStatus::*;
        // Same class result (failed, then failed), but one case broke and one was fixed: by class this looked unchanged.
        let before = BTreeMap::from([("T".to_string(), cases("T", &[("a()", Failed), ("b()", Passed), ("c()", Passed)]))]);
        let full = BTreeMap::from([("T".to_string(), cases("T", &[("a()", Passed), ("b()", Failed), ("c()", Passed), ("d()", Passed)]))]);
        let tests = vec!["T".to_string()];
        let found = suspects(&tests, &BTreeSet::new(), &before, &full);
        assert_eq!(found, vec!["T"]);
        // On the rerun b() fails again but a() fails again too: b() is missed, a() is flaky.
        let rerun = BTreeMap::from([("T".to_string(), cases("T", &[("a()", Failed), ("b()", Failed), ("c()", Passed), ("d()", Passed)]))]);
        let (misses, flaky) = judge(&found, &before, &full, &rerun);
        assert_eq!(misses.len(), 1);
        assert_eq!(
            misses[0].cases,
            vec![CaseChange { case: "b()".into(), before: Some(Passed), now: Some(Failed) }, CaseChange { case: "d()".into(), before: None, now: Some(Passed) }]
        );
        assert_eq!(flaky.len(), 1);
        assert_eq!(flaky[0].note, "some cases changed in the full run and changed back on a rerun of the same code");
        assert_eq!(flaky[0].cases, vec![CaseChange { case: "a()".into(), before: Some(Passed), now: Some(Failed) }]);
        // Unchanged case by case: not suspect.
        assert!(suspects(&tests, &BTreeSet::new(), &before, &before).is_empty());
    }

    #[test]
    fn a_class_that_fails_only_in_the_full_run_and_passes_separately_is_not_failed() {
        use CaseStatus::*;
        let full = cases("T", &[("a()", Failed)]);
        assert!(passed_separately(&full, Some(&cases("T", &[("a()", Passed)]))));
        assert!(!passed_separately(&full, Some(&cases("T", &[("a()", Failed)]))));
        assert!(!passed_separately(&full, None), "never run separately: it stays failed");
        assert!(!passed_separately(&full, Some(&cases("T", &[]))), "a run with no cases is no pass");
        assert!(!passed_separately(&cases("T", &[("a()", Passed)]), Some(&cases("T", &[("a()", Passed)]))));
    }

    #[test]
    fn a_picked_test_that_differs_alone_and_in_the_full_run_is_flaky() {
        use CaseStatus::*;
        let picked = BTreeSet::from(["A".to_string(), "B".to_string()]);
        let alone = results(&[("A", Failed, false), ("B", Passed, false)]);
        let full = results(&[("A", Passed, false), ("B", Passed, false), ("C", Passed, true)]);
        let found = unsteady(&picked, &alone, &full);
        let notes: Vec<String> = found.iter().map(|u| format!("{}: {}", u.test, u.note)).collect();
        assert_eq!(notes, vec!["A: failed when the picked tests ran alone, passed in the full run", "C: failed in the full run, passed on its retry"]);
        assert_eq!(found[0].cases, vec![CaseChange { case: "c".into(), before: Some(Failed), now: Some(Passed) }]);
    }

    #[test]
    fn the_text_names_each_miss_with_the_way_to_ask_why() {
        let summary = VerifySummary {
            run: "r3".into(),
            changed_files: 1,
            total_classes: 8,
            picked_classes: 3,
            baseline: Some("r1".into()),
            failed_classes: 1,
            failed_only_in_full_run: 1,
            misses: vec![Miss {
                test: "a.HiddenTest".into(),
                before: Some(Outcome::Passed),
                now: Outcome::Failed,
                cases: vec![CaseChange { case: "reads()".into(), before: Some(CaseStatus::Passed), now: Some(CaseStatus::Failed) }],
            }],
            flaky: vec![Unsteady {
                test: "a.OrderTest".into(),
                note: "failed when the picked tests ran alone, passed in the full run".into(),
                cases: vec![CaseChange { case: "first()".into(), before: Some(CaseStatus::Failed), now: Some(CaseStatus::Passed) }],
            }],
            duration_ms: 1000,
        };
        let text = render(&summary);
        assert!(text.starts_with("verify: 1 changed file -> 3 of 8 test classes picked; all 8 ran (compared with the full run r1)\n"), "{text}");
        assert!(text.contains("full run: 1 of 8 test classes failed (1 more failed only in the full run and passed when run separately: flaky, below)\n"), "{text}");
        assert!(text.contains("MISS    a.HiddenTest   passed in r1, failed now and again on a rerun; selection skipped it   (testwise why HiddenTest)\n          reads(): passed -> failed\n"), "{text}");
        assert!(text.contains("FLAKY   a.OrderTest   failed when the picked tests ran alone, passed in the full run\n          first(): failed -> passed\n"), "{text}");
        assert!(text.contains("1 miss: selection skipped a test whose result changed."), "{text}");
    }
}
