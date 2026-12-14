// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it, vi } from "vitest";
import { listen } from "@tauri-apps/api/event";
import { liveInvoke } from "./live-invoke";
import { isTrayHost, listenForTrayPanelOpened, TRAY_HOST_HANDLERS } from "./trayHost";

describe("browser tray host", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    delete window.ipc;
    window.history.replaceState({}, "", "/");
  });

  it("requires the browser build and its IPC bridge", () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    expect(isTrayHost()).toBe(false);
    window.ipc = { postMessage: vi.fn() };
    expect(isTrayHost()).toBe(true);

    vi.stubGlobal("__WENLAN_WEB__", false);
    expect(isTrayHost()).toBe(false);
  });

  it("sends ready only after the opened listener registration resolves", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const postMessage = vi.fn();
    window.ipc = { postMessage };
    let resolveRegistration!: (unlisten: () => void) => void;
    const registration = new Promise<() => void>((resolve) => { resolveRegistration = resolve; });
    vi.mocked(listen).mockReturnValueOnce(registration);
    const unlisten = vi.fn();

    const registered = listenForTrayPanelOpened("tray-panel-opened", () => {});
    expect(postMessage).not.toHaveBeenCalled();
    resolveRegistration(unlisten);
    await expect(registered).resolves.toBe(unlisten);
    expect(postMessage).toHaveBeenCalledWith(JSON.stringify({ cmd: "ready" }));
    unlisten();
    expect(unlisten).toHaveBeenCalledOnce();
  });

  it.each([
    ["tray_panel_open_main", { target: { kind: "page", pageId: "p1" } }, { cmd: "open", target: { kind: "page", pageId: "p1" } }],
    ["tray_panel_set_height", { height: 240 }, { cmd: "height", height: 240 }],
    ["tray_panel_hide", undefined, { cmd: "hide" }],
    ["tray_panel_quit", undefined, { cmd: "quit" }],
    ["restart_daemon", undefined, { cmd: "restart" }],
    ["open_quick_capture", { placement: "bottom-right" }, { cmd: "capture", placement: "bottom-right" }],
  ] as const)("maps %s to its host JSON command", async (command, args, expected) => {
    const postMessage = vi.fn();
    window.ipc = { postMessage };

    await expect(TRAY_HOST_HANDLERS[command](args)).resolves.toBeUndefined();

    expect(postMessage).toHaveBeenCalledWith(JSON.stringify(expected));
  });

  it("maps healthy and failed daemon health requests", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ status: "ok" }))));
    await expect(TRAY_HOST_HANDLERS.tray_panel_daemon_state()).resolves.toBe("up");

    vi.stubGlobal("fetch", vi.fn(async () => new Response("offline", { status: 503 })));
    await expect(TRAY_HOST_HANDLERS.tray_panel_daemon_state()).resolves.toBe("down");
  });

  it("never treats inherited object keys as host commands", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("offline"); }));
    for (const command of ["toString", "constructor", "hasOwnProperty"]) {
      const outcome = await liveInvoke(command).catch((error: unknown) => error);
      expect(String(outcome)).not.toContain("available only in the Wenlan desktop app");
    }
  });

  it("rejects host commands with the desktop-only error when IPC is absent", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    await expect(liveInvoke("tray_panel_open_main", { target: { kind: "home" } }))
      .rejects.toThrow("available only in the Wenlan desktop app");
  });
});
