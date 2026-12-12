import type { TFunction } from "i18next";

/**
 * The first `n` results Wenlan hands out, then every memory on hold that the
 * person's own search added after them (UX-MEM-7). The daemon returns held
 * matches after the page, beyond its `limit` and bounded by that same limit,
 * so cutting the list to a fixed length would drop exactly those.
 */
export function firstWithHeld<T extends { on_hold?: string | null }>(results: T[], n: number): T[] {
  return [...results.filter((r) => !r.on_hold).slice(0, n), ...results.filter((r) => r.on_hold)];
}

/**
 * The hold the daemon puts on a memory when an AI tool's own memory disagrees
 * with it, in the English the CLI and AI tools read: "Codex remembers it
 * differently: <the tool's own words>", or with no words when they are not
 * known. The tool names are `MemoryTool::display_name` in
 * crates/wenlan-core/src/ai_memory_import.rs: a tool added there goes here too.
 */
const TOOL_DISAGREES = /^(Claude Code|Codex) remembers it differently(?:: ([\s\S]*?))?[.。]?\s*$/u;

/**
 * The tool whose own memory disagrees, and its words when they are known
 * (without the closing full stop), or null for any other hold reason.
 */
export function toolDisagreement(reason: string): { tool: string; quote: string } | null {
  const match = TOOL_DISAGREES.exec(reason);
  if (!match) return null;
  return { tool: match[1], quote: (match[2] ?? "").trim() };
}

/** Strips a closing full stop: the sentence a reason goes into has one. */
const withoutFullStop = (words: string) => words.replace(/[.。]\s*$/u, "");

/**
 * A hold reason in the person's language, without its closing full stop.
 * A tool's disagreement is said in their language around the tool's own
 * words, which stay as the tool wrote them (backticks included); any other
 * reason is shown as it is.
 */
export function holdReasonWords(t: TFunction, reason: string): string {
  const match = TOOL_DISAGREES.exec(reason);
  if (!match) return withoutFullStop(reason);
  const [, tool, said = ""] = match;
  // The pattern already took off the closing full stop.
  const quote = said.trim();
  return quote
    ? t("memoryDetail.toolRemembersOtherwise", { tool, quote })
    : t("memoryDetail.toolRemembersOtherwiseBare", { tool });
}

/**
 * A hold reason as plain words, for a tooltip: in the person's language,
 * without its closing full stop and without the backticks a tool's note may
 * put around code.
 */
export function holdReasonText(t: TFunction, reason: string): string {
  return holdReasonWords(t, reason).replace(/`([^`\n]+)`/gu, "$1");
}
