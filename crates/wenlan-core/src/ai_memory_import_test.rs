// SPDX-License-Identifier: Apache-2.0
use super::*;
use std::fs;

fn roots(dir: &Path) -> TranscriptRoots {
    TranscriptRoots {
        claude_dir: Some(dir.join(".claude")),
        codex_dir: Some(dir.join(".codex")),
    }
}

/// An absolute folder on this platform: `/work/<rel>`, or `C:\work\<rel>`
/// where a path starting `/` is not absolute (Windows). Checked at run time,
/// so this file stays a plain test with no platform-only code.
fn abs(rel: &str) -> PathBuf {
    if !Path::new("/work").is_absolute() {
        PathBuf::from(format!(r"C:\work\{}", rel.replace('/', "\\")))
    } else {
        PathBuf::from(format!("/work/{rel}"))
    }
}

/// The folder name Claude Code keeps a project's memory under.
fn claude_name(folder: &Path) -> String {
    folder
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// One conversation log line held in `folder`.
fn cwd_line(folder: &Path) -> String {
    format!(
        "{{\"cwd\":{}}}\n",
        serde_json::to_string(&folder.to_string_lossy()).unwrap()
    )
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn note_key(tool: MemoryTool, item: &str) -> String {
    format!(
        "{}\t\t{}",
        tool.as_str(),
        text_hash(&cut(item.trim(), MAX_MEMORY_CHARS))
    )
}

#[test]
fn original_note_returns_complete_long_item() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".claude/projects/p/memory/topic.md");
    let item = format!("{} phrase beyond 3500", "long words ".repeat(400));
    write(&file, &item);
    assert_eq!(
        original_note(
            &roots(tmp.path()),
            &note_key(MemoryTool::ClaudeCode, &item),
            &file
        ),
        OriginalNote::Whole(item)
    );
}

#[test]
fn original_note_distinguishes_edit_and_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".codex/memories/MEMORY.md");
    let key = note_key(MemoryTool::Codex, "Original remembered statement.");
    write(&file, "A different remembered statement.");
    assert_eq!(
        original_note(&roots(tmp.path()), &key, &file),
        OriginalNote::Changed
    );
    fs::remove_file(&file).unwrap();
    assert_eq!(
        original_note(&roots(tmp.path()), &key, &file),
        OriginalNote::Gone
    );
}

#[test]
fn original_note_refuses_outside_root() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("outside.md");
    write(&file, "A remembered statement outside the root.");
    assert_eq!(
        original_note(
            &roots(tmp.path()),
            &note_key(
                MemoryTool::Codex,
                "A remembered statement outside the root."
            ),
            &file
        ),
        OriginalNote::Refused
    );
    // Claude Code notes only at <projects>/<project>/memory/<file>.md.
    let text = "A remembered statement at the wrong depth.";
    let key = note_key(MemoryTool::ClaudeCode, text);
    for wrong in [
        ".claude/projects/p/x.md",
        ".claude/projects/p/memory/sub/x.md",
    ] {
        let file = tmp.path().join(wrong);
        write(&file, text);
        assert_eq!(
            original_note(&roots(tmp.path()), &key, &file),
            OriginalNote::Refused,
            "{wrong}"
        );
    }
    // A file too large to be one the tool wrote by itself.
    let big = tmp.path().join(".codex/memories/big.md");
    let body = "A remembered statement in a huge file. ".repeat(20_000);
    write(&big, &body);
    assert_eq!(
        original_note(
            &roots(tmp.path()),
            &note_key(MemoryTool::Codex, &body),
            &big
        ),
        OriginalNote::Refused
    );
}

#[test]
fn original_note_refuses_sensitive_uncut_item() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".codex/memories/MEMORY.md");
    let item = format!("{} password: hunter2hunter2", "long words ".repeat(400));
    write(&file, &item);
    assert_eq!(
        original_note(
            &roots(tmp.path()),
            &note_key(MemoryTool::Codex, &item),
            &file
        ),
        OriginalNote::Refused
    );
}

#[test]
fn original_note_selects_only_requested_list_item() {
    let tmp = tempfile::tempdir().unwrap();
    let a = "First remembered statement is here.";
    let b = "Second remembered statement is here.";
    for (tool, relative) in [
        (
            MemoryTool::ClaudeCode,
            ".claude/projects/p/memory/MEMORY.md",
        ),
        (MemoryTool::Codex, ".codex/memories/MEMORY.md"),
    ] {
        let file = tmp.path().join(relative);
        write(&file, &format!("- {a}\n- {b}\n"));
        assert_eq!(
            original_note(&roots(tmp.path()), &note_key(tool, a), &file),
            OriginalNote::Whole(a.into())
        );
    }
}

