//! The queue: one per machine. A job from a folder waits until a slot is free and memory is above the threshold.
//! A newer job from the same folder replaces an older one that has not started. A fingerprint some job is already
//! running is not run twice.

use crate::results::ClassResult;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A request that a newer one from the same folder replaced before it started.
#[derive(Debug)]
pub struct Superseded;

/// What the engine asks of the queue: a turn to work, and a way to avoid running one test twice at the same time.
pub trait Scheduler: Send + Sync {
    /// Runs `job` when the machine has room. Returns `Err(Superseded)` without running it if a newer job replaced it.
    fn submit(&self, folder: &str, description: &str, job: &mut dyn FnMut()) -> Result<(), Superseded>;

    /// Declares that the caller is about to run tests with these fingerprints. The ones someone else is already running
    /// come back in `waiting`; the caller waits for those instead of running them again.
    fn claim(&self, fingerprints: &[String]) -> Claim;

    /// Tells everyone waiting on `fingerprint` how the run went. `None` means it produced no result.
    fn complete(&self, fingerprint: &str, result: Option<ClassResult>);

    fn status(&self) -> Option<QueueStatus>;
}

/// The result of one test run that others may wait for.
#[derive(Default)]
pub struct Slot {
    result: Mutex<Option<Option<ClassResult>>>,
    ready: Condvar,
}

impl Slot {
    pub fn wait(&self) -> Option<ClassResult> {
        let mut guard = self.result.lock().unwrap();
        while guard.is_none() {
            guard = self.ready.wait(guard).unwrap();
        }
        guard.clone().flatten()
    }

    fn fill(&self, result: Option<ClassResult>) {
        *self.result.lock().unwrap() = Some(result);
        self.ready.notify_all();
    }
}

pub struct Claim {
    pub owned: Vec<String>,
    pub waiting: BTreeMap<String, Arc<Slot>>,
}

/// No queue: every job runs at once on the calling thread and every fingerprint is the caller's own.
pub struct DirectScheduler;

impl Scheduler for DirectScheduler {
    fn submit(&self, _folder: &str, _description: &str, job: &mut dyn FnMut()) -> Result<(), Superseded> {
        job();
        Ok(())
    }

    fn claim(&self, fingerprints: &[String]) -> Claim {
        Claim { owned: fingerprints.to_vec(), waiting: BTreeMap::new() }
    }

    fn complete(&self, _fingerprint: &str, _result: Option<ClassResult>) {}

    fn status(&self) -> Option<QueueStatus> {
        None
    }
}

/// How the queue decides when a job may start.
#[derive(Clone, Debug)]
pub struct QueueSettings {
    /// The most jobs running at once. The default is one per 4 GB of the machine's memory, and at least one.
    pub max_runs: usize,
    /// A job starts only while at least this much memory is free.
    pub min_free_bytes: u64,
    /// If nothing is running and memory is still short after this long, the next job starts anyway: waiting longer
    /// would not free any memory, because testwise is not the one using it.
    pub starve_after: Duration,
}

