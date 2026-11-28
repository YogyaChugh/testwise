//! The one testwise process per machine. It listens on the loopback address only, answers requests that carry its
//! token, and stops itself after the idle time. The CLI starts it on first use.

use crate::client;
use crate::config::Settings;
use crate::engine::Engine;
use crate::home::Home;
use crate::protocol::{Answer, Request};
use crate::queue::{available_memory_bytes, total_memory_bytes, QueueScheduler, QueueSettings};
use crate::util::write_atomic;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server};

/// Where the daemon listens and the secret a client must send. Written to `~/.testwise/daemon.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DaemonAddress {
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

struct Shared {
    engine: Engine,
    token: String,
    active: AtomicUsize,
    last_activity: Mutex<Instant>,
    stop: AtomicBool,
}

/// Runs the daemon until it is asked to stop or has been idle long enough.
pub fn serve(home: Home) -> Result<(), String> {
    if client::find_running(&home).is_some() {
        return Ok(()); // another daemon won the race to start
    }
    let settings = Settings::load(&home.config_file());
    let mut queue_settings = QueueSettings::defaults(total_memory_bytes());
    if let Some(max_runs) = settings.max_runs {
        queue_settings.max_runs = max_runs.max(1);
    }
    if let Some(min_free_mb) = settings.min_free_mb {
        queue_settings.min_free_bytes = min_free_mb * 1024 * 1024;
    }
    queue_settings.starve_after = Duration::from_secs(settings.starve_after_seconds);
    let scheduler = Arc::new(QueueScheduler::new(queue_settings, Box::new(available_memory_bytes)));

    let server = Server::http("127.0.0.1:0").map_err(|e| format!("Cannot listen on a local port: {e}"))?;
    let port = server.server_addr().to_ip().map(|address| address.port()).ok_or("The daemon has no port")?;
    let shared = Arc::new(Shared {
        engine: Engine::new(home.clone(), scheduler),
        token: random_token()?,
        active: AtomicUsize::new(0),
        last_activity: Mutex::new(Instant::now()),
        stop: AtomicBool::new(false),
    });
    let address = DaemonAddress { port, token: shared.token.clone(), pid: std::process::id() };
    write_atomic(&home.daemon_file(), serde_json::to_string(&address).unwrap_or_default().as_bytes()).map_err(|e| format!("Cannot write the daemon file: {e}"))?;

    let idle = Duration::from_millis(settings.idle_millis());
    while !shared.stop.load(Ordering::SeqCst) {
        match server.recv_timeout(Duration::from_millis(250)) {
            Ok(Some(request)) => {
                *shared.last_activity.lock().unwrap() = Instant::now();
                let shared = shared.clone();
                std::thread::spawn(move || handle(&shared, request));
            }
            Ok(None) => {
                let quiet = shared.last_activity.lock().unwrap().elapsed() >= idle;
                if quiet && shared.active.load(Ordering::SeqCst) == 0 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    forget_address(&home, &shared.token);
    Ok(())
}

fn handle(shared: &Shared, mut request: tiny_http::Request) {
    let authorized = request.headers().iter().any(|h| h.field.equiv("Authorization") && h.value.as_str() == format!("Bearer {}", shared.token));
    if !authorized {
        let _ = request.respond(Response::from_string("wrong token").with_status_code(401).with_chunked_threshold(usize::MAX));
        return;
    }
    shared.active.fetch_add(1, Ordering::SeqCst);
    let body = match (request.method(), request.url()) {
        // The version lets a client of another version refuse clearly instead of misreading the answers.
        (Method::Post, "/ping") => format!("pong {}", client::VERSION),
        (Method::Post, "/stop") => {
            shared.stop.store(true, Ordering::SeqCst);
            "stopping".to_string()
        }
        (Method::Post, "/rpc") => rpc(shared, &mut request),
        _ => String::new(),
    };
    let json = Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap();
    // Always with a Content-Length: the HTTP server would send an answer of 32 KB or more in chunks otherwise, which
    // testwise 0.1.x clients cannot read.
    let _ = request.respond(Response::from_string(body).with_header(json).with_chunked_threshold(usize::MAX));
    *shared.last_activity.lock().unwrap() = Instant::now();
    shared.active.fetch_sub(1, Ordering::SeqCst);
}

fn rpc(shared: &Shared, request: &mut tiny_http::Request) -> String {
    let mut text = String::new();
    let answer = match request.as_reader().read_to_string(&mut text).map_err(|e| e.to_string()).and_then(|_| serde_json::from_str::<Request>(&text).map_err(|e| e.to_string())) {
        Ok(command) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shared.engine.handle(&command)))
            .unwrap_or_else(|_| Answer::failed("testwise failed inside the daemon. See the daemon.log file in the testwise folder.")),
        Err(message) => Answer::failed(format!("The daemon could not read the request: {message}")),
    };
    serde_json::to_string(&answer).unwrap_or_default()
}

fn forget_address(home: &Home, token: &str) {
    let current = std::fs::read_to_string(home.daemon_file()).ok().and_then(|text| serde_json::from_str::<DaemonAddress>(&text).ok());
    if current.is_some_and(|address| address.token == token) {
        let _ = std::fs::remove_file(home.daemon_file());
    }
}

fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("No random numbers from the operating system: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
