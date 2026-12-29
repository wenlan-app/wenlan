// SPDX-License-Identifier: AGPL-3.0-only

export type OpenTarget =
  | { kind: "page"; pageId: string }
  | { kind: "memory"; sourceId: string }
  | { kind: "skill"; name: string }
  | { kind: "rule"; key: string }
  /** A waiting rule change an AI tool gave the person a link to. Opens it, answers nothing. */
  | { kind: "rule-change"; planId: string }
  | { kind: "review" | "search" | "capture" | "skills" | "activity" | "memories" };

const validId = (id: string) => /^[A-Za-z0-9._-]{1,128}$/.test(id);
const validName = (name: string) => name.length > 0 && name.length <= 512 && !/\p{Cc}/u.test(name);

export function parseOpenTarget(hash: string): OpenTarget | null {
  if (hash === "#/review") return { kind: "review" };
  if (hash === "#/search") return { kind: "search" };
  if (hash === "#/capture") return { kind: "capture" };
  // An AI tool hands the person this link to answer a skill it suggested.
  if (hash === "#/skills") return { kind: "skills" };
  if (hash === "#/activity") return { kind: "activity" };
  if (hash === "#/memories") return { kind: "memories" };
  const match = /^#\/(page|memory|skill|rule-change|rule)\/(.*)$/.exec(hash);
  if (!match) return null;
  try {
    const value = decodeURIComponent(match[2]);
    if (match[1] === "page") return validId(value) ? { kind: "page", pageId: value } : null;
    if (match[1] === "memory") return validId(value) ? { kind: "memory", sourceId: value } : null;
    if (match[1] === "rule-change") return validId(value) ? { kind: "rule-change", planId: value } : null;
    if (!validName(value)) return null;
    return match[1] === "skill" ? { kind: "skill", name: value } : { kind: "rule", key: value };
  } catch {
    return null;
  }
}
