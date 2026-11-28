//! The shapes of test results, as they are stored and as they are reported.

use crate::select::Reason;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaseStatus {
    Passed,
    Failed,
    Skipped,
}

/// One test method (or one invocation of a parameterised one) and what happened to it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaseResult {
    pub name: String,
    pub status: CaseStatus,
    #[serde(default)]
    pub time_ms: u64,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub stack: Option<String>,
    #[serde(default)]
    pub output: String,
}

/// The result of one test class. `flaky_cases` names the cases that failed the first time and passed on the automatic
/// retry; they count as passed in `cases`, but the class is not a clean pass.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassResult {
    pub test_class: String,
    pub cases: Vec<CaseResult>,
    #[serde(default)]
    pub flaky_cases: Vec<String>,
}

impl ClassResult {
    pub fn failed(&self) -> bool {
        self.cases.iter().any(|case| case.status == CaseStatus::Failed)
    }

    pub fn flaky(&self) -> bool {
        !self.flaky_cases.is_empty()
    }

    /// Only a clean pass is trusted from the store.
    pub fn clean_pass(&self) -> bool {
        !self.failed() && !self.flaky() && !self.cases.is_empty()
    }
}

/// A class result as it appears in one run: whether it came from the store, and why the class was picked.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassOutcome {
    pub result: ClassResult,
    pub fingerprint: String,
    pub served: bool,
    #[serde(default)]
    pub reasons: Vec<Reason>,
}

/// Everything one `test` request did. Kept so that `show`, `log` and `why` can answer later without running anything.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub started_at: u64,
    pub duration_ms: u64,
    /// How many files changed, or none if there was no earlier run to compare with.
    pub changed_files: Option<usize>,
    pub total: usize,
    pub picked: usize,
    pub skipped: usize,
    pub served: usize,
    pub ran: usize,
    pub full: bool,
    pub outcomes: Vec<ClassOutcome>,
    /// Tests that failed in a full run although selection had skipped them. Each one is a bug in selection.
    #[serde(default)]
    pub missed_by_selection: Vec<String>,
    /// Set when nothing ran, for example because the build did not compile.
    #[serde(default)]
    pub problem: Option<String>,
    /// How long each step of the run took, in order, so the cost of testwise's own work can be told from Gradle's.
    #[serde(default)]
    pub timings: Vec<Step>,
}

/// One step of a run and how long it took.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub step: String,
    pub ms: u64,
}

/// Times the steps of a run one after another.
pub struct Stopwatch {
    started: std::time::Instant,
    pub steps: Vec<Step>,
}

impl Default for Stopwatch {
    fn default() -> Self {
        Stopwatch { started: std::time::Instant::now(), steps: Vec::new() }
    }
}

impl Stopwatch {
    /// Ends the current step under `name` and starts the next one.
    pub fn lap(&mut self, name: &str) {
        let now = std::time::Instant::now();
        self.steps.push(Step { step: name.to_string(), ms: now.duration_since(self.started).as_millis() as u64 });
        self.started = now;
    }
}

/// One case with its number: t1, t2, ... in a fixed order, so a number always means the same case within a run.
pub struct NumberedCase<'a> {
    pub id: String,
    pub outcome: &'a ClassOutcome,
    pub case: &'a CaseResult,
}

impl RunRecord {
    pub fn numbered_cases(&self) -> Vec<NumberedCase<'_>> {
        let mut outcomes: Vec<&ClassOutcome> = self.outcomes.iter().collect();
        outcomes.sort_by(|a, b| a.result.test_class.cmp(&b.result.test_class));
        let mut numbered = Vec::new();
        for outcome in outcomes {
            for case in &outcome.result.cases {
                numbered.push(NumberedCase { id: format!("t{}", numbered.len() + 1), outcome, case });
            }
        }
        numbered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(name: &str, status: CaseStatus) -> CaseResult {
        CaseResult { name: name.into(), status, time_ms: 0, message: None, stack: None, output: String::new() }
    }

    #[test]
    fn a_class_is_a_clean_pass_only_if_nothing_failed_and_nothing_was_flaky() {
        let passed = ClassResult { test_class: "A".into(), cases: vec![case("a", CaseStatus::Passed)], flaky_cases: vec![] };
        assert!(passed.clean_pass());
        let flaky = ClassResult { flaky_cases: vec!["a".into()], ..passed.clone() };
        assert!(!flaky.clean_pass());
        let failed = ClassResult { cases: vec![case("a", CaseStatus::Failed)], ..passed.clone() };
        assert!(!failed.clean_pass());
        let empty = ClassResult { cases: vec![], ..passed };
        assert!(!empty.clean_pass(), "a class with no cases proved nothing");
    }
}
