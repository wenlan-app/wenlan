// SPDX-License-Identifier: Apache-2.0
use std::path::Path;

use crate::format::page::{Basis, Citation, Locator, PageFile};
use crate::version::{self, Author, AuthorKind, PageVersion, VersionMeta};

fn meta(parent: Option<&str>, body: &str, member: &str, ts: &str) -> VersionMeta {
    VersionMeta {
        parent: parent.map(str::to_string),
        merged: Vec::new(),
        body_digest: version::body_digest(body),
        author: Author {
            member: member.to_string(),
            kind: AuthorKind::Person,
            agent: None,
        },
        ts: ts.to_string(),
        archived: false,
        locked: false,
        proposal: false,
        decides: None,
        device: None,
        stay: None,
    }
}

fn page(id: &str, body: &str) -> PageFile {
    let mut file = PageFile::new("Seating plan", body);
    file.id = Some(id.to_string());
    file.created = Some("2026-11-08T10:00:00Z".to_string());
    file.modified = Some("2026-11-08T11:00:00Z".to_string());
    file
}

/// A version as the folder would hold it.
fn stored(id: &str, body: &str, meta: VersionMeta) -> PageVersion {
    let text = version::render(&page(id, body), &meta);
    let name = format!("{}.md", version::sha256_hex(text.as_bytes()));
    version::parse(&name, text.as_bytes()).expect("a rendered version reads back")
}

#[test]
fn version_file_reads_back_as_written() {
    let mut file = page("page_1", "Table 1: Ana, Ben [1].\n\nTable 2: Cleo.");
    file.citations = vec![Citation {
        marker: 1,
        label: "[[Guests]]".to_string(),
        locator: Locator::Wenlan {
            id: "page_2".to_string(),
            version: 3,
        },
    }];
    file.basis = vec![Basis {
        label: "[[Guests]]".to_string(),
        locator: Locator::Wenlan {
            id: "page_2".to_string(),
            version: 3,
        },
    }];
    let mut meta = meta(
        Some(&"a".repeat(64)),
        &file.body,
        "m1",
        "2026-11-08T12:00:00.000Z",
    );
    meta.merged = vec!["b".repeat(64)];
    meta.author = Author {
        member: "m1".to_string(),
        kind: AuthorKind::Ai,
        agent: Some("claude-code".to_string()),
    };
    let text = version::render(&file, &meta);
    let name = format!("{}.md", version::sha256_hex(text.as_bytes()));
    let read = version::parse(&name, text.as_bytes()).unwrap();
    assert_eq!(read.page, file);
    assert_eq!(read.meta, meta);
    assert_eq!(read.sha, name.trim_end_matches(".md"));
    // Today's page reader still reads it, with the sharing facts as one key.
    let plain = crate::format::page::parse(&text, "").unwrap();
    assert_eq!(plain.body, file.body);
    assert!(plain.other.contains_key("shared"));
}

#[test]
fn an_archive_and_a_rename_are_versions_of_their_own() {
    let live = stored(
        "page_1",
        "Table 1.",
        meta(None, "Table 1.", "m1", "2026-11-08T12:00:00.000Z"),
    );
    assert!(!live.meta.archived);
    let mut archived_meta = meta(
        Some(&live.sha),
        "Table 1.",
        "m1",
        "2026-11-08T12:01:00.000Z",
    );
    archived_meta.archived = true;
    let archived = stored("page_1", "Table 1.", archived_meta);
    assert!(archived.meta.archived);
    let text = version::render(&archived.page, &archived.meta);
    assert!(text.contains("archived: true"), "{text}");
    assert_eq!(live.meta.body_digest, archived.meta.body_digest);
    assert_ne!(live.state(), archived.state(), "same body, archived");

    let mut renamed = page("page_1", "Table 1.");
    renamed.title = "Seats".to_string();
    let renamed_meta = meta(
        Some(&live.sha),
        "Table 1.",
        "m1",
        "2026-11-08T12:02:00.000Z",
    );
    let text = version::render(&renamed, &renamed_meta);
    let name = format!("{}.md", version::sha256_hex(text.as_bytes()));
    let renamed = version::parse(&name, text.as_bytes()).unwrap();
    assert_eq!(renamed.page.title, "Seats");
    assert_ne!(live.state(), renamed.state(), "same body, new title");
}

