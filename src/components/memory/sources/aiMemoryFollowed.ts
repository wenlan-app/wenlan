// SPDX-License-Identifier: AGPL-3.0-only
import type { AiMemorySources, AiMemoryStatus } from "../../../lib/tauri";

/** How each AI tool is named to the person. */
const TOOL_NAMES: Record<string, string> = { "claude-code": "Claude Code", codex: "Codex" };

export const aiToolName = (tool: string) => TOOL_NAMES[tool] ?? tool;

/** The tools followed now, each with what following brought in from it: every
 *  tool found or brought in, less the ones the person stopped following. The
 *  status supplies the take-back count (UX-MEM-9). */
export function followedAiTools(status: AiMemoryStatus | undefined): { tool: string; memories: number }[] {
  if (!status?.import) return [];
  const found = status.found ?? [];
  const broughtIn = status.import.brought_in ?? [];
  const stopped = status.import.stopped ?? [];
  return [...new Set([...found.map((f) => f.tool), ...broughtIn.map((b) => b.tool)])].filter((tool) => !stopped.includes(tool))
    .map((tool) => ({ tool, memories: broughtIn.find((b) => b.tool === tool)?.memories ?? 0 }));
}

export function memoriesFrom(sources: AiMemorySources, tool: string): number {
  return Object.values(sources.memories).filter((memory) => memory.includes(tool)).length;
}
