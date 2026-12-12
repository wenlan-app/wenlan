// SPDX-License-Identifier: AGPL-3.0-only

export type OpenTarget =
  | { kind: "page"; pageId: string }
  | { kind: "review" | "search" | "capture" | "skills" };

export function parseOpenTarget(hash: string): OpenTarget | null {
  if (hash === "#/review") return { kind: "review" };
  if (hash === "#/search") return { kind: "search" };
  if (hash === "#/capture") return { kind: "capture" };
  // An AI tool hands the person this link to answer a skill it suggested.
  if (hash === "#/skills") return { kind: "skills" };
  if (!hash.startsWith("#/page/")) return null;
  try {
    const pageId = decodeURIComponent(hash.slice("#/page/".length));
    return /^[A-Za-z0-9._-]{1,128}$/.test(pageId) ? { kind: "page", pageId } : null;
  } catch {
    return null;
  }
}