impl QueueSettings {
    /// The defaults of the design: three free gigabytes, one running job per four gigabytes of memory.
    pub fn defaults(total_memory_bytes: u64) -> QueueSettings {
        const GIGABYTE: u64 = 1024 * 1024 * 1024;
        QueueSettings { max_runs: ((total_memory_bytes / (4 * GIGABYTE)) as usize).max(1), min_free_bytes: 3 * GIGABYTE, starve_after: Duration::from_secs(60) }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct QueueEntry {
    pub folder: String,
    pub description: String,
    pub seconds: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct QueueStatus {
    pub running: Vec<QueueEntry>,
    pub waiting: Vec<QueueEntry>,
    pub max_runs: usize,
    pub min_free_megabytes: u64,
    pub free_megabytes: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Waiting,
    Started,
    Superseded,
}

struct Ticket {
    folder: String,
    description: String,
    since: Instant,
    turn: Turn,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    waiting: Vec<u64>,
    running: Vec<u64>,
    tickets: BTreeMap<u64, Ticket>,
    in_flight: BTreeMap<String, Arc<Slot>>,
}

pub struct QueueScheduler {
    settings: QueueSettings,
    free_memory: Box<dyn Fn() -> u64 + Send + Sync>,
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl QueueScheduler {
    pub fn new(settings: QueueSettings, free_memory: Box<dyn Fn() -> u64 + Send + Sync>) -> QueueScheduler {
        QueueScheduler { settings, free_memory, inner: Mutex::new(Inner::default()), changed: Condvar::new() }
    }

    /// Starts waiting jobs, oldest first, while there is a free slot and enough memory.
    fn start_what_fits(&self, inner: &mut Inner) {
        while inner.running.len() < self.settings.max_runs {
            let Some(&next) = inner.waiting.first() else { return };
            let waited = inner.tickets[&next].since.elapsed();
            let enough_memory = (self.free_memory)() >= self.settings.min_free_bytes;
            let starved = inner.running.is_empty() && waited >= self.settings.starve_after;
            if !enough_memory && !starved {
                return;
            }
            inner.waiting.remove(0);
            inner.running.push(next);
            inner.tickets.get_mut(&next).unwrap().turn = Turn::Started;
            self.changed.notify_all();
        }
    }
}

impl Scheduler for QueueScheduler {
    fn submit(&self, folder: &str, description: &str, job: &mut dyn FnMut()) -> Result<(), Superseded> {
        let mine;
        {
            let mut inner = self.inner.lock().unwrap();
            mine = inner.next_id;
            inner.next_id += 1;
            let older: Vec<u64> = inner.waiting.iter().copied().filter(|id| inner.tickets[id].folder == folder).collect();
            for id in older {
                inner.waiting.retain(|waiting| *waiting != id);
                inner.tickets.get_mut(&id).unwrap().turn = Turn::Superseded;
            }
            inner.tickets.insert(mine, Ticket { folder: folder.to_string(), description: description.to_string(), since: Instant::now(), turn: Turn::Waiting });
            inner.waiting.push(mine);
            self.changed.notify_all();
            self.start_what_fits(&mut inner);
            // Wake once a second so a change in free memory is noticed even when no other job moves.
            while inner.tickets[&mine].turn == Turn::Waiting {
                let (guard, _) = self.changed.wait_timeout(inner, Duration::from_secs(1)).unwrap();
                inner = guard;
                self.start_what_fits(&mut inner);
            }
            if inner.tickets[&mine].turn == Turn::Superseded {
                inner.tickets.remove(&mine);
                return Err(Superseded);
            }
        }
        job();
        let mut inner = self.inner.lock().unwrap();
        inner.running.retain(|id| *id != mine);
        inner.tickets.remove(&mine);
        self.start_what_fits(&mut inner);
        Ok(())
    }

    fn claim(&self, fingerprints: &[String]) -> Claim {
        let mut inner = self.inner.lock().unwrap();
        let mut claim = Claim { owned: Vec::new(), waiting: BTreeMap::new() };
        for fingerprint in fingerprints {
            if let Some(slot) = inner.in_flight.get(fingerprint) {
                claim.waiting.insert(fingerprint.clone(), slot.clone());
            } else {
                inner.in_flight.insert(fingerprint.clone(), Arc::new(Slot::default()));
                claim.owned.push(fingerprint.clone());
            }
        }
        claim
    }

    fn complete(&self, fingerprint: &str, result: Option<ClassResult>) {
        let slot = self.inner.lock().unwrap().in_flight.remove(fingerprint);
        if let Some(slot) = slot {
            slot.fill(result);
        }
    }

    fn status(&self) -> Option<QueueStatus> {
        let inner = self.inner.lock().unwrap();
        let entry = |id: &u64| {
            let ticket = &inner.tickets[id];
            QueueEntry { folder: ticket.folder.clone(), description: ticket.description.clone(), seconds: ticket.since.elapsed().as_secs() }
        };
        const MEGABYTE: u64 = 1024 * 1024;
        Some(QueueStatus {
            running: inner.running.iter().map(entry).collect(),
            waiting: inner.waiting.iter().map(entry).collect(),
            max_runs: self.settings.max_runs,
            min_free_megabytes: self.settings.min_free_bytes / MEGABYTE,
            free_megabytes: (self.free_memory)() / MEGABYTE,
        })
    }
}

/// Memory the operating system could give a new program right now, in bytes.
pub fn available_memory_bytes() -> u64 {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    system.available_memory()
}

pub fn total_memory_bytes() -> u64 {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    system.total_memory()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn settings(max_runs: usize, min_free: u64, starve_ms: u64) -> QueueSettings {
        QueueSettings { max_runs, min_free_bytes: min_free, starve_after: Duration::from_millis(starve_ms) }
    }

    fn queue(max_runs: usize, free: Arc<AtomicUsize>, min_free: u64, starve_ms: u64) -> Arc<QueueScheduler> {
        Arc::new(QueueScheduler::new(settings(max_runs, min_free, starve_ms), Box::new(move || free.load(Ordering::SeqCst) as u64)))
    }

    #[test]
    fn at_most_max_runs_jobs_run_at_once() {
        let queue = queue(2, Arc::new(AtomicUsize::new(1000)), 0, 60_000);
        let running = Arc::new(AtomicUsize::new(0));
        let highest = Arc::new(AtomicUsize::new(0));
        let handles: Vec<_> = (0..5)
            .map(|i| {
                let (queue, running, highest) = (queue.clone(), running.clone(), highest.clone());
                std::thread::spawn(move || {
                    queue
                        .submit(&format!("/folder{i}"), "test", &mut || {
                            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                            highest.fetch_max(now, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_millis(80));
                            running.fetch_sub(1, Ordering::SeqCst);
                        })
                        .unwrap();
                })
            })
            .collect();
        handles.into_iter().for_each(|h| h.join().unwrap());
        assert_eq!(highest.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_job_waits_while_memory_is_short_and_starts_when_it_is_freed() {
        let free = Arc::new(AtomicUsize::new(10));
        let queue = queue(1, free.clone(), 100, 60_000);
        let started = Arc::new(AtomicBool::new(false));
        let handle = {
            let (queue, started) = (queue.clone(), started.clone());
            std::thread::spawn(move || queue.submit("/f", "test", &mut || started.store(true, Ordering::SeqCst)).unwrap())
        };
        std::thread::sleep(Duration::from_millis(300));
        assert!(!started.load(Ordering::SeqCst), "must not start with too little free memory");
        assert_eq!(queue.status().unwrap().waiting.len(), 1);
        free.store(500, Ordering::SeqCst);
        handle.join().unwrap();
        assert!(started.load(Ordering::SeqCst));
    }

    #[test]
    fn with_nothing_running_a_starved_job_starts_anyway() {
        let queue = queue(1, Arc::new(AtomicUsize::new(0)), 100, 200);
        let started = AtomicBool::new(false);
        queue.submit("/f", "test", &mut || started.store(true, Ordering::SeqCst)).unwrap();
        assert!(started.load(Ordering::SeqCst));
    }

    #[test]
    fn a_newer_job_from_the_same_folder_replaces_one_that_has_not_started() {
        let queue = queue(1, Arc::new(AtomicUsize::new(1000)), 0, 60_000);
        let release = Arc::new(AtomicBool::new(false));
        let blocker = {
            let (queue, release) = (queue.clone(), release.clone());
            std::thread::spawn(move || {
                queue.submit("/other", "long", &mut || while !release.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(10)) }).unwrap()
            })
        };
        std::thread::sleep(Duration::from_millis(150));
        let old = {
            let queue = queue.clone();
            std::thread::spawn(move || queue.submit("/mine", "old", &mut || panic!("the replaced job must not run")))
        };
        std::thread::sleep(Duration::from_millis(150));
        let new_ran = Arc::new(AtomicBool::new(false));
        let new = {
            let (queue, new_ran) = (queue.clone(), new_ran.clone());
            std::thread::spawn(move || queue.submit("/mine", "new", &mut || new_ran.store(true, Ordering::SeqCst)))
        };
        assert!(old.join().unwrap().is_err(), "the old job is told it was replaced");
        release.store(true, Ordering::SeqCst);
        blocker.join().unwrap();
        assert!(new.join().unwrap().is_ok());
        assert!(new_ran.load(Ordering::SeqCst));
    }

    #[test]
    fn a_fingerprint_being_run_is_waited_for_not_run_twice() {
        let queue = queue(2, Arc::new(AtomicUsize::new(1000)), 0, 60_000);
        let first = queue.claim(&["fp1".to_string(), "fp2".to_string()]);
        assert_eq!(first.owned, vec!["fp1", "fp2"]);
        let second = queue.claim(&["fp2".to_string(), "fp3".to_string()]);
        assert_eq!(second.owned, vec!["fp3"]);
        let slot = second.waiting["fp2"].clone();
        let waiter = std::thread::spawn(move || slot.wait());
        std::thread::sleep(Duration::from_millis(50));
        queue.complete("fp2", Some(ClassResult { test_class: "a.B".into(), cases: vec![], flaky_cases: vec![] }));
        assert_eq!(waiter.join().unwrap().unwrap().test_class, "a.B");
        // Once finished, the fingerprint can be claimed again.
        assert_eq!(queue.claim(&["fp2".to_string()]).owned, vec!["fp2"]);
    }

    #[test]
    fn a_failed_owner_wakes_the_waiters_with_nothing() {
        let queue = queue(2, Arc::new(AtomicUsize::new(1000)), 0, 60_000);
        queue.claim(&["fp".to_string()]);
        let slot = queue.claim(&["fp".to_string()]).waiting["fp"].clone();
        queue.complete("fp", None);
        assert!(slot.wait().is_none());
    }
}
