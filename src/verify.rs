//! `testwise verify`: checks the picks against a full run. Every test runs; a test that selection skipped and whose result
//! is not what it was in the last full run is a suspected miss. It runs once more on the same code: if it flips back, it is
//! flaky; if it keeps its new result, selection missed it.

use crate::results::ClassResult;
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

/// A test selection skipped although its result changed.
#[derive(Clone, Debug, Serialize)]
pub struct Miss {
    pub test: String,
    /// Its result in the last full run, if there was one.
    pub before: Option<Outcome>,
    pub now: Outcome,
}

/// A test whose result changed between two runs of the same code.
#[derive(Clone, Debug, Serialize)]
pub struct Unsteady {
    pub test: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct VerifySummary {
    pub run: String,
    pub changed_files: usize,
    pub total_classes: usize,
    pub picked_classes: usize,
    /// The full run the results were compared with.
    pub baseline: Option<String>,
    pub failed_classes: usize,
    pub misses: Vec<Miss>,
    pub flaky: Vec<Unsteady>,
    pub duration_ms: u64,
}

/// The tests selection skipped whose result in the full run is not their result in the last full run. With no earlier
/// full run, a skipped test that fails now is suspect. A test that already passed on Gradle's retry is flaky, not suspect.
pub fn suspects(tests: &[String], picked: &BTreeSet<String>, before: &BTreeMap<String, Outcome>, full: &BTreeMap<String, ClassResult>) -> Vec<String> {
    tests
        .iter()
        .filter(|test| !picked.contains(*test))
        .filter(|test| {
            let Some(result) = full.get(*test) else { return false };
            !result.flaky()
                && match before.get(*test) {
                    Some(earlier) => *earlier != Outcome::of(result),
                    None => result.failed(),
                }
        })
        .cloned()
        .collect()
}

/// Sorts the suspects by their rerun on the same code: the same result again is a miss, another result is flaky.
pub fn judge(suspects: &[String], before: &BTreeMap<String, Outcome>, full: &BTreeMap<String, ClassResult>, rerun: &BTreeMap<String, ClassResult>) -> (Vec<Miss>, Vec<Unsteady>) {
    let mut misses = Vec::new();
    let mut flaky = Vec::new();
    for test in suspects {
        let now = Outcome::of(&full[test]);
        let again = rerun.get(test).map(Outcome::of).unwrap_or(Outcome::Failed);
        if again == now {
            misses.push(Miss { test: test.clone(), before: before.get(test).copied(), now });
        } else {
            flaky.push(Unsteady { test: test.clone(), note: format!("{} in the full run, {} on a rerun of the same code", now.word(), again.word()) });
        }
    }
    (misses, flaky)
}

/// Tests whose result was not the same in two runs of the same code: passed only on Gradle's retry in the full run, or
/// differed between the run of the picked tests alone and the full run.
pub fn unsteady(picked: &BTreeSet<String>, alone: &BTreeMap<String, ClassResult>, full: &BTreeMap<String, ClassResult>) -> Vec<Unsteady> {
    let mut found = Vec::new();
    for (test, result) in full {
        if result.flaky() {
            found.push(Unsteady { test: test.clone(), note: "failed in the full run, passed on its retry".to_string() });
        } else if let Some(first) = alone.get(test).filter(|_| picked.contains(test)) {
            if Outcome::of(first) != Outcome::of(result) {
                found.push(Unsteady { test: test.clone(), note: format!("{} when the picked tests ran alone, {} in the full run", Outcome::of(first).word(), Outcome::of(result).word()) });
            } else if first.flaky() {
                found.push(Unsteady { test: test.clone(), note: "failed when the picked tests ran alone, passed on its retry".to_string() });
            }
        }
    }
    found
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
    out.push_str(&format!("full run: {} of {} test classes failed\n", summary.failed_classes, summary.total_classes));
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
    }
    for flaky in &summary.flaky {
        out.push_str(&format!("FLAKY   {}   {}\n", flaky.test, flaky.note));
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

    #[test]
    fn a_skipped_test_whose_result_changed_is_suspect_and_a_rerun_tells_a_miss_from_a_flaky_test() {
        use CaseStatus::*;
        let tests: Vec<String> = ["Picked", "Same", "Broke", "Fixed", "Flips", "RetryFlaky", "NewFail"].iter().map(|s| s.to_string()).collect();
        let picked = BTreeSet::from(["Picked".to_string()]);
        let before: BTreeMap<String, Outcome> =
            [("Picked", Outcome::Passed), ("Same", Outcome::Passed), ("Broke", Outcome::Passed), ("Fixed", Outcome::Failed), ("Flips", Outcome::Passed), ("RetryFlaky", Outcome::Passed)]
                .iter()
                .map(|(t, o)| (t.to_string(), *o))
                .collect();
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
        assert_eq!(flaky.len(), 1);
        assert_eq!((flaky[0].test.as_str(), flaky[0].note.as_str()), ("Flips", "failed in the full run, passed on a rerun of the same code"));
    }

    #[test]
    fn a_picked_test_that_differs_alone_and_in_the_full_run_is_flaky() {
        use CaseStatus::*;
        let picked = BTreeSet::from(["A".to_string(), "B".to_string()]);
        let alone = results(&[("A", Failed, false), ("B", Passed, false)]);
        let full = results(&[("A", Passed, false), ("B", Passed, false), ("C", Passed, true)]);
        let found: Vec<String> = unsteady(&picked, &alone, &full).iter().map(|u| format!("{}: {}", u.test, u.note)).collect();
        assert_eq!(found, vec!["A: failed when the picked tests ran alone, passed in the full run", "C: failed in the full run, passed on its retry"]);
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
            misses: vec![Miss { test: "a.HiddenTest".into(), before: Some(Outcome::Passed), now: Outcome::Failed }],
            flaky: vec![],
            duration_ms: 1000,
        };
        let text = render(&summary);
        assert!(text.starts_with("verify: 1 changed file -> 3 of 8 test classes picked; all 8 ran (compared with the full run r1)\n"), "{text}");
        assert!(text.contains("MISS    a.HiddenTest   passed in r1, failed now and again on a rerun; selection skipped it   (testwise why HiddenTest)"), "{text}");
        assert!(text.contains("1 miss: selection skipped a test whose result changed."), "{text}");
    }
}
