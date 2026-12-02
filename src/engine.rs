//! Everything testwise does for one project: reads the build, picks tests, runs them, remembers the results.

use crate::config::ProjectConfig;
use crate::fingerprint::Fingerprinter;
use crate::gradle::{tail, Gradle};
use crate::home::Home;
use crate::index::{DependencyIndex, TestClass};
use crate::model::ProjectModel;
use crate::protocol::{Answer, Request};
use crate::queue::{QueueStatus, Scheduler, Superseded};
use crate::results::{CaseResult, ClassOutcome, RunRecord, Stopwatch};
use crate::runner;
use crate::select::{Reason, Selection, Selector};
use crate::state::{FileState, ProjectState};
use crate::store::ResultStore;
use crate::summary::{self, AffectedSummary, AffectedTest};
use crate::util::{is_ignored_path, no_window, now_seconds, slashed, walk_project};
use crate::verify;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub struct Engine {
    home: Home,
    scheduler: Arc<dyn Scheduler>,
    store: ResultStore,
    states: Mutex<BTreeMap<String, Arc<ProjectState>>>,
}

/// Why `prepare` could not give a plan.
enum Stop {
    /// The project does not compile. Nothing may be reported as passed.
    DoesNotCompile { problem: String, changed: Option<Vec<String>> },
    Other(String),
}

impl From<String> for Stop {
    fn from(message: String) -> Stop {
        Stop::Other(message)
    }
}

/// The build as it is now: its model, its compiled classes indexed, and which files changed.
struct Plan {
    gradle: Gradle,
    model: ProjectModel,
    index: DependencyIndex,
    config: ProjectConfig,
    changed: Option<Vec<String>>,
    files: BTreeMap<String, FileState>,
    /// True when the changes were measured against the last run, so a finished run may become the new baseline.
    updates_snapshot: bool,
    /// The steps so far: files, model, compile, index.
    clock: Stopwatch,
}

impl Engine {
    pub fn new(home: Home, scheduler: Arc<dyn Scheduler>) -> Engine {
        let store = ResultStore::new(home.store());
        Engine { home, scheduler, store, states: Mutex::new(BTreeMap::new()) }
    }

    pub fn handle(&self, request: &Request) -> Answer {
        if request.command == "status" {
            return self.status();
        }
        let root = match find_root(Path::new(&request.cwd)) {
            Ok(root) => root,
            Err(message) => return Answer::failed(message),
        };
        match request.command.as_str() {
            "test" => self.submit(&root, "test", || self.run_tests(&root, request)),
            "affected" => self.submit(&root, "affected", || self.affected(&root, request)),
            "verify" => self.submit(&root, "verify", || self.verify(&root, request)),
            "why" => self.why(&root, request.args.first().map(String::as_str)),
            "show" => self.show(&root, &request.args),
            "log" => self.log(&root, request),
            "flaky" => self.flaky(&root),
            other => Answer::failed(format!("Unknown command '{other}'. Try: testwise help")),
        }
    }

    fn submit(&self, root: &Path, description: &str, mut job: impl FnMut() -> Answer) -> Answer {
        let mut answer = None;
        match self.scheduler.submit(&slashed(root), description, &mut || answer = Some(job())) {
            Ok(()) => answer.unwrap_or_else(|| Answer::failed("The job did not run.")),
            Err(Superseded) => Answer::failed("This request was replaced by a newer one from the same folder before it started."),
        }
    }

    pub fn status(&self) -> Answer {
        let queue = self.scheduler.status();
        let mut text = String::new();
        match &queue {
            None => text.push_str("no daemon running; requests run directly\n"),
            Some(queue) => {
                text.push_str(&format!("queue: {} running (at most {}), {} waiting\n", queue.running.len(), queue.max_runs, queue.waiting.len()));
                for entry in &queue.running {
                    text.push_str(&format!("  running  {}  {}  {} s\n", entry.folder, entry.description, entry.seconds));
                }
                for entry in &queue.waiting {
                    text.push_str(&format!("  waiting  {}  {}  {} s\n", entry.folder, entry.description, entry.seconds));
                }
                text.push_str(&format!("memory: {} MB free, a run starts above {} MB\n", queue.free_megabytes, queue.min_free_megabytes));
            }
        }
        text.push_str(&format!("store: {} results, {} KB in {}\n", self.store.count(), self.store.size_bytes() / 1024, slashed(&self.home.store())));
        let data = serde_json::json!({
            "queue": queue.as_ref().map(|q: &QueueStatus| serde_json::to_value(q).unwrap_or_default()),
            "stored_results": self.store.count(),
            "store_bytes": self.store.size_bytes(),
        });
        Answer::ok(text, data)
    }

