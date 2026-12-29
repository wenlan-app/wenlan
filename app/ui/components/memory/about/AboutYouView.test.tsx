// SPDX-License-Identifier: AGPL-3.0-only
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AboutYou } from "../../../lib/tauri";
import { ABOUT_YOU_KEY, AboutYouView, forgetUnsavedAboutYou, REFUSALS } from "./AboutYouView";

const api = vi.hoisted(() => ({ getAboutYou: vi.fn(), saveAboutYou: vi.fn(), undoAboutYou: vi.fn() }));
vi.mock("../../../lib/tauri", async (original) => ({ ...await original<object>(), ...api }));
vi.mock("../editor/MarkdownEditor", () => ({
  MarkdownEditor: ({ sessionId, initialDocument, ariaLabel, placeholder, onDocumentChange, onStatusChange }: { sessionId: string; initialDocument: string; ariaLabel: string; placeholder: string; onDocumentChange: (text: string) => void; onStatusChange: (status: { compositionActive: boolean }) => void }) =>
    <textarea key={sessionId} aria-label={ariaLabel} placeholder={placeholder} defaultValue={initialDocument} onChange={(event) => onDocumentChange(event.target.value)} onCompositionStart={() => onStatusChange({ compositionActive: true })} />,
}));

const page = (text: string, version: string, more: Partial<AboutYou> = {}): AboutYou => ({ text, version, lines: [], ...more });
let client: QueryClient;
function open() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><AboutYouView /></QueryClientProvider>);
}
const box = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "About you, text" });

beforeEach(() => { for (const call of Object.values(api)) call.mockReset(); forgetUnsavedAboutYou(); });

