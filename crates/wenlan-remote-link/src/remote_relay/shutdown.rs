// SPDX-License-Identifier: Apache-2.0
//! PID reuse safe ownership receipts for the daemon's sidecar process.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;
use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub started_at: u64,
    pub(crate) executable: String,
    pub(crate) args_fingerprint: String,
}

impl ProcessIdentity {
    pub fn capture(pid: u32) -> Option<Self> {
        let pid = Pid::from_u32(pid);
        let mut system = System::new();
        refresh_identity_process(&mut system, pid);
        Self::from_process(pid.as_u32(), system.process(pid)?)
    }

    pub(crate) fn from_process(pid: u32, process: &Process) -> Option<Self> {
        let started_at = process.start_time();
        let executable = process.exe()?.to_string_lossy().into_owned();
        let args_fingerprint = command_fingerprint(pid, process)?;
        (started_at != 0 && !executable.is_empty()).then_some(Self {
            pid,
            started_at,
            executable,
            args_fingerprint,
        })
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.pid != 0
            && self.started_at != 0
            && !self.executable.is_empty()
            && self.args_fingerprint.len() == 64
            && self
                .args_fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
    }

    pub(crate) fn identity_key(&self) -> String {
        serde_json::to_string(self).expect("process identity serialization is infallible")
    }

    fn matches_process(&self, process: &Process) -> bool {
        let Some(executable) = process.exe() else {
            return false;
        };
        let Some(args_fingerprint) = command_fingerprint(self.pid, process) else {
            return false;
        };
        self.matches_fingerprint(
            process.start_time(),
            &executable.to_string_lossy(),
            &args_fingerprint,
        )
    }

    fn matches_fingerprint(
        &self,
        started_at: u64,
        executable: &str,
        args_fingerprint: &str,
    ) -> bool {
        started_at == self.started_at
            && executable == self.executable
            && args_fingerprint == self.args_fingerprint
    }

    pub fn kill_if_same_blocking(&self) -> bool {
        let pid = Pid::from_u32(self.pid);
        let mut system = System::new();
        refresh_identity_process(&mut system, pid);
        let Some(process) = system.process(pid) else {
            return true;
        };
        if !self.matches_process(process) || is_zombie(process) {
            return true;
        }
        if !process.kill() {
            return false;
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            refresh_identity_process(&mut system, pid);
            if system
                .process(pid)
                .is_none_or(|current| !self.matches_process(current) || is_zombie(current))
            {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A killed process whose parent has not reaped it yet stays in Linux `/proc`
/// as a zombie with its old identity. It runs no code, so it counts as stopped.
pub(crate) fn is_zombie(process: &sysinfo::Process) -> bool {
    process.status() == sysinfo::ProcessStatus::Zombie
}

pub(crate) fn refresh_identity_process(system: &mut System, pid: Pid) {
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::everything().without_tasks(),
    );
}

fn command_fingerprint(pid: u32, process: &Process) -> Option<String> {
    let args: Vec<_> = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if !args.is_empty() {
        return Some(hash_args(&args));
    }
    #[cfg(target_os = "linux")]
    {
        let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let args: Vec<_> = bytes
            .split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect();
        (!args.is_empty()).then(|| hash_args(&args))
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::c_void;
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        let mut size = 0;
        // SAFETY: the first sysctl call only asks for the required buffer size.
        let sized = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if sized != 0 || size < std::mem::size_of::<libc::c_int>() {
            return None;
        }
        let mut bytes = vec![0u8; size];
        // SAFETY: bytes is writable for `size` bytes and sysctl updates `size`.
        let loaded = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                bytes.as_mut_ptr().cast::<c_void>(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if loaded != 0 || size > bytes.len() {
            return None;
        }
        bytes.truncate(size);
        // SAFETY: size check above guarantees the argc field is present.
        let argc = unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<libc::c_int>()) };
        if !(1..=4096).contains(&argc) {
            return None;
        }
        let mut cursor = std::mem::size_of::<libc::c_int>();
        let executable_end = bytes[cursor..].iter().position(|byte| *byte == 0)? + cursor;
        cursor = executable_end + 1;
        while bytes.get(cursor) == Some(&0) {
            cursor += 1;
        }
        let mut args = Vec::with_capacity(argc as usize);
        for _ in 0..argc {
            let end = bytes[cursor..].iter().position(|byte| *byte == 0)? + cursor;
            args.push(String::from_utf8_lossy(&bytes[cursor..end]).into_owned());
            cursor = end + 1;
        }
        (!args.iter().any(String::is_empty)).then(|| hash_args(&args))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

fn hash_args(args: &[String]) -> String {
    let serialized = serde_json::to_vec(args).expect("argument serialization is infallible");
    format!("{:x}", Sha256::digest(serialized))
}

impl std::fmt::Debug for ProcessIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProcessIdentity")
            .field("pid", &self.pid)
            .field("started_at", &self.started_at)
            .field("process", &"[redacted]")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::{hash_args, ProcessIdentity};

    #[test]
    fn same_pid_and_second_with_a_different_command_is_not_owned() {
        let expected = ProcessIdentity {
            pid: 42,
            started_at: 1_800_000_000,
            executable: "/usr/bin/wenlan-mcp".into(),
            args_fingerprint: hash_args(&["wenlan-mcp".into(), "serve".into()]),
        };

        assert!(!expected.matches_fingerprint(
            1_800_000_000,
            "/usr/bin/other",
            &hash_args(&["other".into(), "serve".into()]),
        ));
        assert!(!expected.matches_fingerprint(
            1_800_000_000,
            "/usr/bin/wenlan-mcp",
            &hash_args(&["wenlan-mcp".into(), "different".into()]),
        ));
        assert!(expected.matches_fingerprint(
            1_800_000_000,
            "/usr/bin/wenlan-mcp",
            &hash_args(&["wenlan-mcp".into(), "serve".into()]),
        ));
    }

    #[test]
    fn current_process_command_fingerprint_can_be_rechecked() {
        let identity = ProcessIdentity::capture(std::process::id()).unwrap();
        assert!(identity.is_valid());
        let pid = sysinfo::Pid::from_u32(identity.pid);
        let mut system = sysinfo::System::new();
        super::refresh_identity_process(&mut system, pid);
        let process = system.process(pid).unwrap();
        assert!(!process.cmd().is_empty());
        assert!(identity.matches_process(process));
    }
}
