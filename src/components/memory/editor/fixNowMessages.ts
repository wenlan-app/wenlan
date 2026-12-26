// SPDX-License-Identifier: AGPL-3.0-only
/**
 * Which line of `pageDetail.fixNow.errors` each daemon `fix_*` code shows.
 * Every code in `FixPageRangeErrorCode` (wenlan-types) has an entry; two
 * that mean the same to the person share one line on purpose.
 */
export const FIX_NOW_ERROR_KEYS = {
  fix_not_the_person: "fix_not_the_person",
  fix_page_changed: "fix_page_changed",
  fix_page_archived: "fix_page_archived",
  fix_shared_page: "fix_shared_page",
  fix_page_locked: "fix_page_locked",
  fix_markers_changed: "fix_markers_changed",
  fix_sources_dont_match: "fix_sources_dont_match",
  fix_selection_invalid: "fix_selection_invalid",
  fix_note_invalid: "fix_note_invalid",
  fix_tool_turned_off: "fix_tool_turned_off",
  fix_tool_missing: "fix_tool_missing",
  fix_tool_signed_out: "fix_tool_signed_out",
  fix_tool_timed_out: "fix_tool_timed_out",
  // No answer and an empty one read the same to the person.
  fix_no_answer: "no_answer",
  fix_answer_empty: "no_answer",
  fix_note_unclear: "fix_note_unclear",
  fix_answer_unchanged: "fix_answer_unchanged",
  fix_answer_too_long: "fix_answer_too_long",
  fix_not_saved: "fix_not_saved",
  fix_tool_changed: "fix_tool_changed",
} as const;

export type FixNowErrorKey = (typeof FIX_NOW_ERROR_KEYS)[keyof typeof FIX_NOW_ERROR_KEYS] | "other";

/** The line for a missing tool: which one was looked for (`null`: neither). */
export function fixNowMissingKey(tool: string | null | undefined): "fix_tool_missing" | "fix_tool_missing_codex" | "fix_tool_missing_none" {
  return tool === "claude-code" ? "fix_tool_missing" : tool === "codex" ? "fix_tool_missing_codex" : "fix_tool_missing_none";
}

export function fixNowErrorKey(code: string): FixNowErrorKey {
  return Object.prototype.hasOwnProperty.call(FIX_NOW_ERROR_KEYS, code)
    ? FIX_NOW_ERROR_KEYS[code as keyof typeof FIX_NOW_ERROR_KEYS]
    : "other";
}
