// SPDX-License-Identifier: Apache-2.0
//! Shared browser addresses and private one-time-pass launcher.
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenTarget {
    Page(String),
    Review,
    Search,
    Capture,
    Activity,
    Memories,
    Skills,
    Memory(String),
    Skill(String),
    Rule(String),
    /// One rule change that waits for the person, opened on the Rules page.
    RuleChange(String),
}

impl std::str::FromStr for OpenTarget {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "review" => Ok(Self::Review),
            "search" => Ok(Self::Search),
            "capture" => Ok(Self::Capture),
            "activity" => Ok(Self::Activity),
            "memories" => Ok(Self::Memories),
            "skills" => Ok(Self::Skills),
            _ => match value.split_once('/') {
                Some(("page", id)) if valid_page_id(id) => Ok(Self::Page(id.to_owned())),
                Some(("memory", id)) if valid_page_id(id) => Ok(Self::Memory(id.to_owned())),
                Some(("rule-change", id)) if valid_page_id(id) => {
                    Ok(Self::RuleChange(id.to_owned()))
                }
                Some(("skill", name)) if valid_name(name) => Ok(Self::Skill(name.to_owned())),
                Some(("rule", key)) if valid_name(key) => Ok(Self::Rule(key.to_owned())),
                _ => Err("expected page/<id>, memory/<id>, skill/<name>, rule/<key>, rule-change/<id>, review, search, capture, activity, memories, or skills; IDs use 1–128 ASCII letters, numbers, '.', '_' or '-'; names and keys are 1–512 characters on one line".into()),
            },
        }
    }
}
fn valid_name(value: &str) -> bool {
    let len = value.encode_utf16().count();
    (1..=512).contains(&len) && !value.chars().any(char::is_control)
}

fn encode_fragment(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").expect("writing to a string cannot fail");
        }
    }
    encoded
}
/// A page id as it may appear in an address: 1-128 ASCII letters, digits,
/// '.', '_' or '-'. Nothing in it needs escaping.
fn valid_page_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl OpenTarget {
    fn fragment(&self) -> String {
        match self {
            // Built without parsing, an id that is not a page id opens Home
            // rather than reach the launcher page's markup.
            Self::Page(id) if valid_page_id(id) => format!("#/page/{id}"),
            Self::Page(_) => String::new(),
            Self::Review => "#/review".into(),
            Self::Search => "#/search".into(),
            Self::Capture => "#/capture".into(),
            Self::Activity => "#/activity".into(),
            Self::Memories => "#/memories".into(),
            Self::Skills => "#/skills".into(),
            Self::Memory(id) if valid_page_id(id) => format!("#/memory/{id}"),
            Self::Skill(name) if valid_name(name) => format!("#/skill/{}", encode_fragment(name)),
            Self::Rule(key) if valid_name(key) => format!("#/rule/{}", encode_fragment(key)),
            Self::RuleChange(id) if valid_page_id(id) => format!("#/rule-change/{id}"),
            Self::Memory(_) | Self::Skill(_) | Self::Rule(_) | Self::RuleChange(_) => String::new(),
        }
    }
}
pub fn browser_url(base_url: &str, target: Option<&OpenTarget>) -> String {
    format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        target.map(OpenTarget::fragment).unwrap_or_default()
    )
}
pub fn browser_url_with_pass(base_url: &str, pass: &str, target: Option<&OpenTarget>) -> String {
    format!(
        "{}/?pass={pass}{}",
        base_url.trim_end_matches('/'),
        target.map(OpenTarget::fragment).unwrap_or_default()
    )
}
const BROWSER_WAIT: Duration = Duration::from_secs(60);

/// Unix: the address with the pass never goes on a command line, which
/// other accounts on this computer can read (`/proc/*/cmdline`). It goes in
/// a launcher file only this account can read, the browser opens the file,
/// and the file is removed once the browser read it (at the latest when the
/// pass runs out).
#[cfg(unix)]
pub fn open_with_pass(
    url: &str,
    open: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
) -> std::io::Result<bool> {
    let launcher = Launcher::write(url)?;
    open(launcher.path())?;
    Ok(launcher.remove_once_read(BROWSER_WAIT))
}

/// Hands a launcher (or, on Windows, the address) to the browser. On macOS
/// `open` returns once the browser has it, so a failure (no app for web
/// pages) is seen here and the caller can fall back. Elsewhere `other` opens
/// it without waiting: `xdg-open` may stay running as long as the browser.
pub fn open_launcher(
    path: &std::path::Path,
    other: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = other;
        let status = std::process::Command::new("/usr/bin/open")
            .arg(path)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!("open exited with {status}")))
        }
    }
    #[cfg(not(target_os = "macos"))]
    other(path)
}

/// Windows: the address goes to the browser directly. Another account
/// without administrator rights cannot read this account's process command
/// lines there, so the pass stays with this account.
#[cfg(not(unix))]
pub fn open_with_pass(
    url: &str,
    open: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
) -> std::io::Result<bool> {
    open(std::path::Path::new(url))?;
    Ok(true)
}

/// A small page, in a folder only this account can open (`0700`) and a file
/// only it can read (`0600`), that moves the browser on to the address with
/// the pass. Removed with its folder when dropped.
#[cfg(unix)]
struct Launcher {
    folder: tempfile::TempDir,
    file: std::path::PathBuf,
}

