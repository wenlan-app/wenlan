// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, useContext, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { blockScalarText, isBlockScalarMarker, rulesSetupDiffParts, rulesSetupMessage } from "./rulesSetupText";

const newlineCode = "no_final_newline";
const VIEW_KEY = "wenlan.rules-setup-diff-view";
type View = "plain" | "exact";
type Row = { readonly text: string; readonly change: "added" | "removed"; readonly file?: string; readonly hunk: number;
  /** Part of the file's front matter (the block that opens on line 1 with ---). */
  readonly meta?: boolean };
export type PlainRow = { readonly text: string; readonly change: "added" | "removed" | "changed"; readonly before?: string; readonly after?: string; readonly file?: string;
  /** A whole file going away: its name is what is struck through, its description stays readable. */
  readonly name?: string };
type ViewContextValue = { readonly view: View; readonly hypothetical?: boolean; readonly setView: (view: View) => void };
const ViewContext = createContext<ViewContextValue | null>(null);

/** Parse the changed lines and their source-file labels once for every diff view. */
export function parseRulesSetupDiff(diff: string): { rows: Row[]; fileLabels: string[]; newlineHunks: number[]; deletedFiles: string[] } {
  const lines = diff.split("\n");
  const rows: Row[] = [];
  const fileLabels: string[] = [];
  const newlineHunks: number[] = [];
  const deletedFiles: string[] = [];
  const fileHunks = new Map<string, { count: number; emptied: boolean }>();
  let file: string | undefined;
  let hunkId = 0;
  // Front matter per side: "in" from a --- on line 1 until the next ---, then "done".
  // Wenlan's diffs carry no context lines, so an edit that starts below line 1 can't
  // see the opening ---: there a lower-case name:/description: near the top still counts.
  type Front = "unknown" | "in" | "done" | "guess";
  let front: Record<"old" | "new", Front> = { old: "unknown", new: "unknown" };
  const seen: Record<"old" | "new", number> = { old: 0, new: 0 };
  const step = (side: "old" | "new", line: number, text: string): boolean => {
    const at = seen[side];
    seen[side] = line;
    // A gap means lines went by unseen: an open block may have closed in them.
    if (front[side] === "in" && at && line > at + 1) front[side] = "guess";
    if (front[side] === "unknown") front[side] = line === 1 ? text.trim() === "---" ? "in" : "done" : "guess";
    else if (front[side] === "in" && text.trim() === "---") { front[side] = "done"; return true; }
    if (front[side] === "guess") return line <= 20 && /^(?:name|description):\s/u.test(text.trim());
    return front[side] === "in";
  };
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    if (line.startsWith("--- ") && lines[index + 1]?.startsWith("+++ ")) {
      const oldPath = line.slice(4).replace(/^a\//u, "");
      const newPath = lines[index + 1].slice(4).replace(/^b\//u, "");
      file = newPath === "/dev/null" ? oldPath : newPath;
      if (!fileLabels.includes(file)) fileLabels.push(file);
      if (newPath === "/dev/null" && !deletedFiles.includes(file)) deletedFiles.push(file);
      front = { old: "unknown", new: "unknown" };
      seen.old = 0; seen.new = 0;
      index++;
      continue;
    }
    if (file === undefined) continue;
    const hunk = /^@@ -(\d+),(\d+) \+(\d+),(\d+) @@$/u.exec(line);
    if (!hunk) continue;
    hunkId++;
    let remaining = Number(hunk[2]) + Number(hunk[4]);
    // Wenlan writes no /dev/null: a file whose only hunk removes from line 1 and leaves
    // nothing went away (an emptied file reads the same, and is treated the same).
    const emptied = Number(hunk[1]) === 1 && Number(hunk[3]) === 0 && Number(hunk[4]) === 0 && Number(hunk[2]) > 0;
    const counted = fileHunks.get(file) ?? { count: 0, emptied: false };
    fileHunks.set(file, { count: counted.count + 1, emptied: counted.count === 0 && emptied });
    // An empty side's start is the line before it: the first line it gains is line 1.
    let oldLine = Math.max(Number(hunk[1]), 1);
    let newLine = Math.max(Number(hunk[3]), 1);
    while (index + 1 < lines.length && remaining > 0) {
      const next = lines[index + 1];
      if (next === "\\ No newline at end of file") { newlineHunks.push(hunkId); index++; continue; }
      if (next.startsWith(" ")) { step("old", oldLine++, next.slice(1)); step("new", newLine++, next.slice(1)); remaining -= 2; index++; continue; }
      if (!next.startsWith("+") && !next.startsWith("-")) break;
      remaining--;
      const added = next.startsWith("+");
      const meta = added ? step("new", newLine++, next.slice(1)) : step("old", oldLine++, next.slice(1));
      rows.push({ text: next.slice(1), change: added ? "added" : "removed", file, hunk: hunkId, ...(meta ? { meta } : {}) });
      index++;
    }
  }
  for (const [path, { count, emptied }] of fileHunks) if (count === 1 && emptied && !deletedFiles.includes(path)) deletedFiles.push(path);
  return { rows, fileLabels, newlineHunks, deletedFiles };
}

/** Plain keeps inline code as it was written, so a line that can run reads as one. */
const CODE_SPAN = /!?`[^`\n]+`/gu;
const CODE_MARK = /\uE000(\d+)\uE001/gu;

function cleanPlainLine(line: string, keepCode = false): string {
  if (!keepCode) return cleanMarkdown(line);
  const spans: string[] = [];
  const guarded = line.replace(CODE_SPAN, (span) => `\uE000${spans.push(span) - 1}\uE001`);
  return cleanMarkdown(guarded).replace(CODE_MARK, (_, at: string) => spans[Number(at)]);
}

function cleanMarkdown(line: string): string {
  return line.trim()
    .replace(/^#{1,6}\s+.*$/u, "")
    .replace(/^\s*(?:[-*+] |\d+[.)] )/u, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/gu, "$1")
    .replace(/\[([^\]]+)\]\[[^\]]*\]/gu, "$1")
    .replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/gu, "$2")
    .replace(/\[\[([^\]]+)\]\]/gu, "$1")
    .replace(/`([^`]+)`/gu, "$1")
    .replace(/(?<![\w*])\*\*(?=\S)([^*]+?)(?<=\S)\*\*(?![\w*])/gu, "$1")
    .replace(/(?<![\w_])__(?=\S)([^_]+?)(?<=\S)__(?![\w_])/gu, "$1")
    .replace(/(?<![\w*])\*(?=\S)([^*]+?)(?<=\S)\*(?![\w*])/gu, "$1")
    .replace(/(?<![\w_])_(?=\S)([^_]+?)(?<=\S)_(?![\w_])/gu, "$1")
    .replace(/<!--.*?-->/gu, "")
    .replace(/<\/?(?:a|b|i|u|s|em|strong|code|kbd|span|div|p|br|hr|sup|sub|small|mark|details|summary|img)\b[^>]*>/giu, "")
    .trim();
}