    // test

    fn run_tests(&self, root: &Path, request: &Request) -> Answer {
        let started = Instant::now();
        let state = self.state_of(root);
        let config = match ProjectConfig::load(root) {
            Ok(config) => config,
            Err(message) => return Answer::failed(message),
        };
        let mut plan = match self.prepare(root, &state, config, request) {
            Ok(plan) => plan,
            Err(Stop::DoesNotCompile { problem, changed }) => return self.failed_run(&state, problem, changed, started),
            Err(Stop::Other(message)) => return Answer::failed(message),
        };
        let scheduled_full = plan.updates_snapshot && state.count_run(request.all, plan.config.full_run.every);
        let full = request.all || scheduled_full;
        let previous_inline = state.inline_files();
        let selector = with_recompiled(Selector::new(&plan.model, &plan.index, &plan.config, &previous_inline), &plan, plan.updates_snapshot.then(|| state.class_hashes(false)).flatten());
        let selection = self.pick(&plan, &selector, full, scheduled_full);
        let mut clock = std::mem::take(&mut plan.clock);
        clock.lap("select");
        let fingerprinter = Fingerprinter::new(&plan.model, &plan.index, &plan.config).with_hash_cache(self.home.file_hashes());
        let fingerprints: BTreeMap<String, String> = plan.index.tests.iter().map(|t| (t.name.clone(), fingerprinter.fingerprint(t))).collect();
        fingerprinter.save_hash_cache();
        clock.lap("fingerprint");

        let mut reasons = selection.picked;
        for test in &plan.index.tests {
            let has_clean_pass = self.store.get(&fingerprints[&test.name]).is_some_and(|r| r.clean_pass());
            if !reasons.contains_key(&test.name) && !has_clean_pass {
                reasons.insert(test.name.clone(), vec![Reason::new("no passing result is stored for the current code")]);
            }
        }
        let picked: Vec<TestClass> = plan.index.tests.iter().filter(|t| reasons.contains_key(&t.name)).cloned().collect();
        let outcomes = match self.execute(&plan, &picked, &fingerprints, &reasons, !full, &mut clock) {
            Ok(outcomes) => outcomes,
            Err(message) => return Answer::failed(message),
        };
        let missed = if full { missed_by_selection(&plan, &selector, &outcomes) } else { Vec::new() };
        let run_id = state.next_run_id();
        let record = RunRecord {
            id: run_id.clone(),
            started_at: now_seconds(),
            duration_ms: started.elapsed().as_millis() as u64,
            changed_files: plan.changed.as_ref().map(Vec::len),
            total: plan.index.tests.len(),
            picked: picked.len(),
            skipped: plan.index.tests.len() - picked.len(),
            served: outcomes.iter().filter(|o| o.served).count(),
            ran: outcomes.iter().filter(|o| !o.served).count(),
            full,
            outcomes,
            missed_by_selection: missed,
            problem: None,
            timings: Vec::new(),
        };
        let mut record = record;
        let flaky: Vec<String> = record
            .outcomes
            .iter()
            .filter(|o| !o.served)
            .flat_map(|o| o.result.flaky_cases.iter().map(|case| format!("{} > {}", o.result.test_class, case)))
            .collect();
        state.note_flaky(&flaky, &run_id);
        state.save_selection(&reasons);
        state.save_inline_files(&plan.index.inline_files);
        if plan.updates_snapshot {
            let hashes = plan.index.class_hashes();
            state.save_snapshot(&plan.files);
            state.save_class_hashes(false, &hashes);
            if full {
                state.save_full_snapshot(&plan.files);
                state.save_class_hashes(true, &hashes);
            }
        }
        clock.lap("record");
        record.timings = clock.steps;
        record.duration_ms = started.elapsed().as_millis() as u64;
        state.save_run(&record);
        let summary = summary::summarize(&record);
        Answer { text: summary::render(&summary), data: serde_json::to_value(&summary).unwrap_or_default(), ok: summary.all_clear() }
    }