/// The layout Codex 0.177.3 gives a fresh setup.
#[test]
fn a_newer_codex_folder_is_read_beside_the_older_one() {
    let tmp = tempfile::tempdir().unwrap();
    let codex = tmp.path().join(".codex");
    let studio = abs("studio");
    let about = "The user asked for a calendar of the studio's news.md mails.";
    let decision = "They settled on Fridays from Jan. 15, not Mondays.";
    write(
        &codex.join("memories_v2/memory_summary.md"),
        "v1\n\n## User Profile\n\nThe user runs a small pottery studio.\n\n## General Tips\n\n\
         - Glazes come from Brenner. Source: wenlan://page/page_1\n\n\
         ## What's in Memory\n\n### studio\n\n#### 2026-12-20\n\n\
         - rollout_summaries/2026-12-20T10-00-00-abcd-newsletter.md - newsletter day; thread_id=1\n",
    );
    let chat = codex.join("memories_v2/rollout_summaries/2026-12-20T10-00-00-abcd-newsletter.md");
    write(
        &chat,
        &format!(
            "thread_id: 1\nupdated_at: 2026-12-20T10:05:00+00:00\ncwd: {}\ngit_branch: me@example.com\n\n\
             {about} {decision} That was saved in Wenlan as mem_0a1b2c3d4e5f.\n",
            studio.display()
        ),
    );
    write(
        &codex.join("memories_v2/extensions/ad_hoc/instructions.md"),
        "These are instructions for Codex and not a memory.",
    );
    assert_eq!(tools_present(&roots(tmp.path())), vec![MemoryTool::Codex]);

    write(
        &codex.join("memories/MEMORY.md"),
        "- The kiln is serviced every spring.\n",
    );
    let found = scan(&roots(tmp.path()));
    let fact = format!("{decision}\n({about})");
    let read: Vec<_> = found
        .iter()
        .map(|m| (m.text.as_str(), m.cwd.as_deref()))
        .collect();
    assert_eq!(
        read,
        vec![
            ("The kiln is serviced every spring.", None),
            (about, Some(studio.as_path())),
            (fact.as_str(), Some(studio.as_path())),
            ("The user runs a small pottery studio.", None),
        ]
    );
    assert_eq!(
        original_note(&roots(tmp.path()), &memory_key(&found[2]), &chat),
        OriginalNote::Whole(fact.clone())
    );
}

#[test]
fn a_chinese_chat_summary_is_split_too() {
    let facts = chat_facts("用户在做通讯。他们决定每周五发。已在 Wenlan 保存为mem_0a1b2c3d4e5f。");
    assert_eq!(
        facts,
        ["用户在做通讯。", "他们决定每周五发。\n(用户在做通讯。)"]
    );
}

#[test]
fn a_secret_leaves_the_whole_chat_out() {
    let tmp = tempfile::tempdir().unwrap();
    let begin = format!("-----{} PRIVATE KEY-----", "BEGIN");
    write(
        &tmp.path()
            .join(".codex/memories_v2/rollout_summaries/chat.md"),
        &format!("thread_id: 1\ncwd: /work/me@example.com\n\nThey showed a key. Mail a@example.com about {begin} MIIE.\n\nThen came the rest -----END PRIVATE KEY----- at last.\n"),
    );
    // Without its header lines, the first paragraph is checked too.
    write(
        &tmp.path()
            .join(".codex/memories_v2/rollout_summaries/bare.md"),
        &format!("They showed a key about {begin} MIIE. Then came the rest -----END PRIVATE KEY----- at last.\n\nThey chose Fridays for the letter.\n"),
    );
    let found = scan(&roots(tmp.path()));
    assert!(
        found.len() == 2 && found.iter().all(|m| m.sensitive),
        "{found:?}"
    );
}

#[test]
fn scan_reads_claude_code_topic_files_and_index_facts_and_codex_items() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join(".claude/projects/-Users-me-Repos-wenlan");
    write(
        &project.join("memory/MEMORY.md"),
        "# Memory\n\n- [Storage](storage.md) — database is the source of truth\n\
         - The page check can leave a page quietly out of date after it fails.\n",
    );
    write(
        &project.join("memory/storage.md"),
        "---\nname: storage\ndescription: The database is the source of truth\nmetadata:\n  type: project\n---\n\nMarkdown files are a projection written from the database.\n",
    );
    // A transcript next to the memory folder is not memory.
    write(&project.join("abc.jsonl"), "{}\n");
    write(
        &tmp.path().join(".codex/memories/MEMORY.md"),
        "## Lessons\n\n- Borrowing outside code needs a license check first.\n\
         - Renaming a repository can break npm provenance\n  until the package is published again.\n\nok\n",
    );

    let found = scan(&roots(tmp.path()));
    let texts: Vec<_> = found.iter().map(|m| (m.tool, m.text.as_str())).collect();
    assert_eq!(
        texts,
        vec![
            (
                MemoryTool::ClaudeCode,
                "The page check can leave a page quietly out of date after it fails."
            ),
            (
                MemoryTool::ClaudeCode,
                "The database is the source of truth\nMarkdown files are a projection written from the database."
            ),
            (
                MemoryTool::Codex,
                "Borrowing outside code needs a license check first."
            ),
            (
                MemoryTool::Codex,
                "Renaming a repository can break npm provenance\nuntil the package is published again."
            ),
        ]
    );
    assert_eq!(found[0].project_dir.as_deref(), Some(project.as_path()));
    assert_eq!(found[2].project_dir, None);
}