function similarity(a: string, b: string): number {
  const left = new Set(a.toLocaleLowerCase().split(/\W+/u).filter(Boolean));
  const right = new Set(b.toLocaleLowerCase().split(/\W+/u).filter(Boolean));
  if (!left.size && !right.size) return 1;
  const shared = [...left].filter((word) => right.has(word)).length;
  return shared / Math.max(left.size, right.size, 1);
}

function removePlainPaths(text: string): string {
  const withoutLinkTargets = text.replace(/\[([^\]]+)\]\([^)]*\)/gu, "$1");
  return rulesSetupDiffParts(withoutLinkTargets).filter((part) => !part.hidden).map((part) => part.text).join("");
}

/** The person's own folder reads as "~", so no user name shows. */
const HOME = /(?<![\w.])(?:file:\/\/|\/mnt\/[a-z](?=\/))?(?:[A-Za-z]:)?(?:[\\/]Users[\\/]|\/home\/(?=[^\s/]+\/))(?:[\w\p{Script=Latin}](?:[\w\p{Script=Latin}.-]*[\w\p{Script=Latin}])?|\p{L}+)/gu;

/** A description is prose about files too, so it keeps every word and path the person wrote. */
function descriptionText(text: string): string {
  return text.replace(/\[([^\]]+)\]\([^)]*\)/gu, "$1").replace(HOME, "~");
}

function shortenHome(path: string): string {
  return path.replace(/\/Users\/[^/]+/gu, "~").replace(/\/home\/[^/]+/gu, "~")
    .replace(/[A-Za-z]:\\Users\\[^\\]+/gu, "~");
}

/** A tool's settings file: what it holds can run, so a row of it is always
 *  shown letter by letter, paths included. A Codex
 *  agent is a .toml too, but holds instructions. */
export const isSettings = (file = "") => /\.(?:jsonc?|toml)$/iu.test(file) && !/[\\/]agents[\\/]/u.test(file);

