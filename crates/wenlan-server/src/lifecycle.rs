// SPDX-License-Identifier: Apache-2.0
//! Cooperative daemon shutdown shared by HTTP and background workers.

use std::time::Duration;
use tokio::sync::watch;

/// Listens on `addr`. On Windows a program Wenlan starts, such as the tray
/// icon, would otherwise inherit the socket and hold the port after Wenlan
/// itself is gone, so the next start finds the port in use.
pub async fn bind_listener(addr: &str) -> std::io::Result<tokio::net::TcpListener> {
    #[cfg(not(windows))]
    {
        tokio::net::TcpListener::bind(addr).await
    }
    #[cfg(windows)]
    {
        // The standard library's sockets are not inherited; tokio's are.
        let listener = std::net::TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        tokio::net::TcpListener::from_std(listener)
    }
}

#[derive(Clone)]
pub struct ShutdownHandle {
    sender: watch::Sender<bool>,
}

impl Default for ShutdownHandle {
    fn default() -> Self {
        let (sender, _receiver) = watch::channel(false);
        Self { sender }
    }
}

impl ShutdownHandle {
    pub fn request(&self) {
        self.sender.send_replace(true);
    }

    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.sender.subscribe()
    }

    pub fn is_requested(&self) -> bool {
        *self.sender.borrow()
    }
}

pub async fn wait_for_shutdown(mut receiver: watch::Receiver<bool>) {
    while !*receiver.borrow() {
        if receiver.changed().await.is_err() {
            break;
        }
    }
}

pub fn shutdown_requested(receiver: &watch::Receiver<bool>) -> bool {
    *receiver.borrow()
}

/// Returns true when shutdown won the race, false when the sleep completed.
pub async fn sleep_or_shutdown(receiver: &mut watch::Receiver<bool>, duration: Duration) -> bool {
    if shutdown_requested(receiver) {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(duration) => false,
        result = receiver.changed() => result.is_err() || shutdown_requested(receiver),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_program_wenlan_started_does_not_hold_its_port() {
        let listener = bind_listener("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut child = if cfg!(windows) {
            let mut ping = std::process::Command::new("ping");
            ping.args(["-n", "30", "127.0.0.1"]);
            ping
        } else {
            let mut sleep = std::process::Command::new("sleep");
            sleep.arg("30");
            sleep
        }
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
        drop(listener);
        let again = bind_listener(&addr).await;
        let _ = child.kill();
        let _ = child.wait();
        again.unwrap();
    }
}