#[test]
fn scan_reads_an_exact_repeat_in_one_project_once() {
    let tmp = tempfile::tempdir().unwrap();
    let memory = tmp.path().join(".claude/projects/p/memory");
    write(
        &memory.join("a.md"),
        "Releases go out only through the queue.\n",
    );
    write(
        &memory.join("b.md"),
        "releases go out only through the queue\n",
    );
    assert_eq!(scan(&roots(tmp.path())).len(), 1);
}

#[test]
fn scan_with_no_memory_folders_finds_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(scan(&roots(tmp.path())).is_empty());
    assert!(scan(&TranscriptRoots {
        claude_dir: None,
        codex_dir: None
    })
    .is_empty());
}

#[test]
fn sensitive_memories_are_caught() {
    for text in [
        "Deploy key is sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123",
        "Use token ghp_abcdefghijklmnopqrstuvwxyz0123456789 for CI",
        "password: hunter2hunter2",
        "Reach Dana at dana@example.com about the launch",
        "Authorization: Bearer abcdefghijklmnopqrstuvwxyz012345",
    ] {
        assert!(looks_sensitive(text), "{text}");
    }
    for text in [
        "The database is the source of truth; Markdown is a projection.",
        "Version 0.21.4 shipped the new home page.",
        "Read session 3f2a9c1e-1b2c-4d5e-8f90-1234567890ab before changing it.",
    ] {
        assert!(!looks_sensitive(text), "{text}");
    }
}

#[test]
fn keep_needs_useful_and_standing_alone_and_four_noes_and_files_the_persons_own_life_apart() {
    let raw = r#"Here you go:
```json
{"answers": [
 {"m": "M0", "useful": true, "tool": false, "expires": false, "others": false, "id": false, "alone": true, "personal": false},
 {"m": "M1", "useful": true, "tool": true, "expires": false, "others": false, "id": false, "alone": true, "personal": false},
 {"m": "M2", "useful": true, "tool": false, "expires": true, "others": false, "id": false, "alone": true, "personal": false},
 {"m": "M3", "useful": true, "tool": false, "expires": false, "id": false, "alone": true, "personal": false},
 {"m": "M4", "useful": true, "tool": false, "expires": false, "others": false, "id": false, "alone": true, "personal": true},
 {"m": "M5", "useful": true, "tool": false, "expires": false, "others": true, "id": false, "alone": true, "personal": true},
 {"m": "M6", "useful": true, "tool": false, "expires": false, "others": false},
 {"m": "M9", "useful": true, "tool": false, "expires": false, "others": false, "id": false, "alone": true, "personal": false}
]}
```"#;
    assert_eq!(
        parse_keep(raw, 9),
        vec![
            Keep::Work,
            Keep::Drop,
            Keep::Drop,
            // Not answered: unsure.
            Keep::Drop,
            Keep::Personal,
            // Someone else's personal details.
            Keep::Drop,
            // Unsure where it belongs.
            Keep::Drop,
            // Left out of the answer: asked again later.
            Keep::Unanswered,
            Keep::Unanswered,
        ]
    );
}

#[test]
fn keep_trusts_neither_of_two_answers_for_one_memory() {
    let raw = r#"{"answers": [
 {"m": "M0", "useful": true, "tool": false, "expires": false, "others": false, "id": false, "alone": true, "personal": false},
 {"m": "M0", "useful": true, "tool": false, "expires": false, "others": false, "id": false, "alone": true, "personal": false}]}"#;
    assert_eq!(parse_keep(raw, 1), vec![Keep::Unanswered]);
    assert_eq!(
        parse_keep("not json", 2),
        vec![Keep::Unanswered, Keep::Unanswered]
    );
}

#[test]
fn keep_prompt_preserves_every_memory() {
    let prompt = keep_prompt(&["first\nline", "second"]);
    assert!(prompt.contains("M0: first\n    line\n"));
    assert!(prompt.contains("M1: second"));
    assert!(prompt.contains("\"useful\": false"));
}