function exactFileLabel(path: string): string {
  const shortened = shortenHome(path.replace(/\\/gu, "/"));
  return shortened.slice(shortened.lastIndexOf("/") + 1) || shortened;
}

export function isExactCodeRow(text: string, rows: readonly (Row | PlainRow)[], index: number, filePath = ""): boolean {
  if (/\.(?:sh|bash|zsh|py|js|jsx|ts|tsx|rs|go|java|c|h|cpp|cs|rb|php|toml|json|yaml|yml|xml|sql)$/iu.test(filePath)) return true;
  if (/^(?: {4,}|\t)/u.test(text)
    || /^\s*(?:\$|(?:npm|pnpm|cargo|git|python|node|bun|deno|docker|make|uv|pip)\s|\.\/|~\/|[A-Za-z]:\\)/iu.test(text)
    || /^\s*(?:const|let|var|function|return|import|export|class|if|for|while|switch|async|await)\b/u.test(text)) return true;
  let inside = false;
  for (let at = 0; at <= index; at++) {
    const fence = /^\s*(?:```|~~~)/u.test(rows[at].text);
    if (at === index) return inside || fence;
    if (fence) inside = !inside;
  }
  return false;
}

/** A front matter value without its YAML quotes, their escapes and a comment after them. */
function yamlText(value: string): string {
  const single = /^'((?:[^']|'')*)'(?:\s+#.*)?$/u.exec(value);
  if (single) return single[1].replace(/''/gu, "'");
  const double = /^("(?:[^"\\]|\\.)*")(?:\s+#.*)?$/u.exec(value)?.[1];
  // A quote with no end goes on in the next lines.
  if (!double) return value.replace(/^["']/u, "");
  try { return String(JSON.parse(double)); } catch { return double.slice(1, -1); }
}

/** A description's text: the line's own value, or for a block scalar (`>-`) the indented
 *  lines after it. `rows` starts at the `description:` row (or holds the whole front matter). */
function descriptionOf(rows: readonly Row[], value: string | undefined): string | undefined {
  if (!value || !isBlockScalarMarker(value)) return value;
  const start = rows.findIndex((row) => /^description:/iu.test(row.text.trim()));
  return blockScalarText(rows.slice(start + 1).map((row) => row.text)) || undefined;
}

/** Readable Plain rows: front matter is omitted, Markdown is cleaned, and edited lines pair.
 *  Code is left to the Exact view, but Plain says how many code lines it left out. */
export function plainRulesSetupDiff(diff: string, filteredRows?: readonly Row[]): {
  rows: PlainRow[]; fileLabels: string[]; description?: PlainRow; code: Record<"added" | "removed", number> } {
  const parsed = parseRulesSetupDiff(diff);
  const all = filteredRows ?? parsed.rows;
  let description: string | undefined;
  let oldDescription: string | undefined;
  const rows: PlainRow[] = [];
  const code: Record<"added" | "removed", number> = { added: 0, removed: 0 };
  // A whole skill file going away reads as its name and what it did, not every line it held.
  const removedFiles = new Set<string>();
  for (const file of parsed.deletedFiles) {
    const fileRows = all.filter((row) => row.file === file);
    if (!fileRows.length || fileRows.some((row) => row.change === "added")) continue;
    removedFiles.add(file);
    const field = (key: string) => fileRows.filter((row) => row.meta)
      .map((row) => yamlText(new RegExp(`^${key}:\\s*(.*)$`, "iu").exec(row.text.trim())?.[1] ?? "")).find(Boolean);
    const name = field("name") ?? file.replace(/^.*[\\/]/u, "").replace(/\.md$/iu, "");
    const what = descriptionOf(fileRows.filter((row) => row.meta), field("description"));
    const label = name.toLowerCase() === "skill" ? file.replace(/[\\/]SKILL\.md$/iu, "").replace(/^.*[\\/]/u, "") : name;
    rows.push({ text: what ? `${label}: ${cleanPlainLine(descriptionText(what))}` : label, change: "removed", file, name: label });
  }
  const inFence: Record<"added" | "removed", boolean> = { added: false, removed: false };
  let fenceHunk = 0;
  // Logical lines: a hard-wrapped sentence goes on in the next line of the same change.
  const source: (Row & { text: string })[] = [];
  let previous: Row | undefined;
  for (const [at, row] of all.entries()) {
    if (row.file !== undefined && removedFiles.has(row.file)) continue;
    const raw = row.text.trim();
    if (row.meta) {
      const line = yamlText(/^description:\s*(.*)$/iu.exec(raw)?.[1] ?? "");
      const value = line && descriptionOf(all.slice(at).filter((next) => next.meta && next.change === row.change && next.file === row.file), line);
      if (value) {
        if (row.change === "added") description = value.trim();
        else oldDescription = value.trim();
      }
      previous = undefined;
      continue;
    }
    // A fence's other end may sit in lines the diff doesn't show: fences end with their hunk.
    if (row.hunk !== fenceHunk) { inFence.added = false; inFence.removed = false; fenceHunk = row.hunk; }
    if (/^(?:```|~~~)/u.test(raw)) { inFence[row.change] = !inFence[row.change]; previous = undefined; continue; }
    if (inFence[row.change] || /^(?: {4,}|\t)/u.test(row.text) || /^\s*(?:[-*+] |\d+[.)] )?`[^`]*`\s*$/u.test(row.text)) {
      if (raw) code[row.change]++;
      previous = undefined;
      continue;
    }
    if (/^#{1,6}\s/u.test(raw) || /^(?:-{3,}|\*{3,}|_{3,})$/u.test(raw) || /^\|[\s:|-]+\|$/u.test(raw) || !raw) { previous = undefined; continue; }
    const last = source[source.length - 1];
    if (previous && last && previous.change === row.change && previous.hunk === row.hunk && previous.file === row.file
      && !/^\s*(?:[-*+] |\d+[.)] |>|\|)/u.test(row.text)) {
      source[source.length - 1] = { ...last, text: `${last.text} ${raw}` };
    } else source.push({ ...row });
    previous = row;
  }
  // A table row reads as its cells, never as raw pipes.
  // Only a pipe outside code and not escaped ends a cell; an empty cell keeps its place.
  const cells = (text: string) => !/^\s*\|.*\|\s*$/u.test(text) ? text
    : (text.trim().slice(1, -1).match(/(?:`[^`]*`|\\.|[^|`\\]|`|\\)*/gu) ?? []).filter((cell, at, all) => cell || !all[at - 1])
      .map((cell) => cell.trim().replace(/\\\|/gu, "|") || "—").join(" · ");
  const whole = (row: Row) => tidy(cleanPlainLine(shortenHome(cells(row.text)), true));
  const plainText = (row: Row) => isSettings(row.file) ? row.text.trim()
    : tidy(cleanPlainLine(removePlainPaths(cells(row.text)), true));
  // A run of removed lines then a run of added lines in one hunk is an edit: pair each
  // removed line with the added line most like it, never two unrelated lines.
  for (let index = 0; index < source.length;) {
    const removed: typeof source = [];
    const added: typeof source = [];
    const { hunk, file } = source[index];
    while (index < source.length && source[index].change === "removed" && source[index].hunk === hunk && source[index].file === file) removed.push(source[index++]);
    while (index < source.length && source[index].change === "added" && source[index].hunk === hunk && source[index].file === file) added.push(source[index++]);
    const pairs = new Map<number, number>();
    const scores = removed.flatMap((before, at) => added.map((after, to) => ({ at, to, score: similarity(cleanPlainLine(before.text), cleanPlainLine(after.text)) })))
      .filter(({ score }) => score >= 0.25).sort((a, b) => b.score - a.score || a.at - b.at || a.to - b.to);
    const used = new Set<number>();
    for (const { at, to } of scores) if (!pairs.has(at) && !used.has(to)) { pairs.set(at, to); used.add(to); }
    removed.forEach((row, at) => {
      const to = pairs.get(at);
      let before = plainText(row);
      if (to === undefined) { before ||= whole(row); if (before) rows.push({ text: before, change: "removed", file: row.file }); return; }
      let after = plainText(added[to]);
      // Only a path changed: without it the change would not show at all.
      if (before === after) {
        before = whole(row); after = whole(added[to]);
      }
      if ((before || after) && before !== after) rows.push({ text: `${before} → ${after}`.trim(), change: "changed", before, after, file: row.file });
    });
    added.forEach((row, to) => {
      if (used.has(to)) return;
      const text = plainText(row) || whole(row);
      if (text) rows.push({ text, change: "added", file: row.file });
    });
  }
  const priority: Record<PlainRow["change"], number> = { added: 0, removed: 1, changed: 2 };
  rows.sort((a, b) => priority[a.change] - priority[b.change]);
  // A description that changed reads "old → new"; one that only appears reads as itself.
  const prose = (text = "") => cleanPlainLine(descriptionText(text), true);
  const after = prose(description), before = prose(oldDescription);
  const described: PlainRow | undefined = !after || after === before ? undefined
    : before ? { text: `${before} → ${after}`, change: "changed", before, after } : { text: after, change: "added" };
  return { rows, fileLabels: parsed.fileLabels, code, ...(described ? { description: described } : {}) };
}