    fn failed_run(&self, state: &ProjectState, problem: String, changed: Option<Vec<String>>, started: Instant) -> Answer {
        let record = RunRecord {
            id: state.next_run_id(),
            started_at: now_seconds(),
            duration_ms: started.elapsed().as_millis() as u64,
            changed_files: changed.as_ref().map(Vec::len),
            total: 0,
            picked: 0,
            skipped: 0,
            served: 0,
            ran: 0,
            full: false,
            outcomes: Vec::new(),
            missed_by_selection: Vec::new(),
            problem: Some(problem),
            timings: Vec::new(),
        };
        state.save_run(&record);
        let summary = summary::summarize(&record);
        Answer { text: summary::render(&summary), data: serde_json::to_value(&summary).unwrap_or_default(), ok: false }
    }

    /// Serves what the store has, runs the rest (after claiming it, so nobody else runs it too), retries failures once.
    fn execute(
        &self,
        plan: &Plan,
        picked: &[TestClass],
        fingerprints: &BTreeMap<String, String>,
        reasons: &BTreeMap<String, Vec<Reason>>,
        use_store: bool,
        clock: &mut Stopwatch,
    ) -> Result<Vec<ClassOutcome>, String> {
        let mut outcomes: BTreeMap<String, ClassOutcome> = BTreeMap::new();
        let mut to_run: Vec<TestClass> = Vec::new();
        for test in picked {
            let fingerprint = &fingerprints[&test.name];
            let stored = if use_store { self.store.get(fingerprint).filter(|r| r.clean_pass()) } else { None };
            match stored {
                Some(result) => {
                    outcomes.insert(test.name.clone(), ClassOutcome { result, fingerprint: fingerprint.clone(), served: true, reasons: reasons[&test.name].clone() });
                }
                None => to_run.push(test.clone()),
            }
        }
        let claim = self.scheduler.claim(&to_run.iter().map(|t| fingerprints[&t.name].clone()).collect::<Vec<_>>());
        // Whatever happens below (an error, even a panic), anyone waiting on a claimed fingerprint is let go.
        let mut unfinished = Unfinished { scheduler: self.scheduler.as_ref(), fingerprints: claim.owned.clone() };
        let mut own: Vec<TestClass> = Vec::new();
        for test in to_run.iter().filter(|t| claim.owned.contains(&fingerprints[&t.name])) {
            // Another request may have finished this very test between our first look at the store and the claim.
            let fingerprint = &fingerprints[&test.name];
            match use_store.then(|| self.store.get(fingerprint).filter(|r| r.clean_pass())).flatten() {
                Some(result) => {
                    unfinished.fingerprints.retain(|f| f != fingerprint);
                    self.scheduler.complete(fingerprint, Some(result.clone()));
                    outcomes.insert(test.name.clone(), ClassOutcome { result, fingerprint: fingerprint.clone(), served: true, reasons: reasons[&test.name].clone() });
                }
                None => own.push(test.clone()),
            }
        }
        clock.lap("store");
        let results = runner::run_with_retry(&plan.gradle, &plan.model, &own, &plan.index.tests)?;
        clock.lap("gradle");
        self.store.put_all(&own.iter().map(|test| (fingerprints[&test.name].as_str(), &results[&test.name])).collect::<Vec<_>>());
        for test in &own {
            let fingerprint = &fingerprints[&test.name];
            let result = results[&test.name].clone();
            unfinished.fingerprints.retain(|f| f != fingerprint);
            self.scheduler.complete(fingerprint, Some(result.clone()));
            outcomes.insert(test.name.clone(), ClassOutcome { result, fingerprint: fingerprint.clone(), served: false, reasons: reasons[&test.name].clone() });
        }

        // The tests another request was already running: take its result when it arrives, run them here if it failed.
        let mut leftovers = Vec::new();
        for test in to_run.iter().filter(|t| !claim.owned.contains(&fingerprints[&t.name])) {
            let fingerprint = &fingerprints[&test.name];
            match claim.waiting[fingerprint].wait() {
                Some(result) => {
                    outcomes.insert(test.name.clone(), ClassOutcome { result, fingerprint: fingerprint.clone(), served: true, reasons: reasons[&test.name].clone() });
                }
                None => leftovers.push(test.clone()),
            }
        }
        for (name, result) in runner::run_with_retry(&plan.gradle, &plan.model, &leftovers, &plan.index.tests)? {
            self.store.put(&fingerprints[&name], &result);
            outcomes.insert(name.clone(), ClassOutcome { result, fingerprint: fingerprints[&name].clone(), served: false, reasons: reasons[&name].clone() });
        }
        clock.lap("results");
        Ok(picked.iter().map(|t| outcomes.remove(&t.name).expect("every picked test has an outcome")).collect())
    }

