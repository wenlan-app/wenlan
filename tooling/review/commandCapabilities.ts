// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Commands exercised by the fixture-only Review product surface.
 *
 * This is an allowlist, not a claim that Review mirrors every production IPC
 * command. `tooling/review/tauri-core.ts` rejects commands outside this contract.
 */
export const REVIEW_COMMAND_CAPABILITIES = {
  navigationAndHome: [
    "should_show_wizard",
    "local_setup_completed",
    "set_traffic_lights_visible",
    "set_editor_composing",
    "set_setup_completed",
    // The app's language for what Wenlan writes; the fixture keeps nothing.
    "set_ui_language",
    // Shared app shell preflight status; the Review fixture has no OS service
    // manager, so it reports the ordinary ready state.
    "get_startup_preflight_status",
    // The app shell asks for the active custom theme on start; the fixture
    // has none, so the built-in look stays.
    "get_active_theme",
    "search",
    "search_pages",
    "search_entities_cmd",
    "list_spaces",
    // Library-derived working rules are off in Review. The read still belongs
    // to shared navigation because every Space page asks it before deciding
    // whether the one-time panel exists.
    "get_skills_from_library_enabled",
    "list_space_rules_suggestions",
    "accept_space_rules",
    "decline_space_rules",
    "set_skills_from_library",
    "get_weekly_rules_enabled",
    "set_weekly_rules",
    "refresh_skills",
    "undo_space_rules",
    "list_skill_suggestions",
    "apply_skill_suggestion",
    "dismiss_skill_suggestion",
    "undo_skill_suggestion",
    "list_skill_borrow_records",
    "get_rules_delivery",
    "get_space_rules",
    // The fixture keeps no saved rule, so no rules page offers Remove; the
    // command still answers.
    "remove_saved_rule",
    // Skills › Find skills: the fixture answers with example skills, never
    // skills.sh, and keeps what was installed for the session only.
    "skills_search",
    "skills_preview",
    "skills_install",
    "skills_installed",
    "rules_setup_held_skills",
    "skills_refresh",
    "skills_scan_local",
    "skills_import_local",
    "skills_set_additions",
    "skills_set_scope",
    "skills_remove",
    "skills_remove_preview",
    // The foot of the sidebar asks who is signed in, and whether anyone can
    // sign in yet; nobody is and nobody can here.
    "github_sign_in",
    "wenlan_account",
    // What this Wenlan shares with people; the fixture shares nothing.
    "list_shares",
    // Spaces lists the pages of teams this person joined; the fixture joined none.
    "team_joined_library",
    // Page Info asks where the page was sent; the fixture sent nothing.
    "team_library_sent",
    // Home asks once about AI changes to a newly linked Obsidian vault; the
    // fixture links none, so no question shows.
    "list_linked_vaults",
    // Home's "what you're working on": active Brief items across Spaces.
    "list_working_on",
    "list_memories_cmd",
    "list_memories_by_ids",
    "get_memory_stats_cmd",
    "get_home_stats",
    "list_recent_retrievals",
    "list_recent_changes",
    // Private Activity's own saves; fixtures keep no versions to list.
    "list_recent_version_changes",
    "list_recent_memories",
    "list_recent_pages",
    "list_entities_cmd",
    "get_knowledge_graph_cmd",
    "get_profile",
    "list_agents",
    "list_agent_activity",
    "list_onboarding_milestones",
    "acknowledge_onboarding_milestone",
    "get_briefing",
    "get_space_brief",
    "get_pending_contradictions",
    "get_truth_status",
    "active_import_batches_cmd",
    // The toolbar Activity button reads it on every screen.
    "get_activity",
    "get_background_ai_enabled",
    // The main shell reads routing once per launch, to give an unpinned
    // background job a source. Shared chrome, so it belongs in the contract
    // rather than in a list of screens that are allowed to fail.
    "get_resolved_routing",
    // The main shell asks once per launch whether a wenlan://pair link
    // opened the app. Shared chrome, so it belongs in the contract.
    "take_remote_pairing_link",
    // It also asks whether a wenlan://page or wenlan://memory link is waiting.
    "take_open_link",
    // The same shell listens for "Web access stopped on its own" and asks for
    // the one pending notice. Shared chrome, so it belongs in the contract.
    "take_remote_access_notice",
    // The home lists vault notes an AI wants to change. Fixtures have no
    // vault, so it answers with an empty list.
    "list_note_proposals",
  ],
  // Web access (the relay) requests. The fixture shows no live connection, so
  // these answer from baseResponses with the quietest shape; they exist so the
  // approval dialog, a denied request and a renewed key dispatch through the
  // Review runtime instead of falling through to "Unknown Tauri command".
  remoteAccess: [
    "lookup_remote_pairing",
    "deny_remote_pairing",
    "renew_remote_access",
  ],
  backgroundAi: [
    // Fixture-only preference state; this never starts a background service.
    "set_background_ai_enabled", "get_pages_in_chat", "set_pages_in_chat",
    "get_pages_in_chat_beside_model", "set_pages_in_chat_beside_model",
  ],
  wikiAndPages: [
    // Isolated in-memory folders; these never touch a native knowledge root.
    "knowledge_folders_list",
    "knowledge_folder_create",
    "knowledge_folder_rename",
    "knowledge_folder_delete",
    // The one-time "a folder per Space" question; the fixture says it was
    // already answered no, so nothing moves and no question shows.
    "get_space_folders",
    "page_move",
    "page_set_space",
    "list_pages",
    "get_page",
    "list_pages_explicit_browse",
    "get_page_explicit_browse",
    "create_page",
    "rename_page",
    "update_page",
    "fix_page_range",
    "fix_page_source",
    "undo_fix_page_source",
    "get_fix_tool",
    "delete_page",
    "archive_page",
    "restore_page",
    "redistill_page",
    "daemon_version",
    "get_system_info",
    "record_page_editor_diagnostic",
    "review_page",
    "page_review_supported",
    "get_page_links",
    "set_page_review_required",
    // The AI's proposals for the person's sentences (UX-WHO-2).
    "get_page_sentences",
    "accept_sentence_proposal",
    "reject_sentence_proposal",
    "revert_page_sentences",
    "flag_page_sentence",
    "recheck_page_sentence",
    "mark_page_basis",
    "unmark_page_basis",
    "confirm_page_basis",
    "get_page_basis_diff",
    "list_basis_pending",
    "list_code_basis_pending",
    "confirm_page_code_basis",
    "remove_page_code_basis",
    "get_page_code_basis_lines",
    "get_page_revisions",
    "get_page_version",
    "get_page_sources",
    // Fixtures have no AI conversations; both answer with the quiet shape.
    "get_page_sessions",
    "get_session_detail",
    // Fixtures keep no originals: no page names one.
    "get_page_original",
    // Fixtures give no page a look.
    "get_page_look",
    // Fixtures have no things: the list is empty and no id resolves.
    "list_things",
    // Home's "not written yet" line: the fixture sets nothing aside.
    "list_set_aside_material",
    "list_thing_night_points",
    "get_thing",
    "get_thing_map",
    "search_conversations",
    "get_conversation_lines",
    "get_memory_said",
    "rename_thing",
    "hide_thing",
    "move_session_thing",
    "answer_thing_merge",
    "undo_thing_dream",
    "undo_thing_tidy",
    "undo_nights",
    "get_old_memory_pass",
    "undo_old_memory_pass",
    "get_ai_memory_import",
    "get_ai_memory_sources",
    "get_memory_notes",
    "start_ai_memory_import",
    "stop_ai_memory_import",
    "undo_ai_memory_tool",
    "follow_ai_memory_tool",
    "sort_memory_topics",
    "tell_ai_memory_import",
    "answer_thing_map_proposal",
    "list_registered_sources",
  ],
  research: [
    "get_research_dispute", "decide_research_dispute",
    "get_research_rules", "save_research_rules", "list_research_runs", "create_research_run", "get_research_run", "update_research_run",
    "accept_research_classification", "merge_research_tags",
    "get_source_lifecycle", "set_source_lifecycle", "resolve_source_reference",
    "get_zotero_disconnect_preview", "list_zotero_items",
  ],
  pageDrafts: [
    "create_page_draft",
    "update_page_draft",
    "publish_page_draft",
    "discard_page_draft",
  ],
  pageMap: [
    "get_page_map",
    "improve_page_map",
    "create_page_map_node",
    "patch_page_map_node",
    "delete_page_map_node",
    "put_page_map_layout",
  ],
  sourceAnnotations: [
    "get_source_annotation",
    "update_source_annotation",
  ],
  refinement: [
    "distill_review",
    "list_new_material",
    "list_refinements",
    "accept_refinement",
    "reject_refinement",
    "list_pending_revisions",
    "list_unconfirmed_memories",
    "confirm_memory",
    "delete_memory",
    "get_memory_detail",
    "get_pending_revision",
    "get_enrichment_status",
    "get_version_chain_cmd",
    "get_memory_revisions",
    "repair_recovery",
    "repair_resume_runtime",
    "repair_operation_status",
    "repair_cancel",
    "repair_prepare_operation",
    "repair_prepare_operation_status",
    "repair_prepare_operation_cancel",
  ],
  memoryActions: [
    "update_memory_cmd",
    "reclassify_memory_cmd",
    "set_stability_cmd",
    "delete_file_chunks",
    "pin_memory",
    "unpin_memory",
  ],
  spaces: [
    "get_space",
    "create_space",
    "update_space",
    "delete_space",
    "confirm_space",
    "toggle_space_starred",
    "reorder_space",
    "get_about_you",
    "save_about_you",
    "undo_about_you",
    "get_sidebar_order",
    "set_sidebar_order",
    // The Space header asks whether the Space has a repository to offer. The
    // fixture answers with none, so the GitHub button stays hidden.
    "get_repo_wiki",
    "suggest_repo_wiki",
    "get_repo_wiki_github",
  ],
  entityDetail: [
    "get_entity_detail_cmd",
    "add_observation_cmd",
    "update_observation_cmd",
    "delete_observation_cmd",
    "confirm_observation_cmd",
    "confirm_entity_cmd",
    "change_entity_type_cmd",
    "delete_entity_cmd",
  ],
  entitiesView: [
    "query_entities_cmd",
    "archive_entities_cmd",
    "restore_entities_cmd",
  ],
  cartography: [
    "list_communities",
    "list_community_members",
  ],
  existingUtilityReads: [
    "get_clipboard_enabled",
    "list_all_tags",
    "list_indexed_files",
  ],
  // Settings, General: the OKF bundle export. The fixture answers with an
  // empty bundle; a real export needs the daemon to write a folder.
  pageExport: [
    "export_pages_as_okf", "capture_page_export", "list_page_export_versions", "get_page_export_bundle",
  ],
} as const;

export type ReviewCommandArea = keyof typeof REVIEW_COMMAND_CAPABILITIES;
export type ReviewCommand =
  (typeof REVIEW_COMMAND_CAPABILITIES)[ReviewCommandArea][number];

const REVIEW_COMMAND_ALLOWLIST: ReadonlySet<string> = new Set(
  Object.values(REVIEW_COMMAND_CAPABILITIES).flat(),
);

export function isReviewCommand(command: string): command is ReviewCommand {
  return REVIEW_COMMAND_ALLOWLIST.has(command);
}