/** A Plain line with its inline code shown as code: monospace, characters intact.
 *  A span a tool runs ("!`cmd`") reads as plain words, "Runs: cmd", with the command in monospace;
 *  Exact keeps the mark. */
export function PlainInline({ text }: { readonly text: string }) {
  const { t } = useTranslation();
  return <>{text.split(/(!?`[^`\n]+`)/u).map((part, index) => {
    if (!(index % 2)) return part;
    if (!part.startsWith("!")) return <code key={index} className="rules-setup-inline-code">{part}</code>;
    const label = t("rulesSetup.diffRuns");
    // A full-width colon needs no space after it.
    return <span key={index}>{label}{label.endsWith(":") ? " " : ""}<code className="rules-setup-inline-code">{part.slice(2, -1)}</code></span>;
  })}</>;
}

/** Past this many words on either side, a changed line shows only what changed in it. */
const LONG_CHANGE = 30;
const KEPT_AROUND = 6;
type WordPart = { readonly kind: "same" | "added" | "removed" | "gap"; readonly text: string };

/** Words, with a code span kept whole so a command is never split. */
const words = (text: string) => text.match(/!?`[^`\n]+`\S*|\S+/gu) ?? [];
/** Past this many word pairs the line keeps reading "old → new". */
const MOST_PAIRS = 1_000_000;

/** The words two versions of a line share, and the ones only one of them has. */
export function wordChanges(before: string, after: string): WordPart[] {
  const a = words(before);
  const b = words(after);
  const size = b.length + 1;
  const table = new Uint16Array((a.length + 1) * size);
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) {
    table[i * size + j] = a[i] === b[j] ? table[(i + 1) * size + j + 1] + 1 : Math.max(table[(i + 1) * size + j], table[i * size + j + 1]);
  }
  type Kind = "same" | "added" | "removed";
  const parts: { kind: Kind; words: string[] }[] = [];
  const push = (kind: Kind, word: string) => {
    const last = parts[parts.length - 1];
    if (last?.kind === kind) last.words.push(word); else parts.push({ kind, words: [word] });
  };
  let i = 0, j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { push("same", a[i]); i++; j++; }
    else if (table[(i + 1) * size + j] >= table[i * size + j + 1]) push("removed", a[i++]);
    else push("added", b[j++]);
  }
  while (i < a.length) push("removed", a[i++]);
  while (j < b.length) push("added", b[j++]);
  // Unchanged words far from any change are left out, so the change itself is what shows.
  return parts.flatMap(({ kind, words: run }, at): WordPart[] => {
    if (kind !== "same" || run.length <= KEPT_AROUND * 2) return [{ kind, text: run.join(" ") }];
    const head = at === 0 ? [] : run.slice(0, KEPT_AROUND);
    const tail = at === parts.length - 1 ? [] : run.slice(-KEPT_AROUND);
    return [...(head.length ? [{ kind, text: head.join(" ") }] : []), { kind: "gap", text: "…" }, ...(tail.length ? [{ kind, text: tail.join(" ") }] : [])];
  });
}

/** A changed line: short ones read "old → new"; a long one shows its changed words in place. */
function ChangedLine({ row }: { readonly row: PlainRow }) {
  const { t } = useTranslation();
  const { before = "", after = "" } = row;
  const parts = useMemo(() => {
    const a = words(before).length, b = words(after).length;
    return Math.max(a, b) <= LONG_CHANGE || a * b > MOST_PAIRS ? undefined : wordChanges(before, after);
  }, [before, after]);
  if (!parts) return <PlainInline text={row.text} />;
  return <>{parts.map((part, index) => <span key={index}>{index > 0 && " "}
    {part.kind === "removed" ? <del><PlainInline text={part.text} /></del> : part.kind === "added" ? <ins><PlainInline text={part.text} /></ins>
      : part.kind === "gap" ? <span title={t("rulesSetup.diffSameLeftOut")} aria-label={t("rulesSetup.diffSameLeftOut")}>…</span> : <PlainInline text={part.text} />}</span>)}</>;
}

/** What Plain left out because it is code, so a script is never approved unseen. */
function codeLines(t: TFunction, code: Record<"added" | "removed", number>): string[] {
  return [
    ...(code.added ? [t("rulesSetup.diffCodeAdded", { count: code.added })] : []),
    ...(code.removed ? [t("rulesSetup.diffCodeRemoved", { count: code.removed })] : []),
  ];
}

/** Spaces a dropped path or mark leaves behind. */
function tidy(text: string): string {
  // A "!" that opens a code span is the mark that makes it run: it keeps its space.
  return text.replace(/\s{2,}/gu, " ").replace(/\s+([,.;:!?])(?!`)/gu, "$1").replace(/^[,;:]\s*/u, "").trim();
}

export function plainSkillText(text: string): { rows: string[]; description?: string; code: Record<"added" | "removed", number> } {
  // A new skill reads like a file that is all added lines: the same Plain rules apply.
  const lines = text.replace(/^\uFEFF/u, "").replace(/\r\n?/gu, "\n").replace(/\n$/u, "").split("\n");
  const plain = plainRulesSetupDiff(`--- a/SKILL.md\n+++ b/SKILL.md\n@@ -0,0 +1,${lines.length} @@\n${lines.map((line) => `+${line}`).join("\n")}\n`);
  return { rows: plain.rows.map((row) => row.text), code: plain.code, ...(plain.description ? { description: plain.description.text } : {}) };
}

export function RulesSetupSkillText({ text }: { readonly text: string }) {
  const { t } = useTranslation();
  const view = useContext(ViewContext)?.view;
  if (!view) return <pre className="rules-need-skill-text" dir="auto">{text}</pre>;
  const plain = view === "plain" ? plainSkillText(text) : undefined;
  return <div className="rules-setup-skill-view" dir="auto">
    {plain?.description && <p className="rules-setup-diff-description"><strong>{t("rulesSetup.diffDescription")}</strong> <PlainInline text={plain.description} /></p>}
    {plain && !plain.rows.length && !plain.description
      ? !plain.code.added && <p className="rules-setup-diff-note">{t("rulesSetup.diffNoReadableText")}</p>
      : view === "exact"
        ? <div className="rules-setup-exact-skill">{exactSkillSegments(text).map((segment, index) => segment.code
          ? <pre className="rules-setup-skill-code" key={index}>{shortenHome(segment.text)}</pre>
          : <p className="rules-setup-skill-prose" key={index}>{shortenHome(segment.text)}</p>)}</div>
        : <ul className="rules-setup-plain-text">{plain?.rows.map((row, index) => <li key={index} dir="auto"><PlainInline text={row} /></li>)}</ul>}
    {plain && codeLines(t, plain.code).map((note) => <p key={note} className="rules-setup-diff-note" dir="auto">{note}</p>)}
  </div>;
}

function exactSkillSegments(text: string): { code: boolean; text: string }[] {
  const result: { code: boolean; text: string }[] = [];
  let code = false;
  let lines: string[] = [];
  for (const line of text.replace(/\r\n?/gu, "\n").split("\n")) {
    const fence = /^\s*(?:```|~~~)/u.test(line);
    if (fence && !code) {
      if (lines.length) result.push({ code: false, text: lines.join("\n") });
      lines = [line]; code = true;
    } else if (fence && code) {
      lines.push(line); result.push({ code: true, text: lines.join("\n") });
      lines = []; code = false;
    } else lines.push(line);
  }
  if (lines.length) result.push({ code, text: lines.join("\n") });
  return result;
}

function readView(): View {
  try { return window.localStorage.getItem(VIEW_KEY) === "exact" ? "exact" : "plain"; }
  catch { return "plain"; }
}
function writeView(view: View) {
  try { window.localStorage.setItem(VIEW_KEY, view); } catch { /* Storage can be unavailable in private contexts. */ }
}

/** One shared, persisted Plain/Exact choice for all diffs in an opened area. */
export function RulesSetupDiffArea({ children, hypothetical }: { readonly children: ReactNode; readonly hypothetical?: boolean }) {
  const [view, setView] = useState<View>(readView);
  const choose = (next: View) => { setView(next); writeView(next); };
  return <ViewContext.Provider value={{ view, setView: choose, hypothetical }}>
    <div className="rules-setup-diff-area">
      <ViewSwitch view={view} onChange={choose} />
      {children}
    </div>
  </ViewContext.Provider>;
}

function ViewSwitch({ view, onChange }: { readonly view: View; readonly onChange: (view: View) => void }) {
  const { t } = useTranslation();
  return <div className="rules-setup-diff-switch" role="group" aria-label={t("rulesSetup.diffViewLabel")}>
    <button type="button" aria-pressed={view === "plain"} onClick={() => onChange("plain")}>{t("rulesSetup.diffPlain")}</button>
    <button type="button" aria-pressed={view === "exact"} onClick={() => onChange("exact")}>{t("rulesSetup.diffExact")}</button>
  </div>;
}

/** The header Wenlan writes at the top of a file it manages: not the person's text. */
const managedHeader = /^<!-- managed by Wenlan\b.*-->$/u;

export function RulesSetupDiff({ diff, codes = [], skipBlank = false, hide, exact = false, hideMoved = false, fileNames = false, fileLabels, fileLabelList, plainFileLabelList }: {
  readonly diff: string;
  readonly codes?: string[];
  readonly skipBlank?: boolean;
  readonly hide?: RegExp;
  /** Preserve authored Markdown formatting; does not choose Plain/Exact view. */
  readonly exact?: boolean;
  readonly hideMoved?: boolean;
  readonly fileNames?: boolean;
  readonly fileLabels?: Readonly<Record<string, string>>;
  readonly fileLabelList?: readonly string[];
  readonly plainFileLabelList?: readonly string[];
}) {
  const { t } = useTranslation();
  const inherited = useContext(ViewContext);
  const view = inherited?.view;
  const parsed = parseRulesSetupDiff(diff);
  let rows = parsed.rows.filter(({ text }, index) => {
    const blank = !text.trim();
    const previous = parsed.rows[index - 1];
    const managedSpacer = blank && previous && managedHeader.test(previous.text);
    return !managedHeader.test(text) && !managedSpacer && !(skipBlank && blank) && !hide?.test(text);
  });
  const newlineHunks = new Set(parsed.newlineHunks);
  const newlineRows = new Set<number>();
  for (let index = 0; index + 1 < rows.length; index++) {
    if (newlineHunks.has(rows[index].hunk) && rows[index].hunk === rows[index + 1].hunk
      && rows[index].change === "removed" && rows[index + 1].change === "added" && rows[index].text === rows[index + 1].text) {
      newlineRows.add(index); newlineRows.add(index + 1);
    }
  }
  if (codes.includes(newlineCode) && rows.length === 2 && rows[0].text === rows[1].text
    && rows[0].change === "removed" && rows[1].change === "added") { newlineRows.add(0); newlineRows.add(1); }
  const sameText = newlineRows.size > 0;
  if (sameText) rows = rows.filter((_, index) => !newlineRows.has(index));
  if (hideMoved) {
    const added = new Set(rows.filter((row) => row.change === "added").map((row) => row.text.trim()));
    const removed = new Set(rows.filter((row) => row.change === "removed").map((row) => row.text.trim()));
    rows = rows.filter((row) => !(added.has(row.text.trim()) && removed.has(row.text.trim())));
  }
  const notes = codes.filter((code) => code !== newlineCode).map((code) => rulesSetupMessage(t, code));
  const newlineOnly = (codes.includes(newlineCode) || parsed.newlineHunks.length > 0) && sameText && rows.length === 0;
  if (!rows.length && !notes.length && newlineOnly) notes.push(rulesSetupMessage(t, newlineCode));
  else if (!rows.length && !notes.length && diff.trim()) notes.push(rulesSetupMessage(t));
  const plain = inherited?.view === "plain" ? plainRulesSetupDiff(diff, rows) : undefined;
  const codeNotes = plain ? codeLines(t, plain.code) : [];
  if (inherited?.view === "plain" && !plain?.rows.length && !plain?.description && !codeNotes.length && !notes.length && diff.trim()) notes.push(rulesSetupMessage(t));
  if (!rows.length && !notes.length && !plain?.description && !plain?.rows.length) return null;
  const visibleFiles = inherited ? (parsed.fileLabels.length ? parsed.fileLabels : [""]) : [""];
  const displayRows: readonly (Row | PlainRow)[] = plain?.rows ?? rows;
  const plainGroups = ["added", "removed", "changed"] as const;
  return (
    <div className="rules-setup-diff-wrap">
      <div className="rules-setup-diff" data-view={inherited ? view : undefined} dir="auto">
        {visibleFiles.map((path, fileIndex) => {
          const fileRows = displayRows.filter((row) => !path || row.file === path);
          const exactPath = inherited && view === "exact" && path && !/^shared(?: rules)?$/u.test(path) ? exactFileLabel(path) : "";
          // One file needs no heading of its own in Plain: the row already names it.
          const plainLabel = view === "plain" && visibleFiles.length > 1 ? plainFileLabelList?.[fileIndex] : undefined;
          return <section key={path || `file-${fileIndex}`} className="rules-setup-diff-file-group">
            {exactPath && <div className="rules-setup-diff-file" dir="auto">{fileLabels?.[path] ?? fileLabelList?.[fileIndex] ?? exactPath}</div>}
            {plainLabel && <div className="rules-setup-diff-file" dir="auto">{plainLabel}</div>}
            {plain?.description && fileIndex === 0 && <p className="rules-setup-diff-description"><strong>{t("rulesSetup.diffDescription")}</strong> <ChangedLine row={plain.description} /></p>}
            {plain ? plainGroups.map((kind) => {
              const matching = fileRows.filter((row) => row.change === kind);
              if (!matching.length) return null;
              const label = inherited?.hypothetical ? (kind === "added" ? t("rulesSetup.diffWouldAdd") : kind === "removed" ? t("rulesSetup.diffWouldRemove") : t("rulesSetup.diffWouldChange")) : (kind === "added" ? t("rulesSetup.diffAdditions") : kind === "removed" ? t("rulesSetup.diffRemovals") : t("rulesSetup.diffChanges"));
              return <div key={kind} className="rules-setup-diff-group"><strong>{label}</strong><ul>{matching.map((row, index) => {
                const name = "name" in row ? row.name : undefined;
                // What a setting runs is shown letter by letter, nothing left out.
                if (isSettings(row.file)) return <li key={index} data-change={kind} dir="auto">{row.text}</li>;
                return <li key={index} data-change={kind} data-whole={name ? true : undefined} dir="auto">
                  {name ? <><s>{name}</s>{row.text.slice(name.length)}</> : kind === "changed" ? <ChangedLine row={row} /> : <PlainInline text={row.text} />}</li>;
              })}</ul></div>;
            }) : fileRows.map(({ text, change, file }, index) => (
              <div key={index} data-change={change} data-code={view === "exact" && isExactCodeRow(text, fileRows, index, path) || undefined} dir="auto">
                {view === "exact" && inherited ? <><span className="rules-setup-diff-mark" aria-hidden="true">{change === "added" ? "+" : "−"}</span><span>{isSettings(file) ? text : shortenHome(text)}</span></>
                  : change === "added" ? "+ " : "− "}{view === "exact" && inherited ? null
                  : !inherited ? isSettings(file) ? text : exact ? <RulesSetupPathText text={text} fileNames={fileNames} /> : <RulesSetupPathText text={withoutBullet(text)} fileNames={fileNames} />
                      : text}
              </div>
            ))}
          </section>;
        })}
        {codeNotes.map((note) => <p key={note} className="rules-setup-diff-note" dir="auto">{note}</p>)}
        {notes.map((note, index) => <div key={index} dir="auto">{note}</div>)}
      </div>
    </div>
  );
}

/** Text with each path hidden in Plain view and its exact spelling shown in Exact view. */
export function RulesSetupPathText({ text, fileNames = false }: { readonly text: string; readonly fileNames?: boolean }) {
  const { t } = useTranslation();
  const view = useContext(ViewContext)?.view;
  if (view === "exact") return shortenHome(text);
  if (view === "plain") return cleanPlainLine(removePlainPaths(text));
  return rulesSetupDiffParts(text, fileNames).map((part, at) => part.hidden
    ? <span key={at} className="rules-setup-hidden-path" role="img" aria-label={t("rulesSetup.hiddenPathHint")}
      title={t("rulesSetup.hiddenPathHint")}>{t("rulesSetup.hiddenPath")}</span>
    : part.text);
}

/** A review-row file heading: Plain omits its path; Exact names the file. */
export function RulesSetupFileLabel({ path }: { readonly path: string }) {
  const view = useContext(ViewContext)?.view;
  if (view === "plain") return null;
  return <>{view === "exact" ? exactFileLabel(path) : <RulesSetupPathText text={path} />}</>;
}

/** A rule line's own list marker would sit next to +/− and read as a second change. */
function withoutBullet(text: string): string {
  return text.replace(/^[-*] (?=\S)/u, "");
}