#[test]
fn keep_prompt_keeps_corrections_as_what_holds_now_and_leaves_out_time_bound_details() {
    let prompt =
        keep_prompt(&["Releases no longer go through the merge queue; now they are cut by hand."]);
    // A correction is not "expires" for saying "now".
    for cue in [
        "\"no longer\"",
        "\"now\"",
        "\"used to\"",
        "\"changed to\"",
        "\"instead\"",
    ] {
        assert!(prompt.contains(cue), "{cue}");
    }
    assert!(prompt.contains("it does not expire for saying \"now\""));
    // A dated note keeps its lasting fact.
    assert!(prompt.contains(
        "A lasting fact does not expire because the memory also carries time-bound details"
    ));
    assert!(prompt.contains("a star or download count, a version or release tag, a \"verified\""));
    // UX-MEM-4: a fact inside a report of work done counts, and the whole
    // memory is searched for other people's details.
    assert!(prompt.contains("names a fact the person stated or decided"));
    assert!(prompt.contains("Answer \"others\" and \"personal\" for everything in the memory"));
    // The model only judges: it never rewrites the memory.
    assert!(!prompt.contains("\"fact\""));
    // Unsure keeps nothing.
    assert!(prompt.contains("When you are not sure, answer \"useful\": false."));
    assert!(!prompt.contains("what is \"current\" or \"now\""));
}

#[test]
fn match_prompt_calls_a_correction_a_conflict_with_the_earlier_fact() {
    let prompt = match_prompt(&[MatchItem {
        memory: "Releases are cut by hand, not through the merge queue.",
        candidates: &[],
    }]);
    assert!(prompt.contains("updates or corrects an earlier fact"));
    assert!(prompt.contains("answer \"conflict\" and name that one, never \"new\""));
}

fn page(id: &str, text: &str) -> Candidate {
    Candidate {
        kind: CandidateKind::Page,
        id: id.into(),
        title: id.into(),
        text: text.into(),
    }
}

#[test]
fn match_takes_same_only_with_a_candidate_shown_next_to_that_memory() {
    let a = [page("storage", "The database is the source of truth.")];
    let b = [page("release", "Releases go through the queue.")];
    let c: [Candidate; 0] = [];
    let items = [
        MatchItem {
            memory: "DB is canonical",
            candidates: &a,
        },
        MatchItem {
            memory: "Ship via queue",
            candidates: &b,
        },
        MatchItem {
            memory: "Lore needs a license check",
            candidates: &c,
        },
        MatchItem {
            memory: "Other",
            candidates: &b,
        },
    ];
    let raw = r#"{"answers": [
 {"m": "M0", "verdict": "same", "with": "M0K0"},
 {"m": "M1", "verdict": "same", "with": "M1K3"},
 {"m": "M2", "verdict": "new", "with": null},
 {"m": "M3", "verdict": "same", "with": "M1K0"}
]}"#;
    assert_eq!(
        parse_match(raw, &items),
        vec![
            Verdict::Same { with: 0 },
            // No such candidate.
            Verdict::Unanswered,
            Verdict::New,
            // Named another memory's candidate.
            Verdict::Unanswered,
        ]
    );
}

#[test]
fn match_left_out_or_unparsable_is_a_conflict() {
    let c = [page("p", "text")];
    let items = [
        MatchItem {
            memory: "x",
            candidates: &c,
        },
        MatchItem {
            memory: "y",
            candidates: &c,
        },
    ];
    let raw = r#"{"answers": [{"m": "M1", "verdict": "new"}]}"#;
    assert_eq!(
        parse_match(raw, &items),
        vec![Verdict::Unanswered, Verdict::New]
    );
    assert_eq!(
        parse_match("sorry", &items),
        vec![Verdict::Unanswered, Verdict::Unanswered]
    );
}

#[test]
fn match_prompt_shows_candidates_under_their_memory() {
    let c = [page("Storage", "The database is the source of truth.")];
    let prompt = match_prompt(&[MatchItem {
        memory: "DB is canonical",
        candidates: &c,
    }]);
    assert!(prompt.contains("M0: DB is canonical\n  M0K0 (page) Storage: The database"));
    assert!(!prompt.contains("replaces"));
}

#[test]
fn a_memory_keeps_its_identity_across_files_but_not_across_words_or_tools() {
    let at = |tool, path: &str, text: &str| FoundMemory {
        tool,
        project_dir: None,
        cwd: None,
        cwd_unclear: false,
        path: path.into(),
        text: text.into(),
        whole: true,
        sensitive: false,
        modified: None,
    };
    let a = memory_key(&at(
        MemoryTool::ClaudeCode,
        "/m/a.md",
        "Ship via the queue.",
    ));
    assert_eq!(
        a,
        memory_key(&at(MemoryTool::ClaudeCode, "/m/b.md", "ship via the queue"))
    );
    assert_ne!(
        a,
        memory_key(&at(
            MemoryTool::ClaudeCode,
            "/m/a.md",
            "Ship via the merge queue."
        ))
    );
    let codex = memory_key(&at(MemoryTool::Codex, "/m/a.md", "Ship via the queue."));
    assert_ne!(a, codex);
    assert_eq!(key_tool(&a), Some(MemoryTool::ClaudeCode));
    assert_eq!(key_tool(&codex), Some(MemoryTool::Codex));
}