#[test]
fn first_version_has_no_parent_key() {
    let body = "Only text.";
    let text = version::render(&page("page_1", body), &meta(None, body, "m1", "t"));
    assert!(!text.contains("parent:"));
    assert!(!text.contains("merged:"));
    let name = format!("{}.md", version::sha256_hex(text.as_bytes()));
    assert_eq!(
        version::parse(&name, text.as_bytes()).unwrap().meta.parent,
        None
    );
}

#[test]
fn version_file_is_named_by_its_bytes() {
    let body = "Table 1.";
    let text = version::render(&page("page_1", body), &meta(None, body, "m1", "t"));
    let sha = version::sha256_hex(text.as_bytes());
    assert!(version::parse(&format!("{sha}.md"), text.as_bytes()).is_ok());
    // A file still arriving does not match its name.
    let partial = &text.as_bytes()[..text.len() - 5];
    assert!(version::parse(&format!("{sha}.md"), partial).is_err());
    // A name that is not a sha is not a version.
    assert!(version::parse("page.md", text.as_bytes()).is_err());
    assert_eq!(
        version::version_sha(&format!("{sha}.md")),
        Some(sha.as_str())
    );
    assert_eq!(version::version_sha(&format!(".{sha}.md.icloud")), None);
    // Written as `.wlv` now; `.md` from older Wenlans is still read.
    assert_eq!(
        version::version_file_name(&sha),
        format!("{sha}.{}", version::VERSION_EXT)
    );
    assert_eq!(
        version::version_sha(&version::version_file_name(&sha)),
        Some(sha.as_str())
    );
    assert_eq!(version::version_sha(&format!("{sha}.txt")), None);
    assert_eq!(
        version::version_key(&format!("members/m/pages/p/{sha}.md")),
        version::version_key(&format!("members/m/pages/p/{sha}.wlv"))
    );
}

#[test]
fn version_with_a_body_that_does_not_match_its_digest_is_refused() {
    let mut meta = meta(None, "Table 1.", "m1", "t");
    meta.body_digest = version::body_digest("something else");
    let text = version::render(&page("page_1", "Table 1."), &meta);
    let name = format!("{}.md", version::sha256_hex(text.as_bytes()));
    assert!(version::parse(&name, text.as_bytes()).is_err());
}

#[test]
fn head_is_the_leaf_of_the_parent_chain() {
    let v1 = stored("p", "one", meta(None, "one", "a", "2026-11-08T10:00:00Z"));
    let v2 = stored(
        "p",
        "two",
        meta(Some(&v1.sha), "two", "b", "2026-11-08T09:00:00Z"),
    );
    let v3 = stored(
        "p",
        "three",
        meta(Some(&v2.sha), "three", "a", "2026-11-08T08:00:00Z"),
    );
    // The chain decides, not the clocks: v3 is newest though its clock is
    // earliest.
    let versions = vec![v2.clone(), v3.clone(), v1.clone()];
    let head = version::head(&versions).unwrap();
    assert_eq!(head.winner.sha, v3.sha);
    assert_eq!(head.leaves.len(), 1);
    assert!(version::head(&[]).is_none());
}

#[test]
fn concurrent_leaves_pick_one_winner_the_same_way_everywhere() {
    let base = stored("p", "base", meta(None, "base", "a", "2026-11-08T10:00:00Z"));
    let a = stored(
        "p",
        "from a",
        meta(Some(&base.sha), "from a", "a", "2026-11-08T10:05:00Z"),
    );
    let b = stored(
        "p",
        "from b",
        meta(Some(&base.sha), "from b", "b", "2026-11-08T10:06:00Z"),
    );
    for order in [
        vec![base.clone(), a.clone(), b.clone()],
        vec![b.clone(), base.clone(), a.clone()],
    ] {
        let head = version::head(&order).unwrap();
        assert_eq!(head.winner.sha, b.sha, "the later ts wins");
        assert_eq!(head.leaves.len(), 2);
    }
    // Same ts: the larger sha wins.
    let c = stored(
        "p",
        "from c",
        meta(Some(&base.sha), "from c", "c", "2026-11-08T10:05:00Z"),
    );
    let pair = vec![a.clone(), c.clone()];
    let expected = if a.sha > c.sha { &a.sha } else { &c.sha };
    assert_eq!(&version::head(&pair).unwrap().winner.sha, expected);
    // A version written over both leaves ends the split.
    let mut joined = meta(Some(&b.sha), "joined", "a", "2026-11-08T09:00:00Z");
    joined.merged = vec![a.sha.clone()];
    let joined = stored("p", "joined", joined);
    let all = vec![base, a, b, joined.clone()];
    let head = version::head(&all).unwrap();
    assert_eq!(head.winner.sha, joined.sha);
    assert_eq!(head.leaves.len(), 1);
}

