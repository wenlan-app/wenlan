// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { resources } from "../../../i18n/resources";
import type { RulesSetupNotice, RulesSetupTool } from "../../../lib/tauri";

const messages = resources.en.translation.rulesSetup.messages;

function isMessageCode(code: string | undefined): code is keyof typeof messages {
  return code !== undefined && Object.prototype.hasOwnProperty.call(messages, code);
}

export function rulesSetupMessage(t: TFunction, code?: string): string {
  return t(`rulesSetup.messages.${isMessageCode(code) ? code : "unknown"}`);
}

export function rulesSetupNotice(t: TFunction, language: string, notice?: RulesSetupNotice): string {
  if (!notice || !isMessageCode(notice.code) || notice.code === "unknown") return rulesSetupMessage(t);
  const message = rulesSetupMessage(t, notice.code);
  const names = notice.tools?.map(rulesSetupName).filter(Boolean) ?? [];
  return names.length ? `${new Intl.ListFormat(language).format(names)} · ${message}` : message;
}

export function rulesSetupName(name?: string): string {
  const label = name?.replaceAll(" / ", " · ");
  return label && !/[\\/\r\n]/u.test(label) ? label : "";
}

export function rulesSetupFileLabel(
  t: TFunction, tool: RulesSetupTool | undefined, path: string,
  missingToolLabel: "rulesSetup.previewFile" | "rulesSetup.sharedSource" = "rulesSetup.previewFile",
): string {
  const name = rulesSetupName(tool?.name) || t(missingToolLabel);
  const parts = path.split(/[\\/]/u);
  // The daemon sends tool paths here. The first item directory determines the kind,
  // even if a skill contains its own commands or a command sits in a nested folder.
  const directory = parts.findIndex((part) => /^(?:skills|commands?|agents?|prompts)$/u.test(part));
  if (directory < 0 || directory === parts.length - 1) return name;

  const suffix = parts[directory - 1] === ".copilot" ? /\.agent\.md$/u : /\.(?:md|toml)$/u;
  const file = parts[parts.length - 1];
  const item = rulesSetupName(parts[directory] === "skills" ? parts[directory + 1]
    : suffix.test(file) ? file.replace(suffix, "") : undefined);
  return item ? `${name} · ${item}` : name;
}

const pointedReasons = resources.en.translation.rulesSetup.pointedReasons;

export function isPointedFileCode(code: string | undefined): boolean {
  return !!code?.startsWith("pointed_file_");
}

/** A skipped file a rule line points to: its file name alone, when it is a
 *  plain one, and a short reason. */
export function rulesSetupPointedFile(t: TFunction, code: string, path: string): { name?: string; reason: string } {
  const name = path.split(/[\\/]/u).pop();
  const reason = code.slice("pointed_file_".length);
  return {
    name: name && !/[\r\n]/u.test(name) ? name : undefined,
    reason: isPointedReason(reason) ? t(`rulesSetup.pointedReasons.${reason}`) : rulesSetupMessage(t, code),
  };
}

function isPointedReason(reason: string): reason is keyof typeof pointedReasons {
  return Object.prototype.hasOwnProperty.call(pointedReasons, reason);
}

export function rulesSetupSkillSource(source: string): string {
  // GitHub and scoped npm identifiers are labels with two parts.
  return /^@?[\w.-]+(?:\/[\w.-]+)?$/u.test(source) ? source.replace("/", " · ") : "";
}

