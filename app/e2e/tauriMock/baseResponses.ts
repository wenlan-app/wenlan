// SPDX-License-Identifier: AGPL-3.0-only
import { TauriMockArgumentError, UnknownTauriCommandError } from "./errors";

// Mirrors `COMMUNITY_READ_SCHEMA_VERSION` in app/ui/lib/tauri.ts; kept as a
// literal here for the same reason runtime.ts keeps PAGE_EDIT_DAEMON_FLOOR —
// the mock must not import back through the review invoke alias.
const COMMUNITY_READ_SCHEMA_VERSION = "community-read-v1";

type BaseResponseContext = {
  readonly activityRows: readonly Record<string, unknown>[];
  readonly memoryCount: number;
};

function optionalString(args: unknown, key: string): string | null {
  const value = typeof args === "object" && args !== null ? Reflect.get(args, key) : undefined;
  return typeof value === "string" ? value : null;
}

/** Set this global before the app boots to give one spec a routing answer:
 *  `page.addInitScript(() => { window.__WENLAN_MOCK_RESOLVED_ROUTING__ = {...} })`.
 *  The shape is `ResolvedRouting` from app/ui/lib/tauri.ts. */
export const MOCK_RESOLVED_ROUTING_KEY = "__WENLAN_MOCK_RESOLVED_ROUTING__";

/** What `get_resolved_routing` answers.
 *
 *  The default is null, and null means one specific thing: a daemon old enough
 *  to have no routing endpoint. It is NOT "nothing is pinned" — that is a real
 *  answer with `mode: "unconfigured"`. The fixture claims the older daemon
 *  because that is the state with no behavior to get wrong: the launch-time pin
 *  fill reads routing on every mount of the main shell and writes nothing on
 *  null, and Home keeps its original copy.
 *
 *  A spec that needs a real routing state, such as the unpinned everyday job
 *  that makes Home offer "Choose a model", sets the override above instead of
 *  changing this default for every other spec. */
/** Set this global before the app boots to give one spec home's "what you're
 *  working on" items: `window.__WENLAN_MOCK_WORKING_ON__ = [...]`. The shape is
 *  `WorkingOnItem[]` from app/ui/lib/tauri.ts. The default is no active work. */
export const MOCK_WORKING_ON_KEY = "__WENLAN_MOCK_WORKING_ON__";

function workingOn(): unknown {
  const override = Reflect.get(globalThis, MOCK_WORKING_ON_KEY);
  return Array.isArray(override) ? override : [];
}

function resolvedRouting(): unknown {
  const override = Reflect.get(globalThis, MOCK_RESOLVED_ROUTING_KEY);
  return override === undefined ? null : override;
}