    // affected

    fn affected(&self, root: &Path, request: &Request) -> Answer {
        let state = self.state_of(root);
        let config = match ProjectConfig::load(root) {
            Ok(config) => config,
            Err(message) => return Answer::failed(message),
        };
        let plan = match self.prepare(root, &state, config, request) {
            Ok(plan) => plan,
            Err(Stop::DoesNotCompile { problem, .. }) => return Answer::failed(problem),
            Err(Stop::Other(message)) => return Answer::failed(message),
        };
        let previous_inline = state.inline_files();
        let selector = with_recompiled(Selector::new(&plan.model, &plan.index, &plan.config, &previous_inline), &plan, plan.updates_snapshot.then(|| state.class_hashes(false)).flatten());
        let selection = self.pick(&plan, &selector, request.all, false);
        let fingerprinter = Fingerprinter::new(&plan.model, &plan.index, &plan.config).with_hash_cache(self.home.file_hashes());
        let mut picked = Vec::new();
        let mut all_reasons = BTreeMap::new();
        for test in &plan.index.tests {
            let in_store = self.store.get(&fingerprinter.fingerprint(test)).is_some_and(|r| r.clean_pass());
            let reasons = selection.picked.get(&test.name).cloned().or_else(|| (!in_store).then(|| vec![Reason::new("no passing result is stored for the current code")]));
            if let Some(reasons) = reasons {
                picked.push(AffectedTest { test: test.name.clone(), reasons: reasons.iter().map(|r| r.text.clone()).collect(), in_store: in_store && !request.all });
                all_reasons.insert(test.name.clone(), reasons);
            }
        }
        fingerprinter.save_hash_cache();
        state.save_selection(&all_reasons);
        let summary = AffectedSummary { changed_files: plan.changed.as_ref().map(Vec::len), total_classes: plan.index.tests.len(), skipped_classes: plan.index.tests.len() - picked.len(), picked };
        Answer::ok(summary::render_affected(&summary), &summary)
    }

    // verify

