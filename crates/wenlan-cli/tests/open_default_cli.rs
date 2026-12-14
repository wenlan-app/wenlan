// SPDX-License-Identifier: Apache-2.0
//! `wenlan open --default` saves where Wenlan opens, in the daemon's config.

use assert_cmd::Command;
use predicates::prelude::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

/// What the saved default is about: the icon people click, named per platform.
const ICON: &str = if cfg!(target_os = "macos") {
    "menu bar icon"
} else {
    "tray icon"
};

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
fn default_web_saves_the_exact_value_and_says_where_wenlan_opens() {
    let (base, requests) = spawn_stub(vec![response(r#"{"open_in":"web"}"#)]);

    cli(&base)
        .args(["--format", "table", "open", "--default", "web"])
        .assert()
        .success()
        .stdout(format!(
            "The {ICON} will open Wenlan in your browser from now on.\n"
        ));

    let request = requests.recv().unwrap();
    assert!(request.starts_with("PUT /api/config "), "{request}");
    assert!(request.contains(r#""open_in":"web""#), "{request}");
}

#[test]
fn default_app_in_json_reports_the_saved_value() {
    let (base, requests) = spawn_stub(vec![response(r#"{"open_in":"app"}"#)]);

    cli(&base)
        .args(["--format", "json", "open", "--default", "app"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""open_in": "app""#));

    let request = requests.recv().unwrap();
    assert!(request.starts_with("PUT /api/config "), "{request}");
    assert!(request.contains(r#""open_in":"app""#), "{request}");
}

#[test]
fn default_auto_clears_the_choice_and_rejects_unknown_values() {
    let (base, requests) = spawn_stub(vec![response(r#"{"open_in":null}"#)]);

    cli(&base)
        .args(["--format", "table", "open", "--default", "auto"])
        .assert()
        .success()
        .stdout(format!(
            "The {ICON} will open Wenlan in the desktop app when it is installed, otherwise in your browser.\n"
        ));
    assert!(requests.recv().unwrap().contains(r#""open_in":"auto""#));

    cli(&base)
        .args(["open", "--default", "browser"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid value"));
}

#[test]
fn default_cannot_be_combined_with_a_page_to_open() {
    cli("http://127.0.0.1:9")
        .args(["open", "--default", "web", "--target", "review"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}
