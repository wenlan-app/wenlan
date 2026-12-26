// SPDX-License-Identifier: AGPL-3.0-only
import { invoke } from "@tauri-apps/api/core";
import { daemonStartupWait } from "./daemonStartup";
import { exampleInvoke } from "./exampleWiki/invoke";
import { exampleWikiActive } from "./exampleWiki/mode";

/** The tool Fix now asks: `claude-code` or `codex`. */
export type FixTool = "claude-code" | "codex";

/** The tool Fix now would ask, for the box to name before the person
 * presses Fix: `"none"` when neither can be used (`"held-back"` when that is
 * because an installed Codex failed its self-test), `null` when the daemon
 * doesn't say. Its own module, so a page drawn where it isn't answered
 * names no tool rather than failing. */
export async function getFixTool(): Promise<FixTool | "none" | "held-back" | null> {
  const call = (): Promise<string | null> => exampleWikiActive()
    ? exampleInvoke<string | null>("get_fix_tool", undefined)
    : invoke<string | null>("get_fix_tool");
  const wait = exampleWikiActive() ? null : daemonStartupWait("get_fix_tool");
  const tool = await (wait ? wait.then(call) : call());
  return tool === "claude-code" || tool === "codex" || tool === "none" || tool === "held-back" ? tool : null;
}