#[test]
fn read_folder_skips_placeholders_and_partial_files() {
    let dir = tempfile::tempdir().unwrap();
    let body = "Table 1.";
    let text = version::render(&page("page_1", body), &meta(None, body, "m1", "t"));
    let (sha, wrote) = version::write_version(dir.path(), "m1", "page_1", &text).unwrap();
    assert!(wrote);
    // Writing the same version again leaves the file as it is.
    assert!(
        !version::write_version(dir.path(), "m1", "page_1", &text)
            .unwrap()
            .1
    );
    let page_dir = dir.path().join("members/m1/pages/page_1");
    // Only in the cloud, still arriving, and a temp file being written.
    std::fs::write(page_dir.join(format!(".{}.md.icloud", "c".repeat(64))), b"").unwrap();
    std::fs::write(page_dir.join(format!("{}.md", "d".repeat(64))), &text[..20]).unwrap();
    std::fs::write(page_dir.join(".writing-abc"), b"half").unwrap();
    // A version filed under another member is not that member's.
    let other = dir.path().join("members/m2/pages/page_1");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join(format!("{sha}.md")), &text).unwrap();
    let read = version::read_folder(dir.path());
    assert_eq!(read.pages.len(), 1);
    assert_eq!(read.pages["page_1"].len(), 1);
    assert_eq!(read.pages["page_1"][0].sha, sha);
    assert_eq!(read.skipped, 3);
    // No folder yet reads as empty.
    let none = version::read_folder(&dir.path().join("missing"));
    assert!(none.pages.is_empty());
    assert_eq!(none.skipped, 0);
    // No temp file is left behind by a write.
    let names: Vec<String> = std::fs::read_dir(&page_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
}

#[test]
fn remove_versions_skips_the_whole_request_for_invalid_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let (sha, _) = version::write_version(dir.path(), "m1", "p", "text").unwrap();
    let path = dir
        .path()
        .join("members/m1/pages/p")
        .join(version::version_file_name(&sha));

    version::remove_versions(dir.path(), "m1", "./pages", "p", std::slice::from_ref(&sha)).unwrap();
    version::remove_versions(dir.path(), "m1", "pages", "p", &[sha, "g".into()]).unwrap();
    assert!(path.is_file());
}

#[test]
fn a_drive_copy_of_a_folder_is_read_as_the_folder() {
    let folder = tempfile::tempdir().unwrap();
    let text = version::render(
        &page("page_1", "Table 1."),
        &meta(None, "Table 1.", "m1", "2026-11-08T11:00:00Z"),
    );
    let sha = version::sha256_hex(text.as_bytes());
    let copy = folder.path().join("members/m1 (1)/pages/page_1 (2)");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join(version::version_file_name(&sha)), &text).unwrap();
    let read = version::read_folder(folder.path());
    assert_eq!(read.pages["page_1"].len(), 1);
    assert_eq!(read.skipped, 0);

    // What is read there is removed there, and nothing next to it.
    let near = folder.path().join("members/m2/pages/page_1");
    std::fs::create_dir_all(&near).unwrap();
    std::fs::write(near.join(version::version_file_name(&sha)), &text).unwrap();
    version::remove_versions(folder.path(), "m1", version::PAGES_DIR, "page_1", &[sha]).unwrap();
    let left = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    assert_eq!((left(&copy), left(&near)), (0, 1));
}

#[test]
fn an_entry_that_is_no_folder_to_read_leaves_the_others() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["m1", "m2 (1)", "no id"] {
        std::fs::create_dir(folder.path().join(name)).unwrap();
    }
    std::fs::write(folder.path().join("a file"), "").unwrap();
    let ids = |dirs: Vec<(String, _)>| dirs.into_iter().map(|(id, _): (_, std::path::PathBuf)| id);
    let listed = version::listed_sub_dirs(folder.path()).unwrap();
    assert!(ids(version::sub_dirs(folder.path())).eq(["m1", "m2"]));
    assert!(ids(listed).eq(["m1", "m2"]));

    // Only who has to know that there are none hears about a folder that
    // can't be listed.
    let not_a_folder = folder.path().join("a file");
    assert!(version::sub_dirs(&not_a_folder).is_empty());
    assert!(version::listed_sub_dirs(&not_a_folder).is_err());
}
