// SPDX-License-Identifier: AGPL-3.0-only
// Production browser implementation of @tauri-apps/api/core.

import { liveInvoke, pageFileUrl } from "./live-invoke";

export async function invoke(
  command: string,
  args?: Record<string, unknown> | Uint8Array,
  options?: { headers?: Record<string, string> },
): Promise<unknown> {
  if (args instanceof Uint8Array) {
    // A raw body, as the app sends one: its file name rides in a header.
    return liveInvoke(command, { bytes: args, name: decodeURIComponent(options?.headers?.["x-file-name"] ?? "") });
  }
  return liveInvoke(command, args);
}

/** The page cannot open files by path: Wenlan serves the ones a page shows. */
export function convertFileSrc(path: string): string {
  return path.startsWith("/api/") || path.startsWith("blob:") ? path : pageFileUrl(path);
}

export const isTauri = () => false;
export class Resource {
  close() {}
}
export class Channel {
  onmessage: ((message: unknown) => void) | null = null;
}
export class PluginListener {
  unregister() {}
}
export async function addPluginListener(): Promise<PluginListener> {
  return new PluginListener();
}
export function transformCallback(): number {
  return 0;
}
