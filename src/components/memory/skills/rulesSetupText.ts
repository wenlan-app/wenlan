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

/** A skipped file a rule line points to, named by its file name alone. */
export function rulesSetupPointedFileLabel(t: TFunction, code: string | undefined, path: string): string | undefined {
  if (!code?.startsWith("pointed_file_")) return undefined;
  const name = path.split(/[\\/]/u).pop() ?? "";
  return name && !/[\r\n]/u.test(name) ? t("rulesSetup.pointedFile", { name }) : undefined;
}

export function rulesSetupSkillSource(source: string): string {
  // GitHub and scoped npm identifiers are labels with two parts.
  return /^@?[\w.-]+(?:\/[\w.-]+)?$/u.test(source) ? source.replace("/", " · ") : "";
}

// Path tokens in authored lines as well as labels. A space can be
// escaped inside a path or included in quotes around the whole path.
const pathToken = /"[^"\r\n]*[\\/][^"\r\n]*"|'[^'\r\n]*[\\/][^'\r\n]*'|\S*[\\/]\S*/gu;
/** The one path a preview shows: a rule read when needed, which Wenlan keeps
 *  in its own folder under home and names with lowercase letters, digits and dashes. */
const readWhenNeededPath = /^~\/\.wenlan\/rules\/[a-z0-9-]{1,64}\.md$/u;
const isPath = (token: string) => token !== "/" && token !== "\\" && !readWhenNeededPath.test(token);

/** A diff line split into its own text and the paths Wenlan hides, so the
 *  hidden parts can be drawn as a marked token instead of bracketed text. */
export function rulesSetupDiffParts(line: string): { text: string; hidden: boolean }[] {
  const parts: { text: string; hidden: boolean }[] = [];
  let last = 0;
  for (const match of line.matchAll(pathToken)) {
    if (!isPath(match[0])) continue;
    if (match.index > last) parts.push({ text: line.slice(last, match.index), hidden: false });
    parts.push({ text: "", hidden: true });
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
