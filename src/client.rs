//! Talks to the daemon, and starts it first if it is not running. The protocol is plain HTTP on the loopback address.

use crate::daemon::DaemonAddress;
use crate::home::Home;
use crate::protocol::{Answer, Request};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The version of this program, which the daemon must share: the two speak a protocol that may change between versions.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Sends one command to the daemon (starting it if needed) and returns its answer.
pub fn send(home: &Home, request: &Request) -> Result<Answer, String> {
    let (address, version) = match running(home) {
        Some(running) => running,
        None => {
            start_daemon(home)?;
            running(home).ok_or_else(|| format!("The daemon started but does not answer. See {}.", home.daemon_log().display()))?
        }
    };
    if version.as_deref() != Some(VERSION) {
        let theirs = version.map(|v| format!("testwise {v}")).unwrap_or_else(|| "an older testwise".to_string());
        return Err(format!("The running daemon is {theirs}, and this program is testwise {VERSION}. Stop it with `testwise stop` and run the command again."));
    }
    let body = serde_json::to_string(request).map_err(|e| e.to_string())?;
    let (status, reply) = post(&address, "/rpc", &body, None)?;
    if status != 200 {
        return Err(format!("The daemon answered with HTTP status {status}: {}", reply.trim()));
    }
    serde_json::from_str(&reply).map_err(|e| format!("The daemon sent an answer testwise cannot read ({e}). If it is another version of testwise, stop it with `testwise stop` and run the command again."))
}

/// Asks a running daemon to stop. Returns false if there was none.
pub fn stop(home: &Home) -> bool {
    match find_running(home) {
        Some(address) => post(&address, "/stop", "", Some(Duration::from_secs(5))).is_ok(),
        None => false,
    }
}

/// The address of the daemon if one is running and answers, whatever its version.
pub fn find_running(home: &Home) -> Option<DaemonAddress> {
    running(home).map(|(address, _)| address)
}

/// The running daemon and its version. A daemon older than the version check answers a bare `pong`: no version.
fn running(home: &Home) -> Option<(DaemonAddress, Option<String>)> {
    let address: DaemonAddress = serde_json::from_str(&std::fs::read_to_string(home.daemon_file()).ok()?).ok()?;
    let (status, reply) = post(&address, "/ping", "", Some(Duration::from_secs(2))).ok()?;
    if status != 200 {
        return None;
    }
    let version = reply.trim().strip_prefix("pong").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    Some((address, version))
}

fn start_daemon(home: &Home) -> Result<DaemonAddress, String> {
    let program = std::env::current_exe().map_err(|e| format!("Cannot find the testwise program: {e}"))?;
    std::fs::create_dir_all(&home.dir).map_err(|e| format!("Cannot create {}: {e}", home.dir.display()))?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(home.daemon_log()).map_err(|e| format!("Cannot open the daemon log: {e}"))?;
    let mut command = Command::new(program);
    command.arg("daemon").env("TESTWISE_HOME", &home.dir).stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
    detach(&mut command);
    let mut child = command.spawn().map_err(|e| format!("Cannot start the daemon: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(address) = find_running(home) {
            return Ok(address);
        }
        if let Ok(Some(status)) = child.try_wait() {
            if find_running(home).is_none() {
                return Err(format!("The daemon stopped at once ({status}). See {}.", home.daemon_log().display()));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("The daemon did not start in 30 seconds. See {}.", home.daemon_log().display()))
}

/// Keeps the daemon running after the command that started it has ended.
#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    command.creation_flags(DETACHED_PROCESS | crate::util::CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// One HTTP POST with the daemon's token. Returns the status code and the body.
fn post(address: &DaemonAddress, path: &str, body: &str, timeout: Option<Duration>) -> Result<(u16, String), String> {
    let socket = SocketAddr::from((Ipv4Addr::LOCALHOST, address.port));
    let mut stream = match timeout {
        Some(limit) => TcpStream::connect_timeout(&socket, limit),
        None => TcpStream::connect(socket),
    }
    .map_err(|e| e.to_string())?;
    stream.set_read_timeout(timeout).map_err(|e| e.to_string())?;
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        address.token,
        body.len()
    );
    stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(body.as_bytes())).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    parse_response(&raw)
}

/// The status and the body of an HTTP response. A body sent in chunks (`Transfer-Encoding: chunked`, which the HTTP
/// server uses for a large answer unless told not to) is put back together.
fn parse_response(raw: &[u8]) -> Result<(u16, String), String> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("The daemon sent an incomplete answer")?;
    let headers = String::from_utf8_lossy(&raw[..end]);
    let status = headers.split_whitespace().nth(1).and_then(|code| code.parse().ok()).ok_or("The daemon sent no status")?;
    let chunked = headers.lines().skip(1).any(|line| {
        let line = line.to_ascii_lowercase();
        line.starts_with("transfer-encoding:") && line.contains("chunked")
    });
    let body = &raw[end + 4..];
    let body = if chunked { dechunk(body)? } else { body.to_vec() };
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

/// The bytes of a chunked body: each chunk is its size in hex on a line of its own, the bytes, and a line end; size 0 ends it.
fn dechunk(mut body: &[u8]) -> Result<Vec<u8>, String> {
    let broken = || "The daemon sent a broken chunked answer".to_string();
    let mut out = Vec::new();
    loop {
        let line = body.windows(2).position(|w| w == b"\r\n").ok_or_else(broken)?;
        let size_text = String::from_utf8_lossy(&body[..line]);
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| broken())?;
        body = &body[line + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size + 2 || &body[size..size + 2] != b"\r\n" {
            return Err(broken());
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunked_answer_is_put_back_together() {
        // A large answer comes in chunks of 0x2000 bytes: read as it was, the body starts with the number 2000.
        let json = format!("{{\"text\":\"{}\",\"data\":null,\"ok\":true}}", "x".repeat(10_000));
        let (first, rest) = json.as_bytes().split_at(0x2000);
        let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        raw.extend_from_slice(b"2000\r\n");
        raw.extend_from_slice(first);
        raw.extend_from_slice(format!("\r\n{:x}\r\n", rest.len()).as_bytes());
        raw.extend_from_slice(rest);
        raw.extend_from_slice(b"\r\n0\r\n\r\n");
        let (status, body) = parse_response(&raw).unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, json);
        let answer: Answer = serde_json::from_str(&body).unwrap();
        assert_eq!(answer.text.len(), 10_000);
    }

    #[test]
    fn a_plain_answer_is_read_as_it_is_and_a_broken_one_is_an_error() {
        assert_eq!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npong").unwrap(), (200, "pong".to_string()));
        assert_eq!(parse_response(b"HTTP/1.1 401 Unauthorized\r\n\r\nwrong token").unwrap().0, 401);
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nshort").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK").is_err());
    }
}
