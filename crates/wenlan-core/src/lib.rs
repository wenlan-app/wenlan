// SPDX-License-Identifier: Apache-2.0
//! Core business logic for the Wenlan memory system.
//!
//! This crate contains memory storage, retrieval, embeddings, LLM processing,
//! and all non-UI logic. It is being extracted from the Tauri app crate
//! incrementally; the current set of modules is the zero-dependency slice
//! moved in phase 3a.

pub use wenlan_types;

pub mod about_you;
pub mod about_you_night;
pub mod account;
pub mod agent_cli_llm;
pub mod ai_memory_import;
pub mod attachments;
pub mod authorship;
pub mod brief_plain;
pub mod brief_text;
pub mod briefing;
pub mod browser_open;
pub mod cache;
pub mod chat_check;
pub mod chat_import;
pub mod chunker;
pub mod citations;
pub mod claim_judge;
pub mod classify;
pub mod code_anchor;
pub mod code_basis;
pub mod code_basis_follow;
pub mod code_basis_recheck;
pub mod community_grouping;
pub mod community_partition;
pub mod community_routing;
pub mod config;
pub mod contradiction;
pub mod contradiction_fix;
pub mod conversation_intake;
pub mod data_lock;
pub mod db;
pub mod decay;
mod derived_artifact_state;
pub mod diagrams;
pub mod disk;
pub mod document_enrichment;
#[cfg(test)]
mod drift_guard;
pub mod edge_grounding;
pub mod engine;
pub mod env_compat;
pub mod error;
pub mod eval;
pub mod events;
pub mod export;
pub mod extract;
pub mod faithfulness;
pub mod folder_check;
pub(crate) mod folder_looks;
pub mod folder_read;
pub mod github_folder;
pub mod github_sign_in;
pub mod home_bin;
pub mod housekeeping;
pub mod importer;
pub mod ingest;
pub mod kg;
pub mod kg_quality;
pub mod linked_vault;
pub mod lint;
pub mod llm_provider;
pub mod loosens;
pub mod maintenance;
pub mod member_view;
pub mod memory_projects;
pub mod memory_topics;
pub mod menubar;
pub mod migrate_rename;
pub mod migrations;
pub mod narrative;
pub mod night_tidy;
pub mod on_device_models;
pub mod onboarding;
pub mod origin;
mod page_addition;
pub mod page_body;
mod page_catch_up;
pub mod page_check;
pub mod page_files;
mod page_fit;
pub mod page_history;
pub mod page_look;
pub mod page_map_improve;
pub mod page_markdown;
pub mod page_outline;
pub mod page_projection_tracker;
pub mod page_titles;
pub mod page_waits;
pub mod pages;
pub mod pages_folder;
pub mod palace;
pub mod pdf_citations;
pub mod person_key;
pub mod post_ingest;
pub mod post_write;
pub mod presence;
pub mod privacy;
pub mod prompts;
pub mod provenance;
pub mod quality_gate;
pub mod read_scope;
pub mod reading_copy;
pub mod reconcile;
pub mod refinery;
pub mod repair;
pub mod repair_plan;
pub mod repo_wiki;
pub mod repo_wiki_ci;
pub mod repo_wiki_github;
pub mod reranker;
pub(crate) mod retrieval;
pub use retrieval::integrity::tool_cut_off_refusal;
pub mod router;
pub mod rule_auto;
pub mod rule_evidence;
pub mod rulesync_adopt;
pub mod rulesync_personal;
pub mod rulesync_personal_files;
pub mod rulesync_renderer;
pub mod rulesync_rule_plan;
pub mod rulesync_settings;
pub mod rulesync_skill;
pub mod rulesync_team;
pub mod rulesync_team_part;
pub mod said_lines;
pub mod saved_rules;
pub mod schema;
pub mod sentences;
pub mod shared_space;
pub mod sidebar_order;
pub mod skill_grow;
pub mod skill_locations;
pub mod skill_registry;
pub mod source_check;
pub mod sources;
pub mod space_context;
pub mod space_folders;
pub mod steep;
pub mod steep_new;
pub mod steep_organize;
pub mod store;
pub mod synthesis;
pub mod tags;
pub mod team;
pub mod team_library;
pub(crate) mod temporal_query;
#[cfg(test)]
pub(crate) mod test_log;
pub mod theme;
pub mod topic_match;
pub mod transcript_lines;
pub mod trust_scan;
pub mod truth_adapter;
pub mod truth_contract;
pub mod truth_manifest;
pub mod tuning;
pub mod typed_line;
pub mod vault_notes;
pub mod vocab;
pub mod weekly_retro;

// Re-exports for convenience.
pub use error::WenlanError;
pub use events::{EventEmitter, NoopEmitter};

/// Crate version. Release builds report the bare `CARGO_PKG_VERSION`; local
/// source builds append a `+g<sha8>` dev suffix (emitted by build.rs) so the
/// version-drift nudges can tell a dev daemon from a released one.
pub fn version() -> &'static str {
    concat!(env!("CARGO_PKG_VERSION"), env!("WENLAN_VERSION_SUFFIX"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_keeps_semver_prefix() {
        // The dev suffix (if any) is appended, never replaces the base version.
        assert!(version().starts_with(env!("CARGO_PKG_VERSION")));
    }

    // `wenlan-server --version` reports its own crate version via clap and
    // never calls this function, so it cannot prove the WENLAN_RELEASE_VERSION
    // marker build.rs reads (issue #606). This test is the only surface that
    // does: it prints the built-in version for a human comparing the three
    // build scenarios. `WENLAN_RELEASE_MARKER` (build.rs) records whether the
    // marker matched this crate's own version, independent of the git-tag
    // check `is_release_build` also honors — when it is `matched`, the bare
    // version is asserted exactly; otherwise (`mismatch` or `absent`, which
    // both legitimately fall back to a real tag-based release or a local dev
    // build) either shape is accepted. A mutation that computed
    // `is_release_build` from the git tag alone while still reporting
    // `matched` would slip past the loose branch but fails the exact one —
    // that is the regression this test exists to catch.
    #[test]
    fn version_matches_bare_or_dev_suffix_shape() {
        let v = version();
        eprintln!("wenlan_core::version() = {v}");
        let base = env!("CARGO_PKG_VERSION");
        let marker = env!("WENLAN_RELEASE_MARKER");
        if marker == "matched" {
            assert_eq!(
                v, base,
                "WENLAN_RELEASE_MARKER=matched but version() is {v:?}, not the bare crate version {base:?}"
            );
        } else {
            assert!(
                v == base
                    || (v.starts_with(base)
                        && v[base.len()..].starts_with("+g")
                        && v.len() == base.len() + 10),
                "version {v:?} is neither the bare crate version {base:?} nor a `+g<sha8>` dev build"
            );
        }
    }
}