    /// Runs the picked tests alone and then every test, and reports each test selection skipped whose result is not what it
    /// was in the last full run, after a rerun on the same code to tell a miss from a flaky test.
    fn verify(&self, root: &Path, request: &Request) -> Answer {
        let started = Instant::now();
        let state = self.state_of(root);
        let config = match ProjectConfig::load(root) {
            Ok(config) => config,
            Err(message) => return Answer::failed(message),
        };
        let baseline = state.latest_full_run();
        let plan = match self.prepare(root, &state, config, request) {
            Ok(plan) => plan,
            Err(Stop::DoesNotCompile { problem, .. }) => return Answer::failed(problem),
            Err(Stop::Other(message)) => return Answer::failed(message),
        };
        // The change to check is the one since the full run the results are compared with, unless the request names one.
        let since_full_run = if plan.updates_snapshot { state.changed_since_full_run(&plan.files) } else { None };
        // The classes compiled again are measured against the same state as the changed files.
        let class_baseline = match (&since_full_run, plan.updates_snapshot) {
            (Some(_), _) => state.class_hashes(true),
            (None, true) => state.class_hashes(false),
            (None, false) => None,
        };
        let changed = since_full_run.or_else(|| plan.changed.clone());
        let Some(changed) = changed else {
            return Answer::failed(
                "There is no change to check: this folder has no earlier run. Name the change with paths or --since <git ref>, or run testwise test --all first.",
            );
        };
        let previous_inline = state.inline_files();
        let selector = with_recompiled(Selector::new(&plan.model, &plan.index, &plan.config, &previous_inline), &plan, class_baseline);
        let selection = selector.select(&changed);
        let picked_names: BTreeSet<String> = selection.picked.keys().cloned().collect();
        let picked: Vec<TestClass> = plan.index.tests.iter().filter(|t| picked_names.contains(&t.name)).cloned().collect();

        let runs = (|| -> Result<_, String> {
            let alone = runner::run_with_retry(&plan.gradle, &plan.model, &picked, &plan.index.tests)?;
            let full = runner::run_with_retry(&plan.gradle, &plan.model, &plan.index.tests, &plan.index.tests)?;
            Ok((alone, full))
        })();
        let (alone, full) = match runs {
            Ok(runs) => runs,
            Err(message) => return Answer::failed(message),
        };
        let before: BTreeMap<String, crate::results::ClassResult> =
            baseline.iter().flat_map(|run| run.outcomes.iter()).map(|o| (o.result.test_class.clone(), o.result.clone())).collect();
        let names: Vec<String> = plan.index.tests.iter().map(|t| t.name.clone()).collect();
        let suspects = verify::suspects(&names, &picked_names, &before, &full);
        let suspect_tests: Vec<TestClass> = plan.index.tests.iter().filter(|t| suspects.contains(&t.name)).cloned().collect();
        let rerun = match runner::run(&plan.gradle, &plan.model, &suspect_tests, &plan.index.tests) {
            Ok(rerun) => rerun,
            Err(message) => return Answer::failed(message),
        };
        let (misses, mut flaky) = verify::judge(&suspects, &before, &full, &rerun);
        flaky.extend(verify::unsteady(&picked_names, &alone, &full));

        // A class that failed in the full run but passed when it ran separately (alone with the picked tests, or on the rerun)
        // is flaky, not failed: it is kept with the separate result and its failed cases marked flaky.
        let mut full = full;
        let mut failed_only_in_full_run = 0;
        for test in &plan.index.tests {
            let separate = if picked_names.contains(&test.name) { alone.get(&test.name) } else { rerun.get(&test.name) };
            if verify::passed_separately(&full[&test.name], separate) {
                failed_only_in_full_run += 1;
                let mut kept = separate.cloned().expect("passed separately");
                kept.flaky_cases = full[&test.name].cases.iter().filter(|c| c.status == crate::results::CaseStatus::Failed).map(|c| c.name.clone()).collect();
                if !flaky.iter().any(|u| u.test == test.name) {
                    let cases = verify::case_changes(Some(&full[&test.name]), &kept);
                    flaky.push(verify::Unsteady { test: test.name.clone(), note: "failed in the full run, passed when run separately".to_string(), cases });
                }
                full.insert(test.name.clone(), kept);
            }
        }

        // Every test ran on the current code: this is a full run, and the new baseline.
        let fingerprinter = Fingerprinter::new(&plan.model, &plan.index, &plan.config).with_hash_cache(self.home.file_hashes());
        let mut outcomes = Vec::new();
        for test in &plan.index.tests {
            let fingerprint = fingerprinter.fingerprint(test);
            let result = full[&test.name].clone();
            self.store.put(&fingerprint, &result);
            let reasons = selection.picked.get(&test.name).cloned().unwrap_or_default();
            outcomes.push(ClassOutcome { result, fingerprint, served: false, reasons });
        }
        fingerprinter.save_hash_cache();
        state.count_run(true, None);
        let run_id = state.next_run_id();
        let record = RunRecord {
            id: run_id.clone(),
            started_at: now_seconds(),
            duration_ms: started.elapsed().as_millis() as u64,
            changed_files: Some(changed.len()),
            total: plan.index.tests.len(),
            picked: picked.len(),
            skipped: plan.index.tests.len() - picked.len(),
            served: 0,
            ran: plan.index.tests.len(),
            full: true,
            outcomes,
            missed_by_selection: misses.iter().map(|m| m.test.clone()).collect(),
            problem: None,
            timings: plan.clock.steps.clone(),
        };
        state.save_run(&record);
        state.save_selection(&selection.picked);
        let flaky_cases: Vec<String> = record.outcomes.iter().flat_map(|o| o.result.flaky_cases.iter().map(|case| format!("{} > {}", o.result.test_class, case))).collect();
        state.note_flaky(&flaky_cases, &run_id);
        state.save_inline_files(&plan.index.inline_files);
        if plan.updates_snapshot {
            let hashes = plan.index.class_hashes();
            state.save_snapshot(&plan.files);
            state.save_full_snapshot(&plan.files);
            state.save_class_hashes(false, &hashes);
            state.save_class_hashes(true, &hashes);
        }
        let summary = verify::VerifySummary {
            run: run_id,
            changed_files: changed.len(),
            total_classes: plan.index.tests.len(),
            picked_classes: picked.len(),
            baseline: baseline.map(|run| run.id),
            failed_classes: record.outcomes.iter().filter(|o| o.result.failed()).count(),
            failed_only_in_full_run,
            misses,
            flaky,
            duration_ms: record.duration_ms,
        };
        Answer { text: verify::render(&summary), data: serde_json::to_value(&summary).unwrap_or_default(), ok: summary.misses.is_empty() }
    }

    // why, show, log, flaky

