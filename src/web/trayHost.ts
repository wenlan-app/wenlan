// SPDX-License-Identifier: AGPL-3.0-only
import { isWebBuild } from "./runtime";
import { listen } from "@tauri-apps/api/event";

type TrayTarget =
  | { kind: "home" }
  | { kind: "page"; pageId: string }
  | { kind: "review" }
  | { kind: "search" }
  | { kind: "memories" }
  | { kind: "activity" };

type TrayHostCommand =
  | { cmd: "open"; target: TrayTarget }
  | { cmd: "height"; height: number }
  | { cmd: "hide" }
  | { cmd: "quit" }
  | { cmd: "restart" }
  | { cmd: "capture"; placement?: string };

declare global {
  interface Window {
    ipc?: { postMessage: (message: string) => void };
  }
}

function postHostCommand(command: TrayHostCommand): void {
  const postMessage = window.ipc?.postMessage;
  if (typeof postMessage !== "function") {
    throw new Error("Tray host is unavailable");
  }
  postMessage.call(window.ipc, JSON.stringify(command));
}

/** True when this webview was opened by the native tray host bridge. */
export function isTrayHost(): boolean {
  return isWebBuild() && typeof window !== "undefined" && typeof window.ipc?.postMessage === "function";
}

/** Register the opened-event listener before asking the host to replay its pending open. */
export async function listenForTrayPanelOpened(
  event: string,
  handler: () => void,
): Promise<() => void> {
  const unlisten = await listen(event, handler);
  if (isTrayHost()) window.ipc?.postMessage(JSON.stringify({ cmd: "ready" }));
  return unlisten;
}

/** Tauri command equivalents provided by the native webview tray host. */
export const TRAY_HOST_HANDLERS: Record<string, (args?: Record<string, unknown>) => Promise<unknown>> = {
  tray_panel_daemon_state: async () => {
    try {
      const response = await fetch("/api/health");
      if (!response.ok) return "down";
      await response.json();
      return "up";
    } catch {
      return "down";
    }
  },
  tray_panel_open_main: async (args) => {
    postHostCommand({ cmd: "open", target: args?.target as TrayTarget });
  },
  tray_panel_set_height: async (args) => {
    postHostCommand({ cmd: "height", height: args?.height as number });
  },
  tray_panel_hide: async () => {
    postHostCommand({ cmd: "hide" });
  },
  tray_panel_quit: async () => {
    postHostCommand({ cmd: "quit" });
  },
  restart_daemon: async () => {
    postHostCommand({ cmd: "restart" });
  },
  open_quick_capture: async (args) => {
    postHostCommand({ cmd: "capture", placement: args?.placement as string | undefined });
  },
};
