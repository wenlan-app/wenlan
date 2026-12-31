// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};
use wenlan_core::shared_space::version::{self, Author, AuthorKind, MemMeta, VersionMeta};
use wenlan_core::store::format::memory::MemoryFile;
use wenlan_core::store::format::page::{Basis, Citation, Locator, PageFile};

use super::{Library, ACCESS_FILE, MAX_BYTES, MAX_FILE, MAX_ITEMS};

const ACCESS: &[u8] = br#"{
    "link": "link",
    "connections": [
        {"id": "reader", "space": "work", "kind": "read"},
        {"id": "writer", "space": "work", "kind": "write"},
        {"id": "all", "space": "*", "kind": "write"}
    ]
}"#;
const TS: &str = "2026-12-30T12:00:00Z";
const BY_ID: &str = r#"{"page_id":"page_a"}"#;
const QUERY: &str = r#"{"query":"orchard"}"#;

fn author() -> Author {
    Author {
        member: "member".into(),
        kind: AuthorKind::Person,
        agent: None,
    }
}

fn library() -> Library {
    let mut library = Library::new();
    library.add(ACCESS_FILE, ACCESS).unwrap();
    library
}

fn ask(library: &Library, connection: &str, tool: &str, args: &str) -> Value {
    library.answer("link", connection, tool, args, "noon")
}

fn page(id: &str, space: &str, body: &str) -> PageFile {
    let mut file = PageFile::new("Orchard", body);
    file.id = Some(id.into());
    file.other.insert("space".into(), space.into());
    file
}

fn render(file: &PageFile, parent: Option<String>, archived: bool) -> String {
    version::render(
        file,
        &VersionMeta {
            parent,
            merged: vec![],
            body_digest: version::body_digest(&file.body),
            author: author(),
            ts: TS.into(),
            archived,
            locked: false,
            proposal: false,
            decides: None,
            device: None,
            stay: None,
        },
    )
}

fn path(kind: &str, id: &str, text: &str) -> String {
    let name = version::version_file_name(&version::sha256_hex(text.as_bytes()));
    format!("Sync data/members/member/{kind}/{id}/{name}")
}

fn add_page(library: &mut Library, file: &PageFile) {
    let text = render(file, None, false);
    let path = path("pages", file.id.as_deref().unwrap(), &text);
    library.add(&path, text.as_bytes()).unwrap();
}

fn add_memory(library: &mut Library, id: &str, space: &str, replaces: Option<&str>) {
    let mut file = MemoryFile::new(id, "Orchard plan");
    file.space = Some(space.into());
    file.supersedes = replaces.map(str::to_string);
    let text = version::render_memory(
        &file,
        &MemMeta {
            parent: None,
            merged: vec![],
            author: author(),
            ts: TS.into(),
            deleted: false,
        },
    );
    library
        .add(&path("memories", id, &text), text.as_bytes())
        .unwrap();
}

#[test]
fn a_name_matching_the_granted_id_never_grants_a_different_space() {
    let mut lib = Library::new();
    lib.add(
        ACCESS_FILE,
        br#"{"link":"link","connections":[
        {"id":"reader","space":"12345678-1234-1234-1234-123456789abc","kind":"read"},
        {"id":"writer","space":"12345678-1234-1234-1234-123456789abc","kind":"write"},
        {"id":"all","space":"*","kind":"write"}]}"#,
    )
    .unwrap();
    add_memory(
        &mut lib,
        "mem_impostor",
        "12345678-1234-1234-1234-123456789abc",
        None,
    );
    add_page(
        &mut lib,
        &page("page_a", "12345678-1234-1234-1234-123456789abc", "Orchard"),
    );
    lib.finish().unwrap();
    assert_eq!(ask(&lib, "reader", "recall", QUERY)["results"], json!([]));
    assert_eq!(ask(&lib, "writer", "list_pages", "{}")["count"], 0);
    assert!(ask(&lib, "writer", "read_page", BY_ID)["error"].is_string());
    assert_eq!(
        ask(&lib, "all", "recall", QUERY)["results"][0]["source_id"],
        "mem_impostor"
    );
}

