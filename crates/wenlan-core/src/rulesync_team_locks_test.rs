// SPDX-License-Identifier: Apache-2.0
//! The team's locks file on its own: read, written whole, and refused when
//! it cannot be trusted.

use super::*;

fn stored(page: &str, heading: &str) -> Stored {
    Stored {
        page: page.into(),
        heading: heading.into(),
        reason: TeamLockReason::Safety,
        by: "member-1".into(),
        at: "2026-12-11T00:00:00Z".into(),
    }
}

#[test]
fn a_missing_locks_file_holds_no_locks() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_locks(&dir.path().join(LOCKS_FILE)), Ok(Vec::new()));
}

/// Written whole, read back the same after a fresh read (as after a
/// restart); no temporary file is left beside it.
#[test]
fn locks_are_written_whole_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOCKS_FILE);
    let locks = vec![
        stored(SPACE, "Never push to main"),
        stored("space-1", "Keys"),
    ];
    write_locks(&path, &locks).unwrap();
    assert_eq!(read_locks(&path), Ok(locks));
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from(LOCKS_FILE)]);
    write_locks(&path, &[]).unwrap();
    assert_eq!(read_locks(&path), Ok(Vec::new()));
    // The key-like check is made when a lock is taken, not on each read: a
    // stricter check later never makes the whole file unreadable.
    let kept = vec![stored(SPACE, "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")];
    write_locks(&path, &kept).unwrap();
    assert_eq!(read_locks(&path), Ok(kept));
}

/// A damaged file, an unknown reason or a lock no release writes is
/// refused, never read as fewer locks.
#[test]
fn a_locks_file_that_cannot_be_trusted_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOCKS_FILE);
    for text in [
        "{ not json",
        r#"{"locks":[{"page":"everyone","heading":"A","reason":"style","by":"m","at":"t"}]}"#,
        r#"{"locks":[{"page":"everyone","heading":"","reason":"safety","by":"m","at":"t"}]}"#,
        r#"{"locks":[{"page":"","heading":"A","reason":"safety","by":"m","at":"t"}]}"#,
        r#"{"locks":[{"page":"everyone","heading":"A\nB","reason":"safety","by":"m","at":"t"}]}"#,
    ] {
        fs::write(&path, text).unwrap();
        assert_eq!(
            read_locks(&path),
            Err(LockRefusal::LocksUnreadable),
            "{text}"
        );
    }
}

#[test]
fn a_heading_is_one_short_line_that_is_not_a_key() {
    assert_eq!(heading_refusal(""), Some(LockRefusal::NoHeading));
    assert_eq!(heading_refusal("  "), Some(LockRefusal::NoHeading));
    assert_eq!(heading_refusal("A\nB"), Some(LockRefusal::HeadingTooLong));
    assert_eq!(
        heading_refusal(&"x".repeat(MAX_HEADING_CHARS + 1)),
        Some(LockRefusal::HeadingTooLong)
    );
    assert_eq!(heading_refusal(&"x".repeat(MAX_HEADING_CHARS)), None);
    assert_eq!(
        heading_refusal("ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        Some(LockRefusal::LooksLikeKey)
    );
    assert_eq!(heading_refusal("Never push to main"), None);
}

/// Only a heading with rules under it counts as a rule group.
#[test]
fn a_heading_with_no_rules_is_no_group() {
    let body = "- Before.\n\n## Never push to main\n- Open a pull request.\n\n## Empty\n";
    assert_eq!(groups_under(body, "Never push to main"), 1);
    assert_eq!(groups_under(body, "Empty"), 0);
    assert_eq!(groups_under(body, "Missing"), 0);
}