#[test]
fn only_a_tool_whose_memory_folder_is_here_counts_as_present() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(tools_present(&roots(tmp.path())).is_empty());
    fs::create_dir_all(tmp.path().join(".claude/projects")).unwrap();
    assert_eq!(
        tools_present(&roots(tmp.path())),
        vec![MemoryTool::ClaudeCode]
    );
    fs::create_dir_all(tmp.path().join(".codex/memories")).unwrap();
    assert_eq!(
        tools_present(&roots(tmp.path())),
        vec![MemoryTool::ClaudeCode, MemoryTool::Codex]
    );
}

#[test]
fn scan_caps_a_long_memory_once_and_prompt_keeps_it() {
    let tmp = tempfile::tempdir().unwrap();
    let memory = tmp.path().join(".claude/projects/p/memory");
    let body = "The release queue lands pull requests one at a time. ".repeat(60);
    write(
        &memory.join("long.md"),
        &format!("---\nname: long\n---\n\n{body}\n"),
    );

    let found = scan(&roots(tmp.path()));
    assert_eq!(found.len(), 1);
    let text = &found[0].text;
    // Cut back to a word boundary at or before the cap, so no token is split.
    let n = text.chars().count();
    assert!(n <= 3_000 && n > 2_900, "{n}");
    assert!(!text.ends_with(' '));
    assert!(!text.contains('…'));
    assert!(body.starts_with(text));

    let prompt = keep_prompt(&[text.as_str()]);
    let line = prompt.lines().find(|l| l.starts_with("M0: ")).unwrap();
    assert!(line.chars().count() <= PROMPT_MEMORY_CHARS + 10);
    assert_eq!(line.strip_prefix("M0: "), Some(text.as_str()));
}

#[test]
fn split_items_leaves_out_codex_thread_metadata() {
    let raw = "## Thread `019fbb8c-1111`\n\
updated_at: 2026-09-26T18:53:01+00:00\n\
cwd: /Users/x/Repos/wenlan\n\
rollout_path: /Users/x/.codex/archived_sessions/rollout-1.jsonl\n\
rollout_summary_file: 2026-08-01T04-19-37-bxOf-some_slug.md\n\n\
---\n\
description: User approved a long sentence.\n\
task: wenlan-positioning-and-cover-copy\n\
task_group: /Users/x/Repos/wenlan product positioning\n\
task_outcome: success\n\
cwd: /Users/x/Repos/wenlan\n\
keywords: Wenlan, positioning\n\
---\n\n\
### Task 1: Confirm direction\n\n\
task: Reassess positioning\n task_group: Wenlan positioning and onboarding\n task_outcome: success\n\n\
- The cover copy should lead with local-first memory.\n";
    assert_eq!(
        split_items(raw, &HashSet::new()),
        vec!["The cover copy should lead with local-first memory."]
    );
}

#[test]
fn split_items_strips_trailing_task_markers() {
    let raw = "- Renaming a repository can break npm provenance [Task 1]\n\
- The queue lands one pull request at a time. [Task 1] [Task 2]\n\
- Keep [Task 3] markers that are not at the end intact.\n";
    assert_eq!(
        split_items(raw, &HashSet::new()),
        vec![
            "Renaming a repository can break npm provenance",
            "The queue lands one pull request at a time.",
            "Keep [Task 3] markers that are not at the end intact.",
        ]
    );
}

#[test]
fn topic_lists_split_but_narratives_stay_together() {
    let list = "---\ndescription: Storage lessons\n---\n- First fact has enough detail.\n  Continued here.\n- Second fact has enough detail.\n- Third fact has enough detail.\n";
    let parts = topic_memories(list);
    assert_eq!(parts.len(), 3);
    assert_eq!(
        parts[0],
        "First fact has enough detail.\nContinued here.\n(Storage lessons)"
    );
    assert_eq!(
        topic_memories(&format!("{list}\n**Why:** context")).len(),
        1
    );
    assert_eq!(
        topic_memories(&format!("# One\n{list}\n# Two\nmore")).len(),
        1
    );
    assert_eq!(
        topic_memories("- Only one sufficiently long fact.\n- Another sufficiently long fact.")
            .len(),
        1
    );
}

