//! Talks to the daemon, and starts it first if it is not running. The protocol is plain HTTP on the loopback address.

use crate::daemon::DaemonAddress;
use crate::home::Home;
use crate::protocol::{Answer, Request};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Sends one command to the daemon (starting it if needed) and returns its answer.
pub fn send(home: &Home, request: &Request) -> Result<Answer, String> {
    let address = match find_running(home) {
        Some(address) => address,
        None => start_daemon(home)?,
    };
    let body = serde_json::to_string(request).map_err(|e| e.to_string())?;
    let (_, reply) = post(&address, "/rpc", &body, None)?;
    serde_json::from_str(&reply).map_err(|e| format!("The daemon sent something testwise cannot read: {e}"))
}

/// Asks a running daemon to stop. Returns false if there was none.
pub fn stop(home: &Home) -> bool {
    match find_running(home) {
        Some(address) => post(&address, "/stop", "", Some(Duration::from_secs(5))).is_ok(),
        None => false,
    }
}

/// The address of the daemon if one is running and answers.
pub fn find_running(home: &Home) -> Option<DaemonAddress> {
    let address: DaemonAddress = serde_json::from_str(&std::fs::read_to_string(home.daemon_file()).ok()?).ok()?;
    let alive = post(&address, "/ping", "", Some(Duration::from_secs(2))).is_ok_and(|(status, _)| status == 200);
    alive.then_some(address)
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
    let text = String::from_utf8_lossy(&raw);
    let (headers, reply) = text.split_once("\r\n\r\n").ok_or("The daemon sent an incomplete answer")?;
    let status = headers.split_whitespace().nth(1).and_then(|code| code.parse().ok()).ok_or("The daemon sent no status")?;
    Ok((status, reply.to_string()))
}
