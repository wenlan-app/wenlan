// SPDX-License-Identifier: Apache-2.0
//! Subcommand implementations for the origin CLI.

pub mod about_you;
pub mod account;
pub mod activity;
mod activity_team;
pub mod agents;
pub mod ai_memory;
pub mod backup;
pub mod brief;
mod codex_hooks;
pub mod curate;
pub mod entities;
pub mod export;
pub mod fix;
pub mod follow;
pub mod github;
pub mod handoff;
pub mod held;
pub mod home_bin;
pub mod icon;
pub mod ingest;
pub mod init;
pub mod lint;
pub mod list;
pub mod login;
pub mod mcp;
pub mod outbox;
pub mod page_tools;
pub mod pages;
pub(crate) mod person_way;
pub mod recall;
mod receipt;
pub mod rulesync;
pub mod service;
pub mod setup;
mod setup_report;
pub mod skills;
pub mod space;
pub mod status;
pub mod store;
pub mod sweep;
pub mod team;
pub mod tool;
pub mod undo;
pub mod web;
pub mod wiki;
pub mod wiki_refresh;

#[cfg(not(target_os = "windows"))]
pub use service::service_unit_path;
pub use service::{is_installed, restart, SERVICE_LABEL};

/// One line per hit: its title, the day it last changed, and whether it is a
/// page waiting for an update (UX-FIND-10).
pub(crate) fn format_search_titles(results: &[wenlan_types::memory::SearchResult]) -> String {
    let mut output = String::new();
    for result in results {
        let title = if result.title.is_empty() {
            &result.content
        } else {
            &result.title
        };
        output.push_str(title.lines().next().unwrap_or("(no title)"));
        let day = (result.last_modified > 0)
            .then(|| chrono::DateTime::from_timestamp(result.last_modified, 0))
            .flatten()
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            });
        push_day(&mut output, day.as_deref(), result.waiting_for_update);
        output.push_str(asked(result));
        output.push('\n');
    }
    output
}

/// What follows the title of one that only says what the person asked (UX-FIND-11).
pub(crate) fn asked(result: &wenlan_types::memory::SearchResult) -> &'static str {
    if result.open_question {
        " (open question)"
    } else {
        ""
    }
}

/// The day a result last changed and whether it waits, after its title.
pub(crate) fn push_day(output: &mut String, day: Option<&str>, waiting: bool) {
    match (day, waiting) {
        (Some(day), true) => output.push_str(&format!(" ({day}, waiting for an update)")),
        (Some(day), false) => output.push_str(&format!(" ({day})")),
        (None, true) => output.push_str(" (waiting for an update)"),
        (None, false) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::format_search_titles;
    use wenlan_types::memory::SearchResult;

    pub(super) fn page(title: &str, source_id: &str) -> SearchResult {
        SearchResult {
            waiting_for_update: false,
            open_question: false,
            on_hold: None,
            matched_section: None,
            basis: Vec::new(),
            code_basis: Vec::new(),
            id: "p1".to_string(),
            content: "First page line\nSecond page line".to_string(),
            source: "page".to_string(),
            source_id: source_id.to_string(),
            title: title.to_string(),
            url: None,
            chunk_index: 0,
            last_modified: 0,
            score: 0.9,
            chunk_type: None,
            language: None,
            semantic_unit: None,
            memory_type: None,
            space: None,
            source_agent: None,
            confidence: None,
            confirmed: None,
            stability: None,
            supersedes: None,
            summary: None,
            entity_id: None,
            entity_name: None,
            quality: None,
            importance: None,
            event_date: None,
            is_archived: false,
            is_recap: false,
            structured_fields: None,
            retrieval_cue: None,
            source_text: None,
            content_hash: None,
            raw_score: 0.0,
            version: 0,
            pending_revision: false,
            merged_from: None,
            last_delta_summary: None,
        }
    }

    #[test]
    fn renders_only_titles() {
        let pages = [page("Release", "mem_1"), page("Plan", "/private/plan.md")];
        assert_eq!(format_search_titles(&pages), "Release\nPlan\n");
    }

    #[test]
    fn ux_find_10_a_title_carries_its_day_and_says_when_the_page_waits() {
        let mut old = page("Positioning", "page_1");
        old.last_modified = 1_763_294_400;
        let mut waiting = old.clone();
        waiting.waiting_for_update = true;
        assert_eq!(
            format_search_titles(&[old, waiting]),
            "Positioning (2025-11-16)\nPositioning (2025-11-16, waiting for an update)\n"
        );
    }

    #[test]
    fn ux_find_11_a_title_says_it_is_only_a_question() {
        let mut asked = page("Tram 28 at night", "mem_1");
        asked.last_modified = 1_763_294_400;
        asked.open_question = true;
        assert_eq!(
            format_search_titles(&[asked]),
            "Tram 28 at night (2025-11-16) (open question)\n"
        );
    }

    #[test]
    fn falls_back_to_first_content_line_without_title() {
        let pages = [page("", "page-source-2")];
        assert_eq!(format_search_titles(&pages), "First page line\n");
    }

    #[test]
    fn empty_pages_render_nothing() {
        assert_eq!(format_search_titles(&[]), "");
    }
}