#[test]
fn scan_tracks_cwd_per_heading_and_validates_claude_project() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = abs("repo");
    let project = tmp.path().join(".claude/projects").join(claude_name(&repo));
    write(
        &project.join("memory/one.md"),
        "A sufficiently long project memory.",
    );
    write(
        &project.join("one.jsonl"),
        &format!("{}{}", cwd_line(&abs("wrong/elsewhere")), cwd_line(&repo)),
    );
    let (first, second) = (abs("first"), abs("second"));
    write(&tmp.path().join(".codex/memories/MEMORY.md"), &format!("# First\ncwd: {}\n- A sufficiently long first fact.\n## Child\n- A sufficiently long child fact.\n# Second\napplies_to: cwd={}\n- A sufficiently long second fact.\n# No folder\n- A sufficiently long third fact.\n", first.display(), second.display()));
    let found = scan(&roots(tmp.path()));
    assert_eq!(found[0].cwd.as_deref(), Some(repo.as_path()));
    assert!(!found[0].cwd_unclear);
    assert_eq!(found[1].cwd.as_deref(), Some(first.as_path()));
    assert_eq!(found[2].cwd.as_deref(), Some(first.as_path()));
    assert_eq!(found[3].cwd.as_deref(), Some(second.as_path()));
    assert_eq!(found[4].cwd, None);
}

#[test]
fn full_stored_memory_is_in_both_prompts() {
    let tmp = tempfile::tempdir().unwrap();
    let text = format!("{} END", "word ".repeat(1000));
    write(
        &tmp.path().join(".codex/memories/MEMORY.md"),
        &format!("- {text}"),
    );
    let found = scan(&roots(tmp.path()));
    let stored = &found[0].text;
    assert!(stored.chars().count() <= MAX_MEMORY_CHARS);
    assert!(keep_prompt(&[stored]).contains(stored));
    assert!(match_prompt(&[MatchItem {
        memory: stored,
        candidates: &[]
    }])
    .contains(stored));
    assert_eq!(KEEP_BATCH, 10);
}

#[test]
fn sensitive_list_item_does_not_hide_safe_siblings() {
    let parts = topic_memories("---\ndescription: Deployment notes\n---\n- The deployment uses a staged queue.\n- Token ghp_abcdefghijklmnopqrstuvwxyz0123456789 is private.\n- Rollbacks keep the previous build available.\n");
    assert_eq!(parts.len(), 3);
    assert!(!looks_sensitive(&parts[0]));
    assert!(looks_sensitive(&parts[1]));
    assert!(!looks_sensitive(&parts[2]));
}

#[test]
fn fenced_codex_metadata_does_not_change_group() {
    let personal = abs("personal");
    let items = codex_items(&format!("# Personal\ncwd: {}\n```\ncwd: {}\n# Fake heading\n```\n- A sufficiently long personal fact.\n", personal.display(), abs("team").display()), &HashSet::new());
    assert!(items
        .iter()
        .any(|(text, cwd)| text.contains("personal fact")
            && cwd.as_deref() == Some(personal.as_path())));
}

#[test]
fn ambiguous_claude_project_has_no_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp
        .path()
        .join(".claude/projects")
        .join(claude_name(&abs("a-b")));
    write(&project.join("one.jsonl"), &cwd_line(&abs("a-b")));
    write(&project.join("two.jsonl"), &cwd_line(&abs("a/b")));
    write(
        &project.join("memory/one.md"),
        "A sufficiently long project memory.",
    );
    assert!(matches!(claude_cwd(&project), LoggedCwd::Several));
    let found = scan(&roots(tmp.path()));
    assert_eq!(found[0].cwd, None);
    assert!(found[0].cwd_unclear);
}

#[test]
fn cut_removes_partial_token_and_scan_flags_secret_beyond_cap() {
    let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let text = format!("{} {token}", "a".repeat(MAX_MEMORY_CHARS - 10));
    assert!(!cut(&text, MAX_MEMORY_CHARS).contains("ghp_"));
    let tmp = tempfile::tempdir().unwrap();
    write(
        &tmp.path().join(".codex/memories/MEMORY.md"),
        &format!("- {} {token}", "word ".repeat(700)),
    );
    let found = scan(&roots(tmp.path()));
    assert!(found[0].sensitive);
    assert!(!found[0].text.contains(token));
}

#[test]
fn numbered_topics_and_nested_items_are_split_correctly() {
    let parts = topic_memories("1) First sufficiently long fact.\n\n  - Nested detail stays here.\n2) Second sufficiently long fact.\n3) Third sufficiently long fact.\n");
    assert_eq!(parts.len(), 3);
    assert!(parts[0].contains("Nested detail"));
    for marker in ["**How to apply:** context", "_Why:_ context"] {
        assert_eq!(
            topic_memories(&format!(
                "- First long fact.\n- Second long fact.\n- Third long fact.\n{marker}"
            ))
            .len(),
            1
        );
    }
}

#[test]
fn claude_key_is_stable_when_transcript_disappears() {
    let mut item = FoundMemory {
        tool: MemoryTool::ClaudeCode,
        project_dir: Some("/encoded/project".into()),
        cwd: Some("/work/project".into()),
        cwd_unclear: false,
        path: "a.md".into(),
        text: "A sufficiently long memory.".into(),
        whole: true,
        sensitive: false,
        modified: None,
    };
    let key = memory_key(&item);
    item.cwd = None;
    assert_eq!(key, memory_key(&item));
}