export function baseResponse(command: string, args: unknown, context: BaseResponseContext): unknown {
  switch (command) {
    // The early-open path stays off here so specs keep the daemon-backed gate.
    // On no team: the sidebar waits for these three before showing any page.
    case "list_shares": return { shares: [] };
    case "team_status": return { team: null, members: [], spaces: [] };
    case "team_memberships": return [];
    case "should_show_wizard": case "local_setup_completed": case "get_clipboard_enabled": return false;
    // The fixture has no native startup service to repair; shared shell chrome
    // can proceed as if preflight succeeded.
    case "get_startup_preflight_status": return "ready";
    // No custom theme in a fixture: the app keeps its built-in look.
    case "get_active_theme": return { revision: "builtin", tokens: {}, problems: [] };
    case "get_remote_access_profile": return null;
    case "get_remote_access_status": return { status: "off" };
    case "set_traffic_lights_visible": case "set_editor_composing": case "set_setup_completed": case "set_ui_language": return null;
    case "list_agent_activity": return context.activityRows;
    case "list_agents": return [{ id: "agent-claude-code", name: "claude-code", display_name: "Claude Code", agent_type: "claude-code", description: null, enabled: true, trust_level: "full", last_seen_at: 1_783_728_000, memory_count: context.memoryCount, created_at: 1_783_728_000, updated_at: 1_783_728_000 }];
    case "search_pages": case "search_entities_cmd": case "list_recent_retrievals": case "list_recent_changes": case "list_recent_version_changes": case "list_recent_memories": case "list_unconfirmed_memories": case "list_recent_pages": case "list_onboarding_milestones": case "list_pending_revisions": case "get_pending_contradictions": return [];
    case "get_memory_stats_cmd": return { total: context.memoryCount, new_today: 0, confirmed: context.memoryCount, domains: [], by_type: [] };
    case "get_home_stats": return { total: context.memoryCount, new_today: 0, confirmed: context.memoryCount, total_ingested: 0, active_insights: 0, distilled_today: 0, distilled_all: 0, sources_archived: 0, times_served_today: 0, words_saved_today: 0, times_served_week: 0, words_saved_week: 0, times_served_all: 0, words_saved_all: 0, corrections_active: 0, top_memories: [] };
    // The sidebar status line mounts on EVERY page, so an unregistered
    // get_activity would make the default arm throw for every spec in the
    // suite, not just the activity ones. Up to date with empty assets is
    // the quietest shape: one still line, no counts, no popover content.
    case "get_activity": return {
      state: "up_to_date",
      last_activity_at: null,
      assets: [
        { kind: "memories", state: "idle", done: 0, total: 0, blocked: 0, steps: [] },
        { kind: "entities", state: "idle", done: 0, total: 0, blocked: 0, steps: [] },
        { kind: "pages", state: "idle", done: 0, total: 0, blocked: 0, steps: [] },
      ],
      everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
      synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
      refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
    };
    case "get_resolved_routing": return resolvedRouting();
    // No fixture Space is bound to a repository or has code pages to offer.
    case "get_repo_wiki": return null;
    case "suggest_repo_wiki": return { candidates: [] };
    case "get_repo_wiki_github": return { gh_ready: false, workflow: "missing" };
    // The main shell asks on every launch whether a wenlan://pair link is waiting.
    case "take_remote_pairing_link": return null;
    // Nor is a wenlan://page or wenlan://memory link.
    case "take_open_link": return null;
    // Web access stopped on its own: the fixture never stops, so no notice waits.
    case "take_remote_access_notice": return null;
    // A short code finds the one synthetic request. The fixture knows no relay,
    // so the host is the only identity it can offer, and it is not a known app.
    case "lookup_remote_pairing": return {
      pairingId: "a".repeat(64),
      clientId: "synthetic-client-for-review-0123456789",
      resource: "https://relay.wenlan.app/mcp",
      scopes: ["wenlan:query"],
      expiresAt: 1_783_728_000_000 + 600_000,
      clientName: null,
      redirectHost: "example.com",
      knownClient: false,
    };
    case "deny_remote_pairing": return null;
    case "renew_remote_access": return { status: "off" };
    case "get_profile": case "get_pending_revision": return null;
    // Review has no library-derived working-rules state. Keeping the setting
    // off prevents fixture navigation from inventing a suggestion or usage.
    case "get_skills_from_library_enabled": return false;
    case "set_skills_from_library": return null;
    case "get_weekly_rules_enabled": return true;
    case "set_weekly_rules": return null;
    case "list_space_rules_suggestions": case "list_skill_suggestions": case "list_skill_borrow_records": return [];
    case "get_rules_delivery": return { tools: [] };
    case "get_space_rules": return { space_id: "", space_name: optionalString(args, "space") ?? "", rules_page_id: null, lines: [] };
    case "remove_saved_rule": return { status: "removed", id: optionalString(args, "id") ?? "", page_id: "", page_title: "", message: "" };
    case "refresh_skills": return { spaces_considered: 0, spaces_unchanged: 0, spaces_updated: 0, suggestions: 0, failures: 0, model_calls: 0 };
    case "accept_space_rules": return { space_id: optionalString(args, "spaceId") ?? "", status: "accepted", rules_page_id: null, undo_available: false };
    case "decline_space_rules": return { space_id: optionalString(args, "spaceId") ?? "", status: "declined", rules_page_id: null, undo_available: false };
    case "undo_space_rules": return { space_id: optionalString(args, "spaceId") ?? "", status: "undone", rules_page_id: null, undo_available: false };
    case "apply_skill_suggestion": case "dismiss_skill_suggestion": case "undo_skill_suggestion": throw new TauriMockArgumentError(command, "suggestionId");
    case "list_working_on": return workingOn();
    // The fixture has no things of its own yet, so home shows Brief items.
    case "list_things": return [];
    case "list_thing_night_points": return [];
    // The fixture has no AI conversations, so search finds none of their words.
    case "search_conversations": return [];
    case "get_briefing": return { content: "", new_today: 0, primary_agent: null, generated_at: 1_783_728_000, is_stale: false };
    case "get_enrichment_status": return { source_id: optionalString(args, "sourceId") ?? "", summary: "", steps: [] };
    case "get_version_chain_cmd": return [];
    case "get_memory_revisions": return { current_source_id: optionalString(args, "sourceId") ?? "", chain_depth: 0, entries: [] };
    case "list_all_tags": return { tags: [], document_tags: {}, categories: [], document_categories: {} };
    case "get_page_links": return { outbound: [], inbound: [] };
    // The fixture stages no sentence proposals.
    case "get_page_sentences": return { page_id: optionalString(args, "pageId") ?? "", version: 1, ai_edits: "propose", sentences: [], proposals: [] };
    case "get_page_sources": case "list_registered_sources": case "list_note_proposals": return [];
    // The fixture has no AI conversations: no note lists one, no id resolves.
    case "get_page_sessions": return { sessions: [] };
    case "get_session_detail": return null;
    // No fixture page keeps an original.
    case "get_page_original": return null;
    // No fixture page has a look.
    case "get_page_look": return { look: null, versions: [] };
    case "get_conversation_lines": throw new TauriMockArgumentError(command, "sessionId");
    // No memory in the fixture was saved in a conversation.
    case "get_memory_said": throw new TauriMockArgumentError(command, "sourceId");
    // The fixture has no things, so no thing id resolves.
    case "get_thing": case "get_thing_map": case "rename_thing": case "hide_thing": case "answer_thing_merge": case "undo_thing_dream": case "undo_thing_tidy": case "answer_thing_map_proposal": throw new TauriMockArgumentError(command, "id");
    case "undo_nights": return { things: 0, points: 0 };
    // The fixture never ran the pass over old memories.
    case "get_old_memory_pass": case "undo_old_memory_pass": return null;
    case "get_ai_memory_sources": return { tools: [], memories: {}, both: 0, held: 0, left_out: [] };
    case "get_memory_notes": return { notes: [] };
    case "get_ai_memory_import": return { found: [], ready: false, import: null };
    case "start_ai_memory_import": return { at: 0, last_at: 0, counts: { read: 0, sensitive: 0, not_knowledge: 0, already: 0, added: 0, conflicts: 0, undecided: 0, updated: 0, removed: 0, waiting: 0 }, by_tool: [] };
    case "stop_ai_memory_import": return { undone: null };
    // Nothing came in, so there is nothing to tell.
    case "tell_ai_memory_import": return { notice: null };
    // Following is off in the fixture, so there is no tool to undo or follow.
    case "undo_ai_memory_tool": case "follow_ai_memory_tool": throw new TauriMockArgumentError(command, "tool");
    // The fixture has no projects to sort.
    case "sort_memory_topics": throw new TauriMockArgumentError(command, "project");
    case "move_session_thing": throw new TauriMockArgumentError(command, "fromThingId");
    case "list_communities": return { schema_version: COMMUNITY_READ_SCHEMA_VERSION, communities: [], next_cursor: null };
    case "list_community_members": return { schema_version: COMMUNITY_READ_SCHEMA_VERSION, members: [], next_cursor: null };
    case "get_page_revisions": return { page_id: optionalString(args, "pageId") ?? "", current_version: 1, user_edited: false, entries: [] };
    case "get_page_version": return { version: 1, text: null };
    // Settings export: a fixture writes no folder, so it reports an empty bundle.
    case "export_pages_as_okf": return { exported: 0, skipped: 0, failed: 0 };
    // No Obsidian vaults on a fixture computer and none linked yet.
    case "detect_obsidian_vaults": return [];
    case "list_linked_vaults": return { vaults: [] };
    case "list_folders_on_github": return { folders: [] };
    case "github_sign_in": return { state: "signed_out" };
    case "library_on_github": return { create: "https://github.com/new", allow: "https://github.com/apps/wenlan-app/installations/new" };
    case "wenlan_account": return { state: "off", sign_ins: [], computers: [] };
    default: throw new UnknownTauriCommandError(command);
  }
}
