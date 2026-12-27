// SPDX-License-Identifier: AGPL-3.0-only
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../i18n";
import { WebFrame } from "./NotConnectedNote";

const askPersonHere = vi.fn<() => Promise<boolean | null>>();
vi.mock("./live-invoke", () => ({ askPersonHere: () => askPersonHere() }));

async function settle() {
  await waitFor(() => expect(askPersonHere).toHaveBeenCalled());
  await new Promise((resolve) => setTimeout(resolve, 0));
}

describe("a tab of the owner's web build that isn't connected", () => {
  beforeEach(async () => {
    await i18n.changeLanguage("en");
    askPersonHere.mockReset();
    window.history.pushState({}, "", "/");
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    window.history.pushState({}, "", "/");
  });

  it("says to open it from Wenlan, never to sign in", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    askPersonHere.mockResolvedValue(false);
    render(<WebFrame><div className="memory-shell" /></WebFrame>);
    const note = await screen.findByTestId("web-not-connected");
    expect(note.textContent).toBe(
      "This tab isn't connected to your Wenlan. Open Wenlan from the app or with wenlan open, then use that tab.",
    );
    expect(note.querySelector("code")?.textContent).toBe("wenlan open");
    expect(note.textContent).not.toMatch(/sign|log in|account/i);
  });

  it("shows nothing when the tab is connected or the daemon did not answer", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    for (const answer of [true, null]) {
      askPersonHere.mockReset();
      askPersonHere.mockResolvedValue(answer);
      const { unmount } = render(<WebFrame><div /></WebFrame>);
      await settle();
      expect(screen.queryByTestId("web-not-connected")).toBeNull();
      unmount();
    }
  });

  it("never asks for a team member or in the desktop app", async () => {
    askPersonHere.mockResolvedValue(false);
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.pushState({}, "", "/app");
    const member = render(<WebFrame><div /></WebFrame>);
    await new Promise((resolve) => setTimeout(resolve, 0));
    member.unmount();
    vi.unstubAllGlobals();
    window.history.pushState({}, "", "/");
    render(<WebFrame><div /></WebFrame>);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(askPersonHere).not.toHaveBeenCalled();
    expect(screen.queryByTestId("web-not-connected")).toBeNull();
  });

  it("has the line in every language", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    askPersonHere.mockResolvedValue(false);
    for (const locale of ["zh-Hans", "zh-Hant"]) {
      await i18n.changeLanguage(locale);
      const { unmount } = render(<WebFrame><div /></WebFrame>);
      const note = await screen.findByTestId("web-not-connected");
      expect(note.querySelector("code")?.textContent).toBe("wenlan open");
      expect(note.textContent).not.toMatch(/登录|登入|账号|帳號/);
      unmount();
    }
  });
});