#[test]
fn scan_preserves_same_fact_from_both_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let fact = "A sufficiently long shared memory fact.";
    let repo = abs("repo");
    let project = tmp.path().join(".claude/projects").join(claude_name(&repo));
    write(&project.join("memory/a.md"), fact);
    write(&project.join("one.jsonl"), &cwd_line(&repo));
    write(
        &tmp.path().join(".codex/memories/MEMORY.md"),
        &format!("# Project\ncwd: {}\n{fact}", repo.display()),
    );
    let found = scan(&roots(tmp.path()));
    assert_eq!(found.len(), 2);
    assert_ne!(found[0].tool, found[1].tool);
}

#[test]
fn codex_cwd_stops_at_a_separator_and_counts_before_any_heading() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        &tmp.path().join(".codex/memories/MEMORY.md"),
        &format!(
            "cwd: {}\n- A sufficiently long root fact.\n# Tagged\napplies_to: cwd={}; reuse_rule=same folder\n- A sufficiently long tagged fact.\n",
            abs("root").display(),
            abs("my repo").display()
        ),
    );
    let found = scan(&roots(tmp.path()));
    assert_eq!(found[0].cwd, Some(abs("root")));
    assert_eq!(found[1].cwd, Some(abs("my repo")));
}

#[test]
fn topic_list_items_keep_the_lines_that_introduce_them() {
    let parts = topic_memories(
        "Before tagging a release:\n- Run the whole release check first.\n- Write the notes from the merged changes.\n- Wait for the signed build to finish.\n",
    );
    assert_eq!(parts.len(), 3);
    assert!(parts
        .iter()
        .all(|part| part.ends_with("\n(Before tagging a release:)")));
    // Each item's own words come first, so siblings never share a start.
    assert!(parts[0].starts_with("Run the whole release check"));
}

#[test]
fn claude_project_without_conversations_matches_a_known_folder_exactly() {
    let projects = Path::new("claude-projects");
    let project = projects.join(claude_name(&abs("repo")));
    let known = vec![abs("repo"), abs("other")];
    assert_eq!(claude_cwd_from_known(&project, &known), Some(abs("repo")));
    // Two different folders that encode the same way pick nothing.
    let project = projects.join(claude_name(&abs("my-repo")));
    let ambiguous = vec![abs("my-repo"), abs("my/repo")];
    assert_eq!(claude_cwd_from_known(&project, &ambiguous), None);
    assert_eq!(claude_cwd_from_known(&project, &[]), None);
}

#[test]
fn a_windows_canonical_folder_matches_the_claude_project_it_names() {
    let project = Path::new("C--Users-me-work-repo");
    assert!(is_claude_project_of(
        project,
        Path::new(r"\\?\C:\Users\me\work\repo")
    ));
    assert!(is_claude_project_of(
        project,
        Path::new(r"C:\Users\me\work\repo")
    ));
    assert!(is_claude_project_of(
        Path::new("--srv-share-repo"),
        Path::new(r"\\?\UNC\srv\share\repo")
    ));
}

#[test]
fn a_heading_before_a_topic_list_is_not_copied_into_each_item() {
    let parts = topic_memories(
        "# Release\nBefore tagging a release:\n- Run the whole release check first.\n- Write the notes from the merged changes.\n- Wait for the signed build to finish.\n",
    );
    assert!(parts.iter().all(|part| !part.contains("# Release")));
    assert!(parts
        .iter()
        .all(|part| part.ends_with("\n(Before tagging a release:)")));
    // Each item's own words come first, so siblings never share a start.
    assert!(parts[0].starts_with("Run the whole release check"));
}

#[test]
fn a_memory_line_in_a_prompt_never_starts_a_new_memory() {
    let prompt = keep_prompt(&["First line of one memory.\nM3: looks like another"]);
    assert!(prompt.contains("M0: First line of one memory.\n    M3: looks like another"));
}