#[cfg(unix)]
impl Launcher {
    fn write(url: &str) -> std::io::Result<Self> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let folder = tempfile::Builder::new().prefix("wenlan-open-").tempdir()?;
        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700))?;
        let file = folder.path().join("open-wenlan.html");
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?;
        // The address is the daemon's own (a loopback host and port) and a
        // hex pass: nothing in it needs escaping.
        write!(
            out,
            "<!doctype html><meta charset=\"utf-8\"><meta name=\"referrer\" content=\"no-referrer\">\
             <meta http-equiv=\"refresh\" content=\"0;url={url}\"><title>Wenlan</title>\
             <p>Opening Wenlan\u{2026}</p>"
        )?;
        out.sync_all()?;
        Ok(Self { folder, file })
    }

    fn path(&self) -> &std::path::Path {
        &self.file
    }

    /// Wait until the browser read the file (its access time moves past the
    /// time it was written), or `limit` passes, then remove it.
    fn remove_once_read(self, limit: Duration) -> bool {
        let started = Instant::now();
        let mut was_read = false;
        while started.elapsed() < limit {
            let read = std::fs::metadata(&self.file)
                .and_then(|meta| Ok(meta.accessed()? > meta.modified()?))
                .unwrap_or(true);
            if read {
                // A moment for the browser to finish with it.
                std::thread::sleep(Duration::from_millis(500));
                was_read = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(self.folder);
        was_read
    }
}

#[cfg(test)]
mod tests {
    /// UX-SKILL-13: the launcher that carries the pass is readable only by
    /// this account, says nothing but where to go, and is gone afterwards.
    #[cfg(unix)]
    #[test]
    fn ux_skill_13_launcher_file_is_owner_only_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        let url = super::browser_url_with_pass("http://127.0.0.1:7878", &"ab".repeat(32), None);
        let launcher = super::Launcher::write(&url).unwrap();
        let file = launcher.path().to_path_buf();
        let folder = file.parent().unwrap().to_path_buf();
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&folder), 0o700);
        let page = std::fs::read_to_string(&file).unwrap();
        assert!(page.contains(&format!("url={url}")), "{page}");
        let started = std::time::Instant::now();
        // This test read the file above, as a browser would.
        assert!(launcher.remove_once_read(std::time::Duration::from_secs(5)));
        assert!(started.elapsed() < std::time::Duration::from_secs(6));
        assert!(!file.exists());
        assert!(!folder.exists());
    }

    #[test]
    fn ux_skill_13_browser_pass_address_opens_the_root_page() {
        assert_eq!(
            super::browser_url_with_pass("http://127.0.0.1:7878/", "ab", None),
            "http://127.0.0.1:7878/?pass=ab"
        );
    }

    /// No browser reads the launcher: `wenlan open` gives up at the limit,
    /// says so, and leaves no folder behind.
    #[cfg(unix)]
    #[test]
    fn a_launcher_nobody_reads_is_removed_when_the_wait_ends() {
        let url = super::browser_url_with_pass("http://127.0.0.1:7878", "ab", None);
        let launcher = super::Launcher::write(&url).unwrap();
        let folder = launcher.path().parent().unwrap().to_path_buf();
        let started = std::time::Instant::now();
        assert!(!launcher.remove_once_read(std::time::Duration::from_secs(1)));
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        assert!(!folder.exists());
    }

    #[test]
    fn ux_cli_17_target_parsing_and_url_fragments() {
        use super::*;
        for (input, fragment) in [
            ("page/abc-1_.", "#/page/abc-1_."),
            ("review", "#/review"),
            ("search", "#/search"),
            ("capture", "#/capture"),
            ("activity", "#/activity"),
            ("memories", "#/memories"),
            ("skills", "#/skills"),
            ("memory/abc-1", "#/memory/abc-1"),
            ("rule-change/ab12", "#/rule-change/ab12"),
            ("skill/a/b", "#/skill/a%2Fb"),
            ("rule/a :\"%中文", "#/rule/a%20%3A%22%25%E4%B8%AD%E6%96%87"),
        ] {
            let target: OpenTarget = input.parse().unwrap();
            assert_eq!(
                browser_url("http://localhost/", Some(&target)),
                format!("http://localhost/{fragment}")
            );
            assert_eq!(
                browser_url_with_pass("http://localhost", "abc", Some(&target)),
                format!("http://localhost/?pass=abc{fragment}")
            );
        }
        for invalid in [
            "page/",
            "page/a/b",
            "page/a?b",
            "page/é",
            "other",
            "memory/a/b",
            "rule-change/a/b",
            "skill/",
            "rule/a\n",
            &format!("page/{}", "a".repeat(129)),
            &format!("skill/{}", "😀".repeat(257)),
        ] {
            assert!(invalid.parse::<OpenTarget>().is_err(), "{invalid}");
        }
        assert!(format!("page/{}", "a".repeat(128))
            .parse::<OpenTarget>()
            .is_ok());
        assert!(format!("skill/{}", "😀".repeat(256))
            .parse::<OpenTarget>()
            .is_ok());
        for target in [
            OpenTarget::Memory("a/b".into()),
            OpenTarget::Skill("\n".into()),
            OpenTarget::Rule(String::new()),
        ] {
            assert_eq!(
                browser_url("http://localhost", Some(&target)),
                "http://localhost/"
            );
        }
        // Built directly, a bad id never reaches the address: Home opens.
        let unparsed = OpenTarget::Page("\"><script>".into());
        assert_eq!(
            browser_url_with_pass("http://localhost", "abc", Some(&unparsed)),
            "http://localhost/?pass=abc"
        );
    }
}
