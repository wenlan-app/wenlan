// SPDX-License-Identifier: AGPL-3.0-only
// What the person opened and folded in the sidebar, kept in this window's
// storage so a refresh finds it as they left it.
import { useState } from "react";
import { readPreference, writePreference } from "../../../lib/preferenceStorage";

const OPENED_KEY = "wenlan-sidebar-opened-v1";
const FOLDED_KEY = "wenlan-sidebar-folded-v1";

function read(key: string): Record<string, unknown> {
  try {
    const kept: unknown = JSON.parse(readPreference(key) ?? "{}");
    return typeof kept === "object" && kept !== null && !Array.isArray(kept) ? kept as Record<string, unknown> : {};
  } catch { return {}; }
}

/** The folders the person opened themselves on one side of the library. */
export function readOpenedFolders(side: string): string[] {
  const kept = read(OPENED_KEY)[side];
  return Array.isArray(kept) ? kept.filter(path => typeof path === "string") : [];
}
export function writeOpenedFolders(side: string, paths: readonly string[]) {
  writePreference(OPENED_KEY, JSON.stringify({ ...read(OPENED_KEY), [side]: paths }));
}

/** Whether a part of the sidebar (`recent`, `more`) is folded. */
export function useFolded(part: string, initially = false): [boolean, (folded: boolean) => void] {
  const [folded, setFolded] = useState(() => {
    const kept = read(FOLDED_KEY)[part];
    return typeof kept === "boolean" ? kept : initially;
  });
  return [folded, next => {
    writePreference(FOLDED_KEY, JSON.stringify({ ...read(FOLDED_KEY), [part]: next }));
    setFolded(next);
  }];
}