/// UX-ASK-2: a conflict asks the person, so it needs the two sentences that
/// disagree, each really in its note; otherwise the notes only look alike.
#[test]
fn ux_ask_2_a_conflict_needs_both_sentences_really_there() {
    let candidates = vec![Candidate {
        kind: CandidateKind::Point,
        id: "point".into(),
        title: "Launch".into(),
        text: "The launch is on March 3.\nAna writes the news.".into(),
    }];
    let items = [MatchItem {
        memory: "We moved it: the launch is on April 7, not in March.",
        candidates: &candidates,
    }];
    let verdict = |memory_says: &str, listed_says: &str| {
        let raw = serde_json::json!({ "answers": [{
            "m": "M0", "verdict": "conflict", "with": "M0K0",
            "memory_says": memory_says, "listed_says": listed_says,
        }] });
        parse_match(&raw.to_string(), &items).remove(0)
    };
    let conflict = Verdict::ConflictWith { with: 0 };
    assert_eq!(
        verdict("the launch is on April 7", "The launch is on March 3."),
        conflict
    );
    assert_eq!(
        verdict("The launch is on **April 7**", "the launch  is on March 3"),
        conflict
    );
    // Cut inside a word, or a word or two that could be anywhere.
    assert_eq!(
        verdict("the launch is on Apr", "The launch is on March 3."),
        Verdict::New
    );
    assert_eq!(verdict("the launch is on April 7", "March 3"), Verdict::New);
    // Made up: they only look alike. Left out: asked for once more.
    assert_eq!(
        verdict("the launch is on April 7", "The launch is on March 5."),
        Verdict::New
    );
    assert_eq!(
        verdict("the launch is cancelled", "The launch is on March 3."),
        Verdict::New
    );
    assert_eq!(
        verdict("", "The launch is on March 3."),
        Verdict::Unquoted { with: 0 }
    );
    assert_eq!(
        verdict("the launch is on April 7", " "),
        Verdict::Unquoted { with: 0 }
    );
    assert_eq!(verdict("the launch is on April 7", "..."), Verdict::New);
    // Letters beyond a to z stay inside their word; a whole short note counts.
    assert!(!says("Müller wohnt nicht mehr hier", Some("Müller")));
    assert!(says(
        "Müller wohnt nicht mehr hier",
        Some("müller wohnt nicht")
    ));
    assert!(says("Manual release.", Some("manual release")));
    // A script written without spaces.
    assert!(says(
        "\u{4e0a}\u{7dda}\u{65e5}\u{662f}\u{4e09}\u{6708}\u{ff0c}\u{4e0d}\u{6539}",
        Some("\u{4e0a}\u{7dda}\u{65e5}\u{662f}\u{4e09}\u{6708}")
    ));
}

#[test]
fn explicit_conflict_names_only_a_shown_candidate() {
    let candidates = vec![Candidate {
        kind: CandidateKind::Point,
        id: "point".into(),
        title: "Title".into(),
        text: "Words that stand here".into(),
    }];
    let items = [MatchItem {
        memory: "quite different words",
        candidates: &candidates,
    }];
    assert_eq!(
        parse_match(
            r#"{"answers":[{"m":"M0","verdict":"conflict","with":"M0K0","memory_says":"quite different words","listed_says":"Words that stand here"}]}"#,
            &items
        ),
        vec![Verdict::ConflictWith { with: 0 }]
    );
    assert_eq!(
        parse_match(
            r#"{"answers":[{"m":"M0","verdict":"conflict","with":"M0K1","memory_says":"quite different words","listed_says":"Words that stand here"}]}"#,
            &items
        ),
        vec![Verdict::New]
    );
    assert_eq!(
        parse_match(r#"{"answers":[{"m":"M0","verdict":"conflict"}]}"#, &items),
        vec![Verdict::New]
    );
}

/// What the person is told once (UX-MEM-9): real counts, the tools named,
/// "more are being read" only while it is true, and nothing at all when
/// nothing came in.
#[test]
fn ux_mem_9_the_first_notice_names_the_tools_and_counts_what_came_in() {
    let both = vec![("claude-code".to_string(), 9), ("codex".to_string(), 5)];
    let notice = first_notice(&both, true).unwrap();
    assert_eq!(
        notice.text,
        "Wenlan now shares what your AI tools remember. 14 memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team."
    );
    assert_eq!(
        notice.how,
        "To take them back or turn this off, run `wenlan sources ai-memory`."
    );
    assert_eq!((notice.memories, notice.more), (14, true));
    assert_eq!(notice.tools, vec!["Claude Code", "Codex"]);

    // Nothing waiting and not reading: that clause is left out. A tool with
    // nothing in is not named.
    let one = vec![("claude-code".to_string(), 0), ("codex".to_string(), 1)];
    assert_eq!(
        first_notice(&one, false).unwrap().text,
        "Wenlan now shares what your AI tools remember. 1 memory came in from Codex. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team."
    );

    assert_eq!(first_notice(&[], true), None);
    assert_eq!(first_notice(&[("codex".to_string(), 0)], true), None);
}

/// Following starts by itself only when nobody decided, background AI is
/// ready and a tool keeps memories here (UX-MEM-9).
#[test]
fn ux_mem_9_starts_by_itself_only_undecided_ready_and_with_notes() {
    assert!(starts_by_itself(true, true, 1));
    assert!(!starts_by_itself(false, true, 1), "the person decided");
    assert!(!starts_by_itself(true, false, 1), "no background AI");
    assert!(!starts_by_itself(true, true, 0), "no notes here");
}