    fn why(&self, root: &Path, wanted: Option<&str>) -> Answer {
        let Some(wanted) = wanted else { return Answer::failed("Say which test: testwise why <test>") };
        let state = self.state_of(root);
        let latest = state.latest_run();
        let selection = state.selection();
        let by_number = latest.as_ref().and_then(|run| run.numbered_cases().into_iter().find(|c| c.id == wanted).map(|c| c.outcome.result.test_class.clone()));
        let matches = |name: &str| name == wanted || name.ends_with(&format!(".{wanted}"));
        let test_class = by_number
            .or_else(|| selection.keys().find(|name| matches(name)).cloned())
            .or_else(|| latest.as_ref().and_then(|run| run.outcomes.iter().map(|o| o.result.test_class.clone()).find(|name| matches(name))));
        let Some(test_class) = test_class else {
            return Answer::failed(format!("No test '{wanted}' in the last run or the last 'affected' answer."));
        };
        let reasons = selection
            .get(&test_class)
            .cloned()
            .or_else(|| latest.as_ref().and_then(|run| run.outcomes.iter().find(|o| o.result.test_class == test_class).map(|o| o.reasons.clone())))
            .unwrap_or_default();
        if reasons.is_empty() {
            if let Some(run) = latest.as_ref().filter(|run| run.missed_by_selection.contains(&test_class)) {
                let text = format!(
                    "{test_class} was not picked for the change of run {}, but its result changed in the full run: a miss in selection.\nNo class, resource or declared input links it to the change. List the link in testwise.toml ([edges]), and please report it.\n",
                    run.id
                );
                return Answer::ok(text, serde_json::json!({ "test": test_class, "missed_in": run.id }));
            }
            return Answer::failed(format!("{test_class} was not picked in the last answer, so nothing made it run."));
        }
        let mut text = format!("{} was picked because:\n", test_class.rsplit('.').next().unwrap_or(&test_class));
        for reason in &reasons {
            text.push_str(&format!("  {}\n", reason.text));
        }
        Answer::ok(text, &reasons)
    }

    fn show(&self, root: &Path, args: &[String]) -> Answer {
        let state = self.state_of(root);
        let Some(run) = args.first().and_then(|id| state.run(id)) else { return Answer::failed("No such run. Try: testwise show r1 t1") };
        let Some(entry) = run.numbered_cases().into_iter().find(|c| Some(&c.id) == args.get(1)) else {
            return Answer::failed("No such test in that run. Try: testwise show r1 t1");
        };
        let case: &CaseResult = entry.case;
        let mut text = format!("{} > {}: {}\n", entry.outcome.result.test_class.rsplit('.').next().unwrap_or(""), case.name, format!("{:?}", case.status).to_lowercase());
        if let Some(message) = &case.message {
            text.push_str(&format!("{message}\n"));
        }
        for line in own_frames(case.stack.as_deref().unwrap_or("")) {
            text.push_str(&format!("{line}\n"));
        }
        let first_lines: Vec<&str> = case.output.lines().filter(|l| !l.trim().is_empty()).take(10).collect();
        if !first_lines.is_empty() {
            text.push_str(&format!("\noutput (first lines):\n{}\n", first_lines.join("\n")));
        }
        Answer::ok(text, case)
    }

    fn log(&self, root: &Path, request: &Request) -> Answer {
        let state = self.state_of(root);
        let Some(run) = request.args.first().and_then(|id| state.run(id)) else { return Answer::failed("No such run. Try: testwise log r1 t1") };
        let Some(entry) = run.numbered_cases().into_iter().find(|c| Some(&c.id) == request.args.get(1)) else {
            return Answer::failed("No such test in that run. Try: testwise log r1 t1");
        };
        let mut lines: Vec<String> = entry.case.output.lines().map(str::to_string).collect();
        if let Some(range) = &request.lines {
            let (from, to) = match range.split_once('-') {
                Some((from, to)) => (from.trim().parse().unwrap_or(1usize), to.trim().parse().unwrap_or(usize::MAX)),
                None => (range.trim().parse().unwrap_or(1), range.trim().parse().unwrap_or(1)),
            };
            lines = lines.into_iter().skip(from.saturating_sub(1)).take(to.saturating_sub(from.saturating_sub(1))).collect();
        }
        if let Some(word) = &request.grep {
            lines.retain(|line| line.contains(word.as_str()));
        }
        let text = if lines.is_empty() { "no output\n".to_string() } else { format!("{}\n", lines.join("\n")) };
        Answer::ok(text, &lines)
    }