#[test]
fn a_page_moved_out_of_a_space_never_comes_back_through_its_old_version() {
    let mut lib = library();
    let old = render(&page("page_a", "work", "Old"), None, false);
    let moved = render(
        &page("page_a", "private", "New"),
        Some(version::sha256_hex(old.as_bytes())),
        false,
    );
    lib.add(&path("pages", "page_a", &moved), moved.as_bytes())
        .unwrap();
    lib.add(&path("pages", "page_a", &old), old.as_bytes())
        .unwrap();
    lib.finish().unwrap();
    let recall = ask(&lib, "reader", "recall", QUERY);
    assert_eq!(recall["supplemental_pages"], json!([]));
    assert_eq!(ask(&lib, "writer", "list_pages", "{}")["count"], 0);
    assert!(ask(&lib, "writer", "read_page", BY_ID)["error"].is_string());
    let read = ask(&lib, "all", "read_page", BY_ID);
    assert_eq!(read["page"]["content"], "New");
    assert_eq!(read["page"]["space"], "private");
}

#[test]
fn search_only_connections_cannot_read_or_list_pages() {
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", "Pears"));
    lib.finish().unwrap();
    assert!(ask(&lib, "reader", "read_page", BY_ID)["error"].is_string());
    assert!(ask(&lib, "reader", "list_pages", "{}")["error"].is_string());
    let read = ask(&lib, "all", "read_page", BY_ID);
    assert_eq!(read["page"]["content"], "Pears");
}

#[test]
fn both_link_and_listed_connection_are_required() {
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", "Pears"));
    lib.finish().unwrap();
    let refused = ask(&lib, "unknown", "recall", QUERY);
    assert!(refused["error"].is_string());
    assert_eq!(
        lib.answer("other", "reader", "recall", QUERY, "noon"),
        refused
    );
    assert_eq!(ask(&lib, "unknown", "read_page", BY_ID), refused);
}

