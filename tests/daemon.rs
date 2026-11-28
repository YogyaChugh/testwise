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

#[test]
fn a_large_answer_comes_back_whole_through_the_daemon() {
    // An answer of 32 KB or more used to come in chunks, which the client read as the number 2000 (the size of the first chunk).
    let fixture = Fixture::new();
    fixture.write(
        "app/src/test/kotlin/sample/app/LoudTest.kt",
        "package sample.app\n\nimport org.junit.jupiter.api.Test\n\nclass LoudTest {\n    @Test\n    fun talksALot() {\n        println(\"x\".repeat(50_000))\n        error(\"loud\")\n    }\n}\n",
    );
    let (json, code) = fixture.testwise(&["test", "--json"]);
    assert_eq!(code, 1, "{json}");
    let summary: serde_json::Value = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}:\n{json}"));
    let run = summary["run"].as_str().unwrap().to_string();
    let failure = summary["failures"].as_array().unwrap().iter().find(|f| f["test"].as_str().unwrap().starts_with("LoudTest")).unwrap();
    let id = failure["id"].as_str().unwrap().to_string();

    let (log, code) = fixture.testwise(&["log", &run, &id]);
    assert_eq!(code, 0, "{}", &log[..log.len().min(500)]);
    // testwise keeps the first 20,000 characters of a test's output; the answer carries them as text and as data, over 32 KB.
    assert!(log.contains(&"x".repeat(20_000)), "the whole output came back: {} bytes", log.len());
    fixture.testwise(&["stop"]);
}

/// A daemon stand-in on a local port: it answers every request with `answer(path)`, and is named in the daemon file of `home`.
fn fake_daemon(home: &std::path::Path, answer: fn(&str) -> (u16, String)) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(home.join("daemon.json"), format!("{{\"port\":{port},\"token\":\"fake\",\"pid\":0}}")).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let mut length = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let (status, text) = answer(&path);
            let reply = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            let _ = reader.into_inner().write_all(reply.as_bytes());
        }
    });
}

#[test]
fn a_daemon_of_another_version_is_refused_with_a_clear_message() {
    let fixture = Fixture::new();
    // A daemon from before the version check answers a bare "pong".
    fake_daemon(&fixture.home.dir, |path| if path == "/ping" { (200, "pong".to_string()) } else { (200, "2000".to_string()) });
    let (text, code) = fixture.testwise(&["status"]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!("The running daemon is an older testwise, and this program is testwise {}. Stop it with `testwise stop`", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
}

#[test]
fn a_daemon_that_answers_busy_gets_a_clear_message() {
    let fixture = Fixture::new();
    fake_daemon(&fixture.home.dir, |path| if path == "/ping" { (200, format!("pong {}", env!("CARGO_PKG_VERSION"))) } else { (503, "busy".to_string()) });
    let (text, code) = fixture.testwise(&["status"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("The daemon answered with HTTP status 503: busy"), "{text}");
}

fn ran_classes(text: &str) -> usize {
    let after = text.split("ran ").nth(1).unwrap_or_else(|| panic!("no 'ran' line in:\n{text}"));
    after.split_whitespace().next().unwrap().parse().unwrap()
}