describe("ux_you_4 About you page", () => {
  it("ux_you_4 says who sees it and saves what is typed", async () => {
    api.getAboutYou.mockResolvedValue(page("- New to code", "v1"));
    api.saveAboutYou.mockResolvedValue({ page: page("- Learning to code", "v2"), told: "" });
    open();
    expect(await box()).toHaveValue("- New to code");
    expect(screen.getByText("Only you and your AI tools. Never shared with a team.")).toBeInTheDocument();
    fireEvent.change(await box(), { target: { value: "- Learning to code" } });
    fireEvent.blur(await box());
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledWith("- Learning to code", "- New to code", expect.any(String)));
    expect(await box()).toHaveValue("- Learning to code");
  });

  it("ux_you_4 saves the last words when the page is left", async () => {
    api.getAboutYou.mockResolvedValue(page("", "v0"));
    api.saveAboutYou.mockResolvedValue({ page: page("- Painter", "v1"), told: "" });
    const view = open();
    fireEvent.change(await box(), { target: { value: "- Painter" } });
    view.unmount();
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledWith("- Painter", "", expect.any(String)));
  });

  it("ux_you_4 saves the last words at once when the tab is hidden", async () => {
    api.getAboutYou.mockResolvedValue(page("", "v0"));
    api.saveAboutYou.mockResolvedValue({ page: page("- Painter", "v1"), told: "" });
    open();
    fireEvent.change(await box(), { target: { value: "- Painter" } });
    const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    hidden.mockRestore();
    // Not after the pause in typing: a closed tab has none.
    expect(api.saveAboutYou).toHaveBeenCalledWith("- Painter", "", expect.any(String));
    await act(async () => {});
  });

  it("ux_you_4 saves a word still being composed when the tab is hidden, and what was typed since", async () => {
    api.getAboutYou.mockResolvedValue(page("", "v0"));
    let answer: (value: unknown) => void = () => {};
    api.saveAboutYou.mockReturnValueOnce(new Promise((resolve) => { answer = resolve; }))
      .mockResolvedValue({ page: page("- Painter, Porto", "v2"), told: "" });
    open();
    fireEvent.change(await box(), { target: { value: "- Painter" } });
    fireEvent.blur(await box());
    expect(api.saveAboutYou).toHaveBeenCalledTimes(1);
    fireEvent.compositionStart(await box());
    fireEvent.change(await box(), { target: { value: "- Painter, Porto" } });
    const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    await act(async () => { answer({ page: page("- Painter", "v1"), told: "" }); });
    expect(api.saveAboutYou).toHaveBeenLastCalledWith("- Painter, Porto", "- Painter", expect.any(String));
    hidden.mockRestore();
  });

  it("ux_you_4 shows a line said in a chat, and one click takes it back", async () => {
    api.getAboutYou.mockResolvedValue(page("- Lives in Porto", "v1"));
    open();
    await box();
    const moved = page("- Lives in Lisbon", "v2", { last_change: { id: "c1", at: 1, by: "wenlan", added: ["Lives in Lisbon"], removed: ["Lives in Porto"] } });
    act(() => { client.setQueryData(ABOUT_YOU_KEY, moved); });
    await waitFor(async () => expect(await box()).toHaveValue("- Lives in Lisbon"));
    expect(screen.getByText(/Wenlan changed “Lives in Porto” to “Lives in Lisbon”\./)).toBeInTheDocument();
    api.undoAboutYou.mockResolvedValue({ page: page("- Lives in Porto", "v3"), told: "" });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(async () => expect(await box()).toHaveValue("- Lives in Porto"));
    expect(api.undoAboutYou).toHaveBeenCalledWith("c1");
  });

  it("ux_you_4 counts the lines when a chat added several at once", async () => {
    api.getAboutYou.mockResolvedValue(page("- Lives in Porto\n- New to code", "v1", {
      last_change: { id: "c1", at: 1, by: "claude-code", added: ["Lives in Porto", "New to code"] },
    }));
    open();
    expect(await screen.findByText(/Claude Code added 2 lines\./)).toBeInTheDocument();
  });

  it("ux_you_4 keeps a tool's line and what is typed while a save is on its way", async () => {
    api.getAboutYou.mockResolvedValue(page("- Porto", "v1"));
    let answer: (value: unknown) => void = () => {};
    api.saveAboutYou.mockReturnValueOnce(new Promise((resolve) => { answer = resolve; }));
    open();
    fireEvent.change(await box(), { target: { value: "- Braga" } });
    fireEvent.blur(await box());
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledOnce());
    fireEvent.change(await box(), { target: { value: "- Braga, by the river" } });
    api.saveAboutYou.mockResolvedValue({ page: page("- Braga, by the river\n- New to code", "v4"), told: "" });
    await act(async () => { answer({ page: page("- Braga\n- New to code", "v3"), told: "" }); });
    expect(await box()).toHaveValue("- Braga, by the river");
    fireEvent.blur(await box());
    // The base is what was sent before, so Wenlan sees the tool's line as new.
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenLastCalledWith("- Braga, by the river", "- Braga", expect.any(String)));
    await waitFor(async () => expect(await box()).toHaveValue("- Braga, by the river\n- New to code"));
  });

  it("ux_you_4 does not touch the editor when only spaces were tidied", async () => {
    api.getAboutYou.mockResolvedValue(page("- Porto", "v1"));
    api.saveAboutYou.mockResolvedValue({ page: page("- Porto\n-\n\n## Right now", "v2"), told: "" });
    open();
    const editor = await box();
    fireEvent.change(editor, { target: { value: "- Porto\n- \n\n## Right now" } });
    fireEvent.blur(editor);
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledOnce());
    await act(async () => {});
    expect(await box()).toBe(editor);
    expect(editor).toHaveValue("- Porto\n- \n\n## Right now");
  });

  it("ux_you_4 keeps what could not be saved, through Undo and leaving the page", async () => {
    api.getAboutYou.mockResolvedValue(page("- Porto", "v1", { last_change: { id: "c1", at: 1, by: "codex", added: ["Porto"] } }));
    api.saveAboutYou.mockRejectedValue(new Error(JSON.stringify({ error: REFUSALS.tooLong })));
    const view = open();
    fireEvent.change(await box(), { target: { value: "- Porto and much more" } });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Not saved yet. That is too long for this page.")).toBeInTheDocument();
    expect(api.undoAboutYou).not.toHaveBeenCalled();
    view.unmount();
    await act(async () => {});
    api.saveAboutYou.mockResolvedValue({ page: page("- Porto and much more", "v2"), told: "" });
    open();
    expect(await box()).toHaveValue("- Porto and much more");
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenLastCalledWith("- Porto and much more", "- Porto", expect.any(String)));
  });

  it("ux_you_4 sends a save that got no answer again as it was, then what was typed since", async () => {
    api.getAboutYou.mockResolvedValue(page("- Porto", "v1"));
    api.saveAboutYou.mockRejectedValueOnce(new TypeError("Failed to fetch"));
    open();
    fireEvent.change(await box(), { target: { value: "- Porto\n- Pot" } });
    fireEvent.blur(await box());
    expect(await screen.findByText("Not saved yet. What you typed stays here and is tried again.")).toBeInTheDocument();
    api.saveAboutYou.mockImplementation(async (text: string) => ({ page: page(text, text), told: "" }));
    fireEvent.change(await box(), { target: { value: "- Porto\n- Potter" } });
    fireEvent.blur(await box());
    await waitFor(() => expect(api.saveAboutYou.mock.calls.map(([text, base]) => [text, base])).toEqual([
      ["- Porto\n- Pot", "- Porto"], ["- Porto\n- Pot", "- Porto"], ["- Porto\n- Potter", "- Porto\n- Pot"],
    ]), { timeout: 3000 });
    const ids = api.saveAboutYou.mock.calls.map((call) => call[2]);
    expect(ids[1]).toBe(ids[0]);
    expect(ids[2]).not.toBe(ids[0]);
    expect(screen.queryByText(/Not saved yet/)).not.toBeInTheDocument();
  });

  it("ux_you_4 saves what is typed after a refusal, also when the page was left", async () => {
    api.getAboutYou.mockResolvedValue(page("", "v0"));
    let refuse: (error: Error) => void = () => {};
    api.saveAboutYou.mockReturnValueOnce(new Promise((_, reject) => { refuse = reject; }));
    const view = open();
    fireEvent.change(await box(), { target: { value: "- Far too long" } });
    fireEvent.blur(await box());
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledOnce());
    fireEvent.change(await box(), { target: { value: "- Potter" } });
    view.unmount();
    api.saveAboutYou.mockResolvedValue({ page: page("- Potter", "v1"), told: "" });
    refuse(new Error(REFUSALS.tooLong));
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenLastCalledWith("- Potter", "", expect.any(String)));
  });

  it("ux_you_4 keeps trying after the page was left, and leaves the reopened editor alone", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      api.getAboutYou.mockResolvedValue(page("- Porto", "v1"));
      api.saveAboutYou.mockRejectedValue(new TypeError("Failed to fetch"));
      const view = open();
      fireEvent.change(await box(), { target: { value: "- Potter" } });
      view.unmount();
      await act(async () => {});
      open();
      const editor = await box();
      api.getAboutYou.mockResolvedValue(page("- Potter", "v2"));
      api.saveAboutYou.mockResolvedValue({ page: page("- Potter", "v2"), told: "" });
      await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
      expect(api.saveAboutYou).toHaveBeenLastCalledWith("- Potter", "- Porto", expect.any(String));
      expect(await box()).toBe(editor);
      expect(screen.queryByText(/Not saved yet/)).not.toBeInTheDocument();
    } finally { vi.useRealTimers(); }
  });

  it("ux_you_4 says why the page can't open, in words Wenlan really answers with", async () => {
    const answers = readFileSync("crates/wenlan-types/src/about_you.rs", "utf8");
    for (const said of Object.values(REFUSALS)) expect(answers).toContain(said);
    api.getAboutYou.mockRejectedValue(new Error(`HTTP GET returned 422: {"error":"${REFUSALS.recordBroken} Move it"}`));
    open();
    expect(await screen.findByText(/Couldn't open this page\. about-you\.json in Wenlan's folder can't be read\./)).toBeInTheDocument();
  });
});
