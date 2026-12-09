// SPDX-License-Identifier: Apache-2.0
//! The menu bar icon's open-in preference is stored by the daemon.

use assert_cmd::Command;
use predicates::prelude::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

fn response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    )
}

fn spawn_stub(responses: Vec<String>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind config stub");
    let base = format!("http://{}", listener.local_addr().expect("stub address"));
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        for response in responses {
            let (stream, _) = listener.accept().expect("accept config request");
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            reader.read_line(&mut request).expect("request line");
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("request header");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().expect("content length");
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).expect("request body");
            request.push_str(&String::from_utf8(body).expect("utf8 body"));
            sent.send(request).expect("record request");
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .expect("write response");
        }
    });
    (base, received)
}

fn cli(base: &str) -> Command {
    let mut command = Command::cargo_bin("wenlan").expect("wenlan binary built");
    command
        .env("WENLAN_NO_AUTOSTART", "1")
        .env("WENLAN_HOST", base);
    command
}

#[test]
fn open_in_without_value_reads_daemon_preference_and_displays_auto_for_null() {
    let (base, requests) = spawn_stub(vec![response(r#"{"open_in":null}"#)]);

    cli(&base)
        .args(["--format", "json", "icon", "open-in"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""open_in": "auto""#));

    let request = requests.recv().unwrap();
    assert!(request.starts_with("GET /api/config "), "{request}");
}

#[test]
fn open_in_value_updates_daemon_config_with_exact_value() {
    let (base, requests) = spawn_stub(vec![response(r#"{"open_in":"app"}"#)]);

    cli(&base)
        .args(["--format", "json", "icon", "open-in", "app"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""open_in": "app""#));

    let request = requests.recv().unwrap();
    assert!(request.starts_with("PUT /api/config "), "{request}");
    assert!(request.contains(r#""open_in":"app""#), "{request}");
}

#[test]
fn open_in_accepts_auto_and_rejects_unknown_values() {
    let (base, requests) = spawn_stub(vec![response(r#"{"open_in":null}"#)]);

    cli(&base)
        .args(["icon", "open-in", "auto"])
        .assert()
        .success();
    assert!(requests.recv().unwrap().contains(r#""open_in":"auto""#));

    cli(&base)
        .args(["icon", "open-in", "browser"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid value"));
}
