// SPDX-License-Identifier: AGPL-3.0-only

/** Opens a web address in the person's browser, from the app and the web UI alike. */
export async function openExternal(url: string): Promise<void> {
  const { open } = await import("@tauri-apps/plugin-shell");
  await open(url);
}