    fn flaky(&self, root: &Path) -> Answer {
        let entries = self.state_of(root).flaky();
        if entries.is_empty() {
            return Answer::ok("no flaky tests seen in this folder\n".to_string(), &entries);
        }
        let mut sorted: Vec<_> = entries.iter().collect();
        sorted.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
        let text: String = sorted.iter().map(|(name, entry)| format!("{name}   {}x   last in {}\n", entry.count, entry.last_run)).collect();
        Answer::ok(text, &entries)
    }

    // shared steps

    /// Reads the model, compiles, indexes and works out which files changed.
    fn prepare(&self, root: &Path, state: &ProjectState, config: ProjectConfig, request: &Request) -> Result<Plan, Stop> {
        let mut clock = Stopwatch::default();
        let gradle = Gradle::new(root, &self.home, &request.properties);
        let all_files = walk_project(root);
        let files = state.current_files(&all_files);
        let model_inputs: Vec<String> = request
            .properties
            .iter()
            .map(|p| format!("property {p}"))
            .chain([format!("init-script {}", crate::gradle::init_script_hash())])
            .chain(config.build_files.iter().map(|file| format!("build-file {file} {}", crate::util::sha256_file(&root.join(file)))))
            .collect();
        let build_hash = state.build_files_hash(&all_files, &model_inputs);
        clock.lap("files");
        let model = match state.cached_model(&build_hash) {
            Some(model) => model,
            None => {
                let model = gradle.read_model()?;
                state.save_model(&build_hash, &model);
                model
            }
        };
        clock.lap("model");
        let compiled = gradle.compile()?;
        clock.lap("compile");
        let explicit = explicit_changes(root, request)?;
        let changed = explicit.clone().or_else(|| state.changed_since(&files));
        if !compiled.succeeded {
            return Err(Stop::DoesNotCompile { problem: compile_problem(&compiled.output), changed });
        }
        let index = DependencyIndex::build(&model, Some(&state.class_cache()));
        clock.lap("index");
        Ok(Plan { gradle, model, index, config, changed, files, updates_snapshot: explicit.is_none(), clock })
    }

    fn pick(&self, plan: &Plan, selector: &Selector, full: bool, scheduled_full: bool) -> Selection {
        if full {
            return selector.everything(if scheduled_full { "scheduled full run" } else { "--all" });
        }
        match &plan.changed {
            None => selector.everything("first run in this folder"),
            Some(changed) => selector.select(changed),
        }
    }

    fn state_of(&self, root: &Path) -> Arc<ProjectState> {
        let key = slashed(root);
        let mut states = self.states.lock().unwrap();
        states.entry(key.clone()).or_insert_with(|| Arc::new(ProjectState::new(self.home.project_dir(root), key))).clone()
    }
}

/// The fingerprints this request claimed and has not finished. When it is dropped, waiting requests are told there is no result.
struct Unfinished<'a> {
    scheduler: &'a dyn Scheduler,
    fingerprints: Vec<String>,
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        for fingerprint in self.fingerprints.drain(..) {
            self.scheduler.complete(&fingerprint, None);
        }
    }
}

/// The selector told which classes were compiled again since `baseline` (the class hashes of the state the changed files are
/// measured against), when there is one.
fn with_recompiled<'a>(selector: Selector<'a>, plan: &Plan, baseline: Option<BTreeMap<String, String>>) -> Selector<'a> {
    match baseline {
        Some(before) => selector.with_recompiled(plan.index.changed_classes(&before)),
        None => selector,
    }
}

/// Tests that failed in a full run although the changes since the last run did not pick them.
fn missed_by_selection(plan: &Plan, selector: &Selector, outcomes: &[ClassOutcome]) -> Vec<String> {
    let Some(changed) = &plan.changed else { return Vec::new() };
    let selected: BTreeSet<String> = selector.select(changed).picked.into_keys().collect();
    let mut missed: Vec<String> = outcomes.iter().filter(|o| o.result.failed() && !selected.contains(&o.result.test_class)).map(|o| o.result.test_class.clone()).collect();
    missed.sort();
    missed
}

fn compile_problem(output: &str) -> String {
    let errors: Vec<&str> = output.lines().filter(|l| l.starts_with("e: ") || l.contains("error:")).take(10).collect();
    let shown = if errors.is_empty() { what_went_wrong(output) } else { errors.join("\n") };
    format!("The project does not compile, so no tests ran. Nothing is reported as passed.\n{shown}\n")
}

