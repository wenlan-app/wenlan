// SPDX-License-Identifier: Apache-2.0
//! A tiny scripted HTTP stub standing in for the daemon.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{self, Receiver};
use std::thread;

/// Serve one JSON response per `(request line, body)` route, in any order,
/// then stop. A request line is `"GET /api/pages/x"`, and one
/// that ends in `*` answers every request that starts so. Returns the base URL
/// plus a channel of `(request line, request body)` for each request served.
/// A health request beyond the listed ones is answered too, without taking a
/// turn or being sent on: a command asks it to find the person's key.
pub fn spawn_stub(routes: Vec<(&'static str, String)>) -> (String, Receiver<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub");
    let base = format!("http://{}", listener.local_addr().expect("stub address"));
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        let mut health_turns = routes
            .iter()
            .filter(|(route, _)| *route == "GET /api/health")
            .count();
        let mut turns = routes.len();
        while turns > 0 {
            let (stream, _) = listener.accept().expect("accept request");
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader
                .read_line(&mut request_line)
                .expect("read request line");
            let request_line = request_line.trim_end().to_string();
            let mut content_length = 0usize;
            let mut headers = std::collections::HashMap::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("read header");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
                if let Some((name, value)) = line.trim_end().split_once(':') {
                    headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).expect("read request body");
            let route = request_line
                .strip_suffix(" HTTP/1.1")
                .unwrap_or(&request_line);
            let extra = route == "GET /api/health" && health_turns == 0;
            if !extra {
                turns -= 1;
                if route == "GET /api/health" {
                    health_turns -= 1;
                }
            }
            let is_for = |known: &str| match known.strip_suffix('*') {
                Some(start) => route.starts_with(start),
                None => known == route,
            };
            let (mut status, mut payload) = match routes.iter().find(|(r, _)| is_for(r)) {
                // A payload starting with `404:`, `409:` or `422:` is answered as a refusal.
                Some((_, payload)) => {
                    if let Some(refusal) = payload.strip_prefix("404:") {
                        ("404 Not Found", refusal.to_string())
                    } else if let Some(refusal) = payload.strip_prefix("409:") {
                        ("409 Conflict", refusal.to_string())
                    } else if let Some(refusal) = payload.strip_prefix("422:") {
                        ("422 Unprocessable Entity", refusal.to_string())
                    } else {
                        ("200 OK", payload.clone())
                    }
                }
                None => ("404 Not Found", "{\"error\":\"no such route\"}".to_string()),
            };
            if let Some(requirement) = payload.strip_prefix("AUTH403 ") {
                let mut parts = requirement.splitn(3, ' ');
                let header = parts.next().unwrap_or_default().to_ascii_lowercase();
                let expected = parts.next().unwrap_or_default();
                let success_payload = parts.next().unwrap_or_default();
                if headers.get(&header).map(String::as_str) != Some(expected) {
                    status = "403 Forbidden";
                    payload = "{\"error\":\"the stub requires auth\"}".to_string();
                } else {
                    payload = success_payload.to_string();
                }
            }
            if let Some(requirement) = payload.strip_prefix("AUTHFAIL ") {
                let mut parts = requirement.splitn(2, ' ');
                let header = parts.next().unwrap_or_default().to_ascii_lowercase();
                let expected = parts.next().unwrap_or_default();
                status = if headers.get(&header).map(String::as_str) == Some(expected) {
                    "403 Forbidden"
                } else {
                    "400 Bad Request"
                };
                payload = "{\"error\":\"the stub requires auth\"}".to_string();
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            // Record the request before answering it. The command under test
            // exits as soon as it has read the response, and its test then reads
            // this channel without waiting; recorded after the write, a request
            // the command already got its answer for could still be missing.
            if !extra {
                let _ = sent.send((
                    route.to_string(),
                    String::from_utf8_lossy(&body).into_owned(),
                ));
            }
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .expect("write response");
        }
    });
    (base, received)
}

/// What AI tools set in every command they run. The commands that take the
/// person's yes refuse there, and an AI tool may be running these tests.
#[allow(dead_code)]
pub fn outside_ai_tools(command: &mut assert_cmd::Command) {
    for name in [
        "CLAUDECODE",
        "CODEX_SANDBOX",
        "CODEX_CI",
        "CURSOR_AGENT",
        "GEMINI_CLI",
    ] {
        command.env_remove(name);
    }
}

/// What the person sees when they run `cmd` with `args` in a terminal of their
/// own and type `typed`.
#[cfg(unix)]
#[allow(dead_code)]
pub fn in_terminal(cmd: &assert_cmd::Command, args: &[&str], typed: &str) -> String {
    use std::io::Write as _;
    use std::process::Stdio;
    let quote = |text: &std::ffi::OsStr| format!("'{}'", text.to_string_lossy());
    let mut line = String::from(
        "env -u WENLAN_SESSION -u CODEX_THREAD_ID -u WENLAN_SPACE -u WENLAN_AGENT_NAME \
         -u CLAUDECODE -u CODEX_SANDBOX -u CODEX_CI -u CURSOR_AGENT -u GEMINI_CLI ",
    );
    for (key, value) in cmd.get_envs() {
        if let Some(value) = value {
            line.push_str(&format!("{}={} ", key.to_string_lossy(), quote(value)));
        }
    }
    line.push_str(&quote(cmd.get_program()));
    for arg in args {
        line.push_str(&format!(" '{arg}'"));
    }
    // Linux's `script` takes the command with -c; the others take it last.
    let args: &[&str] = if cfg!(target_os = "linux") {
        &["-qec", &line, "/dev/null"]
    } else {
        &["-q", "/dev/null", "sh", "-c", &line]
    };
    let mut script = std::process::Command::new("script")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut keys = script.stdin.take().unwrap();
    keys.write_all(typed.as_bytes()).unwrap();
    let output = script.wait_with_output().unwrap();
    drop(keys);
    String::from_utf8_lossy(&output.stdout).into_owned()
}
