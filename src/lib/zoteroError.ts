// SPDX-License-Identifier: AGPL-3.0-only

/**
 * What the daemon says when it could not reach Zotero on this computer
 * (Zotero closed, or its "Allow other applications" setting off). The daemon
 * answers 502 for other Zotero problems too (a different Zotero, a missing
 * collection), so only this exact text means "unreachable"; the web build
 * passes the reply body `{"error": "..."}` and the app the same body after an
 * `HTTP POST ... returned 502 ...:` prefix.
 */
const UNREACHABLE_TEXT = "request Zotero local API";

export function isZoteroUnreachable(cause: unknown): boolean {
  const raw = cause instanceof Error ? cause.message : typeof cause === "string" ? cause : "";
  let text = raw.trim();
  // The app prefixes the reply: `HTTP POST /api/... returned 502 Bad Gateway: {"error":"..."}`.
  const start = text.indexOf("{");
  try {
    const parsed = JSON.parse(start >= 0 ? text.slice(start) : text);
    if (parsed && typeof parsed.error === "string") text = parsed.error.trim();
  } catch {
    // not JSON: the text itself
  }
  return text === UNREACHABLE_TEXT;
}