#[test]
fn only_a_readable_access_file_at_the_root_grants_access() {
    for access in [
        None,
        Some(b"broken".as_slice()),
        Some(br#"{"link":"link"}"#.as_slice()),
    ] {
        let mut lib = Library::new();
        add_page(&mut lib, &page("page_a", "work", "Pears"));
        lib.add("nested/wenlan-online.json", ACCESS).unwrap();
        if let Some(bytes) = access {
            assert!(lib.add(ACCESS_FILE, bytes).is_err());
        }
        assert!(lib.finish().is_err());
        assert!(ask(&lib, "all", "read_page", BY_ID)["error"].is_string());
    }
}

fn assert_refused(lib: &mut Library, result: Result<(), &'static str>) {
    const ERROR: &str = "This library is too large for online access.";
    assert_eq!(result, Err(ERROR));
    assert_eq!(lib.add("another", b""), Err(ERROR));
    assert_eq!(lib.finish(), Err(ERROR));
    assert_eq!(ask(lib, "reader", "recall", QUERY), json!({"error": ERROR}));
}

#[test]
fn one_item_over_the_limit_refuses_the_whole_copy() {
    assert_eq!(MAX_ITEMS, 10_000);
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", "Pears"));
    let name = version::version_file_name(&"0".repeat(64));
    for n in 1..MAX_ITEMS {
        let path = format!("members/member/memories/mem_{n}/{name}");
        lib.add(&path, b"").unwrap();
    }
    let result = lib.add(&format!("members/member/memories/last/{name}"), b"");
    assert_refused(&mut lib, result);
}

#[test]
fn one_oversized_file_refuses_the_whole_copy() {
    assert_eq!(MAX_FILE, 5_000_000);
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", "Pears"));
    let bytes = vec![0; MAX_FILE + 1];
    lib.add("ignored", &bytes[..MAX_FILE]).unwrap();
    let result = lib.add("too-large", &bytes);
    assert_refused(&mut lib, result);
}

#[test]
fn one_byte_over_the_total_refuses_the_whole_copy() {
    assert_eq!(MAX_BYTES, 300_000_000);
    let mut lib = library();
    let text = render(&page("page_a", "work", "Pears"), None, false);
    lib.add(&path("pages", "page_a", &text), text.as_bytes())
        .unwrap();
    let bytes = vec![0; MAX_FILE];
    let mut remaining = MAX_BYTES - ACCESS.len() - text.len();
    for n in 0..MAX_BYTES / MAX_FILE {
        let len = remaining.min(MAX_FILE);
        lib.add(&format!("other/{n}"), &bytes[..len]).unwrap();
        remaining -= len;
    }
    assert_eq!(remaining, 0);
    let result = lib.add("last", b"x");
    assert_refused(&mut lib, result);
}

#[test]
fn damaged_newest_version_never_exposes_old_text() {
    let mut lib = library();
    let old = render(&page("page_a", "work", "Old"), None, false);
    let latest = render(
        &page("page_a", "private", "Moved"),
        Some(version::sha256_hex(old.as_bytes())),
        false,
    );
    lib.add(&path("pages", "page_a", &old), old.as_bytes())
        .unwrap();
    lib.add(&path("pages", "page_a", &latest), b"truncated")
        .unwrap();
    add_memory(&mut lib, "mem_work", "work", None);
    lib.finish().unwrap();
    let recall = ask(&lib, "all", "recall", QUERY);
    assert_eq!(recall["results"][0]["source_id"], "mem_work");
    assert_eq!(recall["supplemental_pages"], json!([]));
    assert_eq!(
        recall["note"],
        "From your online copy, sent noon. Matched by words only. One item could not be read."
    );
    assert!(ask(&lib, "all", "read_page", BY_ID)["error"].is_string());
    assert_eq!(
        ask(&lib, "all", "list_pages", "{}"),
        json!({"pages": [], "count": 0, "total": 0})
    );
}

#[test]
fn replaced_memories_and_archived_pages_stay_hidden() {
    let mut lib = library();
    add_memory(&mut lib, "mem_old", "work", None);
    add_memory(&mut lib, "mem_new", "private", Some("mem_old"));
    let file = page("page_a", "work", "Pears");
    let old = render(&file, None, false);
    let archive = render(&file, Some(version::sha256_hex(old.as_bytes())), true);
    lib.add(&path("pages", "page_a", &old), old.as_bytes())
        .unwrap();
    lib.add(&path("pages", "page_a", &archive), archive.as_bytes())
        .unwrap();
    lib.finish().unwrap();
    let recall = ask(&lib, "all", "recall", QUERY);
    assert_eq!(recall["results"].as_array().unwrap().len(), 1);
    assert_eq!(recall["results"][0]["source_id"], "mem_new");
    assert_eq!(recall["supplemental_pages"], json!([]));
    assert_eq!(ask(&lib, "reader", "recall", QUERY)["results"], json!([]));
    assert!(ask(&lib, "all", "read_page", BY_ID)["error"].is_string());
    let listing = ask(&lib, "all", "list_pages", r#"{"status":"archived"}"#);
    assert_eq!(listing["count"], 0);
}

#[test]
fn saving_and_unsupported_tools_get_the_offline_sentence() {
    let mut lib = library();
    lib.finish().unwrap();
    for tool in ["capture", "write_page", "forget", "brief", "unknown"] {
        assert_eq!(
            ask(&lib, "all", tool, "{}"),
            json!({"error": "Your computer is off. Nothing was saved. Try again when it is on."})
        );
    }
}

fn add_memory_file(lib: &mut Library, file: &MemoryFile) {
    let text = version::render_memory(
        file,
        &MemMeta {
            parent: None,
            merged: vec![],
            author: author(),
            ts: TS.into(),
            deleted: false,
        },
    );
    lib.add(&path("memories", &file.id, &text), text.as_bytes())
        .unwrap();
}

#[test]
fn mixed_or_unknown_recap_sources_are_never_returned() {
    let mut lib = library();
    add_memory(&mut lib, "mem_work", "work", None);
    add_memory(&mut lib, "mem_private", "private", None);
    let mut recap = MemoryFile::new("mem_recap", "Orchard private recap");
    recap.space = Some("work".into());
    recap.recap = true;
    recap.fields =
        Some(serde_json::from_value(json!({"source_ids": ["mem_work", "mem_private"]})).unwrap());
    add_memory_file(&mut lib, &recap);
    let mut file = page("page_a", "work", "Orchard [1]");
    file.citations.push(Citation {
        marker: 1,
        label: "Recap".into(),
        locator: Locator::Other("wenlan:mem_recap".into()),
    });
    add_page(&mut lib, &file);
    lib.finish().unwrap();
    assert!(!ask(&lib, "all", "recall", QUERY)
        .to_string()
        .contains("private recap"));
    assert_eq!(
        ask(&lib, "all", "get_page_sources", BY_ID)["sources"],
        json!([])
    );
    assert!(ask(&lib, "all", "read_page", BY_ID)["page"]
        .get("citations")
        .is_none());
}

#[test]
fn a_successor_does_not_heal_an_unreadable_ancestor() {
    let mut lib = library();
    let first = render(&page("page_a", "work", "Orchard old"), None, false);
    let broken = render(
        &page("page_a", "work", "Orchard middle"),
        Some(version::sha256_hex(first.as_bytes())),
        false,
    );
    let successor = render(
        &page("page_a", "private", "Orchard new"),
        Some(version::sha256_hex(broken.as_bytes())),
        false,
    );
    lib.add(&path("pages", "page_a", &first), first.as_bytes())
        .unwrap();
    lib.add(&path("pages", "page_a", &broken), b"damaged")
        .unwrap();
    lib.add(&path("pages", "page_a", &successor), successor.as_bytes())
        .unwrap();
    lib.finish().unwrap();
    let reply = ask(&lib, "all", "recall", QUERY);
    assert_eq!(reply["supplemental_pages"], json!([]));
    assert!(reply["note"]
        .as_str()
        .unwrap()
        .contains("could not be read"));
}

#[test]
fn cloud_placeholder_refuses_the_entire_copy() {
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", "Orchard old"));
    let placeholder = format!("members/member/pages/page_a/.{}.wlv.icloud", "0".repeat(64));
    let reason = "Your online copy is not complete yet. Try again later.";
    assert_eq!(lib.add(&placeholder, b""), Err(reason));
    assert_eq!(lib.finish(), Err(reason));
    assert_eq!(ask(&lib, "all", "recall", QUERY), json!({"error": reason}));
}

#[test]
fn history_text_is_hidden_even_if_the_winner_is_damaged() {
    let mut lib = library();
    add_memory(&mut lib, "mem_earlier_123", "work", None);
    let name = version::version_file_name(&"0".repeat(64));
    lib.add(
        &format!("members/member/memories/mem_current/{name}"),
        b"damaged",
    )
    .unwrap();
    lib.finish().unwrap();
    assert_eq!(ask(&lib, "all", "recall", QUERY)["results"], json!([]));
}

#[test]
fn an_invisible_inline_target_loses_its_address() {
    let mut lib = library();
    add_memory(&mut lib, "mem_private", "private", None);
    let body = "Orchard [words](wenlan://memory/mem_private) [unknown](wenlan://memory/mem_ghost)";
    add_page(&mut lib, &page("page_a", "work", body));
    lib.finish().unwrap();
    let super::State::Ready(copy) = &lib.state else {
        panic!("copy not ready")
    };
    let scoped = copy
        .access
        .connections
        .iter()
        .find(|c| c.id == "writer")
        .unwrap();
    let redacted = copy.redact_links(scoped, body);
    assert!(redacted.contains("words"));
    assert!(!redacted.contains("mem_private"));
    assert!(!redacted.contains("wenlan://"));
    for reply in [
        ask(&lib, "all", "read_page", BY_ID),
        ask(&lib, "all", "recall", QUERY),
    ] {
        assert!(reply.to_string().contains("unknown"));
        assert!(!reply.to_string().contains("mem_ghost"));
    }
}

#[test]
fn repeated_long_basis_titles_cannot_exhaust_an_answer() {
    let mut lib = library();
    let mut target = page("page_basis", "work", "Orchard");
    target.title = "x".repeat(1_000_000);
    add_page(&mut lib, &target);
    let mut file = page("page_a", "work", "Orchard");
    file.basis = (0..5000)
        .map(|_| Basis {
            label: "Basis".into(),
            locator: Locator::Other("wenlan:page_basis".into()),
        })
        .collect();
    add_page(&mut lib, &file);
    lib.finish().unwrap();
    let super::State::Ready(copy) = &lib.state else {
        panic!("copy not ready")
    };
    assert_eq!(copy.pages["page_basis"].at.page.title.chars().count(), 500);
    assert!(ask(&lib, "all", "read_page", BY_ID).get("page").is_some());
}

#[test]
fn global_page_sources_are_still_resolved_in_the_pages_own_space() {
    let mut lib = library();
    add_memory(&mut lib, "mem_private", "private", None);
    let mut file = page("page_a", "work", "Orchard [1]");
    file.citations.push(Citation {
        marker: 1,
        label: "Private".into(),
        locator: Locator::Other("wenlan:mem_private".into()),
    });
    add_page(&mut lib, &file);
    lib.finish().unwrap();
    assert_eq!(
        ask(&lib, "all", "get_page_sources", BY_ID)["sources"],
        json!([])
    );
    let read = ask(&lib, "all", "read_page", BY_ID);
    assert_eq!(
        read["sources"],
        json!([{ "source": {"memory_source_id": "mem_private", "linked_at": 0}, "memory": null }])
    );
    assert!(read["page"].get("citations").is_none());
}

#[test]
fn answer_budget_trims_results_and_never_rejects_a_library() {
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", &"x".repeat(14_000)));
    let mut file = page("page_sources", "work", "body");
    for n in 0..60 {
        let id = format!("mem_{n:03}");
        let mut memory = MemoryFile::new(&id, &format!("Orchard {}", "x".repeat(6000)));
        memory.space = Some("work".into());
        add_memory_file(&mut lib, &memory);
        file.citations.push(Citation {
            marker: n + 1,
            label: "source".into(),
            locator: Locator::Other(format!("wenlan:{id}")),
        });
    }
    add_page(&mut lib, &file);
    lib.finish().unwrap();
    assert_eq!(
        ask(&lib, "all", "recall", r#"{"query":"absentword"}"#)["results"],
        json!([])
    );
    assert_eq!(
        ask(&lib, "all", "capture", &"x".repeat(5000))["error"],
        super::OFFLINE
    );
    let mut refused = library();
    assert!(refused.add("large", &vec![0; MAX_FILE + 1]).is_err());
    assert_eq!(
        ask(&refused, "all", "capture", "{}")["error"],
        super::OFFLINE
    );
    let answer = ask(
        &lib,
        "all",
        "get_page_sources",
        r#"{"page_id":"page_sources"}"#,
    );
    assert!(serde_json::to_vec(&answer).unwrap().len() <= super::MAX_ANSWER);
    let sources = answer["sources"].as_array().unwrap();
    assert!(!sources.is_empty() && sources.len() < 60);
    assert_eq!(sources[0]["source_id"], "mem_000");
    let read = ask(&lib, "all", "read_page", r#"{"page_id":"page_sources"}"#);
    assert!(serde_json::to_vec(&read).unwrap().len() <= super::MAX_ANSWER);
    assert!(!read["sources"].as_array().unwrap().is_empty());
    assert!(read["sources"].as_array().unwrap().len() < 60);
}

#[test]
fn missing_middle_version_uses_format_winner() {
    let mut lib = library();
    let a = render(&page("page_a", "work", "Orchard A"), None, false);
    let b = render(
        &page("page_a", "work", "Orchard B"),
        Some(version::sha256_hex(a.as_bytes())),
        false,
    );
    let c_page = page("page_a", "work", "Orchard C");
    let c = version::render(
        &c_page,
        &VersionMeta {
            parent: Some(version::sha256_hex(b.as_bytes())),
            merged: vec![],
            body_digest: version::body_digest(&c_page.body),
            author: Author {
                kind: AuthorKind::Ai,
                ..author()
            },
            ts: TS.into(),
            archived: false,
            locked: false,
            proposal: false,
            decides: None,
            device: None,
            stay: None,
        },
    );
    let mut versions = Vec::new();
    for text in [&a, &c] {
        let name = version::version_file_name(&version::sha256_hex(text.as_bytes()));
        versions.push(version::parse(&name, text.as_bytes()).unwrap());
        lib.add(&path("pages", "page_a", text), text.as_bytes())
            .unwrap();
    }
    let expected = version::head_of(&versions)
        .unwrap()
        .winner
        .page
        .body
        .clone();
    lib.finish().unwrap();
    assert_eq!(
        ask(&lib, "all", "read_page", BY_ID)["page"]["content"],
        expected
    );
}

#[test]
fn damaged_replacement_still_hides_what_it_replaced() {
    let mut lib = library();
    add_memory(&mut lib, "mem_old", "work", None);
    add_memory(&mut lib, "mem_new", "work", Some("mem_old"));
    let broken = version::version_file_name(&"f".repeat(64));
    lib.add(
        &format!("members/member/memories/mem_new/{broken}"),
        b"damaged",
    )
    .unwrap();
    lib.finish().unwrap();
    assert_eq!(ask(&lib, "all", "recall", QUERY)["results"], json!([]));
}

#[test]
fn lock_only_changes_do_not_invent_page_version_or_authorship() {
    let mut lib = library();
    let file = page("page_a", "work", "Orchard");
    let mut meta = VersionMeta {
        parent: None,
        merged: vec![],
        body_digest: version::body_digest(&file.body),
        author: Author {
            kind: AuthorKind::Ai,
            ..author()
        },
        ts: TS.into(),
        archived: false,
        locked: false,
        proposal: false,
        decides: None,
        device: None,
        stay: None,
    };
    let first = version::render(&file, &meta);
    meta.parent = Some(version::sha256_hex(first.as_bytes()));
    meta.locked = true;
    meta.author = author();
    let locked = version::render(&file, &meta);
    for text in [&first, &locked] {
        lib.add(&path("pages", "page_a", text), text.as_bytes())
            .unwrap();
    }
    lib.finish().unwrap();
    let answer = ask(&lib, "all", "read_page", BY_ID);
    assert_eq!(answer["page"]["version"], 0); // unknown local version
    assert_eq!(answer["page"]["creation_kind"], "distilled"); // wire default
    assert_eq!(answer["page"]["user_edited"], false);
    assert_eq!(answer["page"]["review_required"], true);
}

#[test]
fn whole_library_read_keeps_unavailable_source_link() {
    let mut lib = library();
    let mut file = page("page_a", "work", "Orchard [1]");
    file.citations.push(Citation {
        marker: 1,
        label: "missing".into(),
        locator: Locator::Other("wenlan:mem_missing".into()),
    });
    add_page(&mut lib, &file);
    lib.finish().unwrap();
    let answer = ask(&lib, "all", "read_page", BY_ID);
    assert_eq!(
        answer["sources"],
        json!([{ "source": {"memory_source_id": "mem_missing", "linked_at": 0}, "memory": null }])
    );
}

#[test]
fn recall_includes_linked_pages_with_their_dates() {
    let mut lib = library();
    add_page(&mut lib, &page("page_a", "work", "Orchard [[Pears]]"));
    let mut linked = page("page_b", "work", "# Heading\nFirst paragraph.\n\nMore.");
    linked.title = "Pears".into();
    add_page(&mut lib, &linked);
    lib.finish().unwrap();
    let answer = ask(&lib, "all", "recall", QUERY);
    assert_eq!(
        answer["linked_pages"],
        json!([{ "id": "page_b", "title": "Pears", "point": "First paragraph.", "linked_from": ["Orchard"], "updated": "2026-12-30" }])
    );
}
