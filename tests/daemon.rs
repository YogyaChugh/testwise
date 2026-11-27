//! The daemon: it starts on first use, stops when idle, and runs identical work from two folders only once.

mod common;

use common::Fixture;
use std::time::{Duration, Instant};

fn wait_until(limit: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

#[test]
fn the_daemon_starts_on_first_use_stops_when_asked_and_stops_when_idle() {
    let fixture = Fixture::new();
    // Stop after about three seconds without a request.
    fixture.write_home_config("idle_minutes = 0.05\n");
    assert!(!fixture.home.daemon_file().exists());

    let (text, code) = fixture.testwise(&["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("queue: 0 running"), "{text}");
    let file = fixture.home.daemon_file();
    assert!(file.exists(), "the first command starts the daemon");
    let address: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(address["token"].as_str().unwrap().len(), 48, "a random token protects the port");

    let (text, _) = fixture.testwise(&["stop"]);
    assert_eq!(text, "stopped the daemon\n");
    assert!(wait_until(Duration::from_secs(10), || !file.exists()), "the daemon file goes away when it stops");
    assert_eq!(fixture.testwise(&["stop"]).0, "no daemon was running\n");

    fixture.testwise(&["status"]);
    assert!(file.exists());
    assert!(wait_until(Duration::from_secs(20), || !file.exists()), "an idle daemon stops by itself");
}

#[test]
fn a_request_with_the_wrong_token_is_refused() {
    use std::io::{Read, Write};
    let fixture = Fixture::new();
    fixture.testwise(&["status"]);
    let address: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(fixture.home.daemon_file()).unwrap()).unwrap();
    let port = address["port"].as_u64().unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    stream.write_all(b"POST /rpc HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer wrong\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 401"), "{reply}");
    fixture.testwise(&["stop"]);
}

#[test]
fn two_folders_asking_for_the_same_tests_run_them_once() {
    let first = Fixture::new();
    let second = first.second_copy();
    first.write_home_config("max_runs = 2\nmin_free_mb = 0\nidle_minutes = 1\n");

    let handles: Vec<_> = [&first, &second]
        .iter()
        .map(|fixture| {
            let root = fixture.root.clone();
            let home = fixture.home.dir.clone();
            std::thread::spawn(move || {
                let output = std::process::Command::new(env!("CARGO_BIN_EXE_testwise"))
                    .args(["test"])
                    .current_dir(root)
                    .env("TESTWISE_HOME", home)
                    .output()
                    .unwrap();
                (String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code())
            })
        })
        .collect();
    let answers: Vec<(String, Option<i32>)> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    for (text, code) in &answers {
        assert_eq!(*code, Some(0), "{text}");
        assert!(text.contains("10 passed"), "{text}");
    }
    let ran: usize = answers.iter().map(|(text, _)| ran_classes(text)).sum();
    assert_eq!(ran, 7, "seven test classes exist and each ran once between the two requests:\n{}\n{}", answers[0].0, answers[1].0);
    first.testwise(&["stop"]);
}

fn ran_classes(text: &str) -> usize {
    let after = text.split("ran ").nth(1).unwrap_or_else(|| panic!("no 'ran' line in:\n{text}"));
    after.split_whitespace().next().unwrap().parse().unwrap()
}