/// The part of Gradle's output after "What went wrong", or its last lines if there is none.
fn what_went_wrong(output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    match lines.iter().position(|l| l.contains("What went wrong")) {
        Some(at) => lines[at + 1..].iter().take_while(|l| !l.starts_with("* Try")).filter(|l| !l.trim().is_empty()).take(10).copied().collect::<Vec<_>>().join("\n"),
        None => tail(output, 10),
    }
}

/// Files named on the command line, or changed since a git ref; none when the request asks for neither.
fn explicit_changes(root: &Path, request: &Request) -> Result<Option<Vec<String>>, String> {
    if (request.command == "test" || request.command == "affected") && !request.args.is_empty() {
        let files = request.args.iter().map(|arg| slashed(&Path::new(&request.cwd).join(arg))).collect();
        return Ok(Some(files));
    }
    let Some(reference) = &request.since else { return Ok(None) };
    let git = |args: &[&str]| -> Result<Vec<String>, String> {
        let mut command = Command::new("git");
        command.args(args).current_dir(root);
        let output = no_window(&mut command).output().map_err(|e| format!("Could not run git: {e}"))?;
        if !output.status.success() {
            return Err(format!("git could not list the changes since '{reference}'. Is this a git folder?"));
        }
        Ok(String::from_utf8_lossy(&output.stdout).lines().map(str::to_string).collect())
    };
    let mut names = git(&["diff", "--name-only", "--relative", reference])?;
    names.extend(git(&["ls-files", "--others", "--exclude-standard"])?);
    let files: BTreeSet<String> = names.iter().filter(|n| !n.trim().is_empty() && !is_ignored_path(n)).map(|n| slashed(&root.join(n))).collect();
    Ok(Some(files.into_iter().collect()))
}

/// The stack without the frames of the test framework, the JDK and Gradle; at most ten lines.
fn own_frames(stack: &str) -> Vec<&str> {
    const NOISE: [&str; 9] = ["at org.junit.", "at org.opentest4j.", "at java.base/", "at jdk.", "at org.gradle.", "at worker.org.gradle.", "at kotlin.", "at java.", "at sun."];
    stack.lines().filter(|line| !NOISE.iter().any(|prefix| line.trim().starts_with(prefix)) && !line.trim().starts_with("...")).take(10).collect()
}

fn find_root(start: &Path) -> Result<PathBuf, String> {
    let mut dir = Some(PathBuf::from(slashed(start)));
    while let Some(current) = dir {
        if current.join("settings.gradle.kts").exists() || current.join("settings.gradle").exists() {
            return Ok(current);
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    Err("No Gradle project found here or in any folder above. testwise needs a settings.gradle or settings.gradle.kts.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compile_problem_shows_the_compiler_errors_not_the_task_list() {
        let output = "> Task :base:compileJava UP-TO-DATE\ne: file:///x/Banner.kt:3:50 Return type mismatch\n> Task :app:compileKotlin FAILED\n";
        let text = compile_problem(output);
        assert!(text.starts_with("The project does not compile, so no tests ran."));
        assert!(text.contains("Banner.kt:3:50"));
        assert!(!text.contains("UP-TO-DATE"));
    }

    #[test]
    fn without_compiler_lines_the_gradle_explanation_is_shown() {
        let output = "> Task :app:compileKotlin FAILED\n\nFAILURE: Build failed with an exception.\n\n* What went wrong:\nExecution failed for task ':app:compileKotlin'.\n> Boom\n\n* Try:\n> Run with --stacktrace\n";
        let text = compile_problem(output);
        assert!(text.contains("Execution failed for task"), "{text}");
        assert!(!text.contains("--stacktrace"), "{text}");
    }

    #[test]
    fn own_frames_drop_framework_lines() {
        let stack = "org.opentest4j.AssertionFailedError: x\n\tat org.junit.jupiter.api.Assert.fail(A.java:1)\n\tat sample.core.PricingTest.total(PricingTest.kt:16)\n\t... 5 more";
        assert_eq!(own_frames(stack), vec!["org.opentest4j.AssertionFailedError: x", "\tat sample.core.PricingTest.total(PricingTest.kt:16)"]);
    }

    #[test]
    fn finds_the_gradle_root_above_the_start_folder() {
        let base = std::env::temp_dir().join(format!("testwise-root-test-{}", std::process::id()));
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::fs::write(base.join("settings.gradle.kts"), "").unwrap();
        assert_eq!(find_root(&base.join("a/b")).unwrap(), PathBuf::from(slashed(&base)));
        let _ = std::fs::remove_dir_all(base);
    }
}
