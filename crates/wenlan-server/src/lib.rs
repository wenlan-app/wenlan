// SPDX-License-Identifier: Apache-2.0
//! Library target for integration-testing the HTTP router.
//!
//! Only the modules needed by `tests/` are re-exported here. The binary
//! entry-point (`main.rs`) continues to own the daemon lifecycle.

// A test may hold a state guard on purpose, for example to prove that a request waits for it.
#![cfg_attr(test, allow(clippy::await_holding_invalid_type))]

pub mod about_you_routes;
pub mod account_routes;
pub mod activity_routes;
pub mod activity_tag_routes;
pub mod agent_presence;
pub mod ai_memory_import;
pub mod ai_memory_session;
pub mod ambient_routes;
pub mod brief_files;
pub mod brief_plain_night;
pub mod brief_routes;
pub mod briefing_routes;
pub mod check_routes;
pub mod cloud_files;
pub mod cloud_gateway;
pub mod cloud_locator;
pub mod cloud_pass;
pub mod code_basis_routes;
pub mod community_routes;
pub mod config_routes;
mod conversation_model;
pub mod conversation_routes;
pub mod daily_backup;
pub mod decisions_routes;
pub mod embedding_backfill;
pub mod entity_graph_routes;
pub mod error;
pub mod file_bytes;
pub mod files_mirror;
pub mod folder_check_routes;
pub mod github_folder_routes;
pub mod github_library_routes;
pub mod github_sign_in_routes;
mod host_activity;
pub mod icon_supervisor;
pub mod import_routes;
pub mod indexed_files_routes;
pub mod ingest_batcher;
pub mod ingest_routes;
pub mod knowledge_routes;
pub mod lifecycle;
pub mod lint_routes;
pub mod maintenance_coordinator;
mod member_folders;
mod member_view;
pub mod memory_detail_routes;
pub mod memory_revision_routes;
pub mod memory_routes;
pub mod memory_topics;
pub mod note_routes;
pub mod onboarding_routes;
pub mod original_routes;
pub mod outbox;
pub mod outbox_routes;
pub mod page_basis_routes;
pub mod page_export_routes;
pub mod page_files_routes;
pub mod page_look_routes;
pub mod page_map_routes;
pub mod page_routes;
pub mod palace_routes;
pub mod person_key;
pub mod pinned_memory_routes;
pub mod profile_agents_routes;
pub mod profile_narrative_routes;
pub mod read_scope;
pub mod refinery_routes;
pub mod remote_link_routes;
pub mod repair_operation_routes;
pub mod repair_prepare_operation_routes;
pub mod repair_read_routes;
pub mod repair_routes;
pub mod repair_runtime_routes;
pub mod repo_wiki_daily;
pub mod repo_wiki_routes;
pub mod research_dispute_routes;
pub mod research_routes;
mod route_registry;
pub mod router;
pub mod routes;
mod rulesync_apply;
mod rulesync_checkout;
mod rulesync_checkout_local;
mod rulesync_checkout_skills;
mod rulesync_layers;
mod rulesync_registry;
mod rulesync_routes;
mod rulesync_shared_answers;
pub mod sentence_check;
pub mod who_may;
pub use rulesync_routes::recover_rulesync_on_startup;
pub use rulesync_routes::watch::RulesWatch;
mod rulesync_settings_routes;
pub mod runtime_observation;
pub mod scheduler;
pub mod security;
pub mod sensitive_read_routes;
pub mod sentence_routes;
pub mod session_routes;
pub mod skill_grow;
pub mod skill_registry_routes;
mod slow_save;
pub mod snapshot_routes;
pub mod source_annotation_routes;
pub mod source_lifecycle_routes;
pub mod source_routes;
pub mod space_header;
pub mod spaces_routes;
pub mod state;
pub mod steep_new_routes;
pub mod steep_routes;
pub mod team_actor;
mod team_firewall;
mod team_policy;
pub mod team_routes;
mod team_session;
pub mod telemetry;
pub mod telemetry_routes;
pub mod theme_routes;
pub mod things_intake;
mod things_read_pages;
pub mod things_routes;
pub mod trust_scan_routes;
pub mod truth_guard;
pub mod untold_routes;
mod web_fetch;
pub mod web_fetch_routes;
mod web_static;
pub mod websocket;
pub mod weekly_rules;

#[cfg(test)]
mod large_library_fixture;

#[cfg(test)]
#[path = "brief_files_test.rs"]
mod brief_files_test;

#[cfg(test)]
#[path = "lint_endpoint_test.rs"]
mod lint_endpoint_test;

#[cfg(test)]
#[path = "repair_endpoint_test.rs"]
mod repair_endpoint_test;

#[cfg(test)]
#[path = "truth_error_seam_test.rs"]
mod truth_error_seam_test;

#[cfg(test)]
#[path = "presence_review_test.rs"]
mod presence_review_test;

#[cfg(test)]
mod space_limit_test;

#[cfg(test)]
#[path = "truth_status_test.rs"]
mod truth_status_test;

#[cfg(test)]
#[path = "daemon_structure_test.rs"]
mod daemon_structure_test;

/// Shared mutex for tests that mutate the process-wide `WENLAN_DATA_DIR` env
/// var. Rust tests run in parallel by default, so any test that swaps this env
/// var must hold this single crate-level lock for the full guard lifetime.
#[cfg(test)]
pub(crate) static TEST_DATA_DIR_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();

// cmd_* modules contain main-only CLI logic; not re-exported.