// Path tokens in authored lines as well as labels. A space can be
// escaped inside a path or included in quotes around the whole path.
const pathToken = /"[^"\r\n]*[\\/][^"\r\n]*"|'[^'\r\n]*[\\/][^'\r\n]*'|\S*[\\/]\S*/gu;
/** The one path a preview shows whole: a rule read when needed, which Wenlan
 *  keeps in its own folder under home and names with lowercase letters, digits and dashes. */
const readWhenNeededPath = /^~\/\.wenlan\/rules\/[a-z0-9-]{1,64}\.md$/u;
/** A slash word such as "/eli5," names a command the person types; it holds one segment, so
 *  it is text to read, not a place on disk, and is shown as written. */
const slashWord = /^[("'`[]*\/[A-Za-z][\w-]*[)"'`\].,;:!?]*$/u;
const isPath = (token: string) => token !== "/" && token !== "\\" && !readWhenNeededPath.test(token) && !slashWord.test(token);
/** In the Bring in preview, a path to a Markdown file shows its file name
 *  alone, after "…", so a changed pointer line still says which file it reads. Quotes, backticks
 *  and a Markdown link's text and brackets around it stay; none holds a slash. */
const markdownFile = /^((?:[^\\/\s]*\]\()?[`'"([]*)[^\r\n]*[\\/]([\w-][\w.-]{0,99}\.md)([`'")\].,;:!?]*)$/iu;

/** A diff line split into its own text and the paths Wenlan hides, so the
 *  hidden parts can be drawn as a marked token instead of bracketed text.
 *  With `fileNames`, a path to a Markdown file shows as its file name instead. */
export function rulesSetupDiffParts(line: string, fileNames = false): { text: string; hidden: boolean }[] {
  const parts: { text: string; hidden: boolean }[] = [];
  let last = 0;
  for (const match of line.matchAll(pathToken)) {
    if (!isPath(match[0])) continue;
    if (match.index > last) parts.push({ text: line.slice(last, match.index), hidden: false });
    const file = fileNames ? markdownFile.exec(match[0]) : null;
    parts.push(file ? { text: `${file[1]}…${file[2]}${file[3]}`, hidden: false } : { text: "", hidden: true });
    last = match.index + match[0].length;
  }
  if (last < line.length) parts.push({ text: line.slice(last), hidden: false });
  return parts;
}

/** A list of tool names in the person's language. Chinese joins the last two
 *  with 和 or 与, which needs a space on each side of a Latin name. */
export function toolList(language: string | undefined, names: readonly string[]): string {
  return new Intl.ListFormat(language).format(names)
    .replace(/([\p{Script=Latin}\d)])([和与])/gu, "$1 $2")
    .replace(/([和与])([\p{Script=Latin}\d(])/gu, "$1 $2");
}

/** A Chinese line puts a space only where a Latin name meets a Chinese word:
 *  the text keeps one trailing space after a Latin name, none after Chinese
 *  words, so a template writes "{{names}}共有" and never a stray gap. */
export function latinGap(language: string | undefined, text: string): string {
  return language?.startsWith("zh") && /[\p{Script=Latin}\d)]$/u.test(text) ? `${text} ` : text;
}

/** The tool lists a line can show, longest first: every name, then fewer
 *  names and "and N more", so a narrow row can pick the first that fits
 *  (FitText). */
export function toolListsToFit(t: TFunction, language: string | undefined, names: readonly string[]): string[] {
  const lists = [toolList(language, names)];
  for (let shown = names.length - 1; shown >= 1; shown -= 1) {
    lists.push(t("rulesSetup.need.andMore", { tools: latinGap(language, names.slice(0, shown).join(language?.startsWith("zh") ? "、" : ", ")), count: names.length - shown }));
  }
  return lists;
}

/** Words a slug spells in capitals when it is shown as a name. */
const ACRONYMS = new Set(["ai", "api", "ci", "cli", "css", "html", "id", "json", "llm", "mcp", "pdf", "pr", "qa", "sql", "ui", "url", "ux", "yaml"]);

/** A slug as a name a person reads: "pr-proof" is "PR proof", "ship" is
 *  "Ship". A name already written with spaces or capitals stays as written. */
export function humanName(slug: string): string {
  if (!/^[a-z0-9]+(?:[-_][a-z0-9]+)*$/u.test(slug)) return slug;
  return slug.split(/[-_]/u).map((word, index) => ACRONYMS.has(word) ? word.toUpperCase()
    : index === 0 ? word[0].toUpperCase() + word.slice(1) : word).join(" ");
}

/** The kind of item a tool path holds, named on a row's title. */
export function toolItemKind(path: string): "skill" | "command" | "subagent" | undefined {
  const directory = path.split(/[\\/]/u).find((part) => /^(?:skills|commands?|agents?|prompts)$/u.test(part));
  return !directory ? undefined : directory === "skills" ? "skill" : /^agents?$/u.test(directory) ? "subagent" : "command";
}

/** Where each tool keeps its skills, home-relative, a folder inside another
 *  tool's first. The daemon's own list is `PERSONAL_TARGETS` in wenlan-core's
 *  rulesync_personal.rs. */
const SKILL_FOLDERS: readonly (readonly [string, string])[] = [
  [".config/opencode/skills/", "opencode"], [".gemini/config/skills/", "antigravity"], [".config/muse/skills/", "muse-code"],
  [".copilot/skills/", "copilot-cli"], [".claude/skills/", "claude-code"], [".agents/skills/", "codex"], [".codex/skills/", "codex"],
  [".cursor/skills/", "cursor"], [".gemini/skills/", "gemini-cli"],
];

/** The tool (agent id) a skill's delivery path belongs to. */
export function skillPathTool(path: string): string | undefined {
  const slashed = path.replace(/\\/gu, "/").replace(/^\.?\//u, "");
  return SKILL_FOLDERS.find(([folder]) => slashed.startsWith(folder))?.[1];
}

/** `description: >-` or `|` (a YAML block scalar) holds its text in the indented lines
 *  under it, not on its own line. */
export const isBlockScalarMarker = (value: string): boolean => /^[>|][+-]?\d*$/u.test(value);

/** The text of a block scalar: the indented lines after its key, as one line. */
export function blockScalarText(following: readonly string[]): string {
  const taken: string[] = [];
  for (const line of following) {
    if (line.trim() && !/^[ \t]/u.test(line)) break;
    if (line.trim()) taken.push(line.trim());
  }
  return taken.join(" ");
}

/** What a skill says it does: its `description:` or, without one, the first
 *  sentence of its text, without headings. */
export function skillSummary(text: string | null | undefined): string {
  if (!text) return "";
  const body = text.replace(/\r\n?/gu, "\n");
  const front = /^---\n([\s\S]*?)\n---\n?/u.exec(body);
  const frontLines = front?.[1].split("\n") ?? [];
  const at = frontLines.findIndex((line) => line.startsWith("description:"));
  const value = at < 0 ? "" : frontLines[at].slice("description:".length).trim().replace(/^(["'])(.*)\1$/u, "$2");
  const described = isBlockScalarMarker(value) ? blockScalarText(frontLines.slice(at + 1)) : value;
  const prose = described || body.slice(front?.[0].length ?? 0).split("\n\n").map((part) => part.trim())
    .find((part) => part && !part.startsWith("#") && !part.startsWith("```")) || "";
  const flat = prose.replace(/\s+/gu, " ").trim();
  return /^(.+?[.!?。！？])(?:\s|$)/u.exec(flat)?.[1] ?? flat;
}
