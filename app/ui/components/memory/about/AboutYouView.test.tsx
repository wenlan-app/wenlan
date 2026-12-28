// SPDX-License-Identifier: AGPL-3.0-only
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AboutYou } from "../../../lib/tauri";
import { ABOUT_YOU_KEY, AboutYouView } from "./AboutYouView";

const api = vi.hoisted(() => ({ getAboutYou: vi.fn(), saveAboutYou: vi.fn(), undoAboutYou: vi.fn() }));
vi.mock("../../../lib/tauri", async (original) => ({ ...await original<object>(), ...api }));
vi.mock("../editor/MarkdownEditor", () => ({
  MarkdownEditor: ({ sessionId, initialDocument, ariaLabel, placeholder, onDocumentChange }: { sessionId: string; initialDocument: string; ariaLabel: string; placeholder: string; onDocumentChange: (text: string) => void }) =>
    <textarea key={sessionId} aria-label={ariaLabel} placeholder={placeholder} defaultValue={initialDocument} onChange={(event) => onDocumentChange(event.target.value)} />,
}));

const page = (text: string, version: string, more: Partial<AboutYou> = {}): AboutYou => ({ text, version, lines: [], ...more });
let client: QueryClient;
function open() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><AboutYouView /></QueryClientProvider>);
}
const box = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "About you, text" });

beforeEach(() => { for (const call of Object.values(api)) call.mockReset(); });

describe("ux_you_4 About you page", () => {
  it("ux_you_4 says who sees it and saves what is typed", async () => {
    api.getAboutYou.mockResolvedValue(page("- New to code", "v1"));
    api.saveAboutYou.mockResolvedValue({ page: page("- Learning to code", "v2"), told: "" });
    open();
    expect(await box()).toHaveValue("- New to code");
    expect(screen.getByText("Only you and your AI tools. Never shared with a team.")).toBeInTheDocument();
    fireEvent.change(await box(), { target: { value: "- Learning to code" } });
    fireEvent.blur(await box());
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledWith("- Learning to code", "v1"));
    expect(await box()).toHaveValue("- Learning to code");
  });

  it("ux_you_4 saves the last words when the page is left", async () => {
    api.getAboutYou.mockResolvedValue(page("", "v0"));
    api.saveAboutYou.mockResolvedValue({ page: page("- Painter", "v1"), told: "" });
    const view = open();
    fireEvent.change(await box(), { target: { value: "- Painter" } });
    view.unmount();
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenCalledWith("- Painter", "v0"));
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

  it("ux_you_4 never drops typed text when a chat changed the same line", async () => {
    api.getAboutYou.mockResolvedValue(page("- Lives in Porto", "v1"));
    open();
    fireEvent.change(await box(), { target: { value: "- Lives in Braga" } });
    act(() => { client.setQueryData(ABOUT_YOU_KEY, page("- Lives in Lisbon", "v2")); });
    expect(await box()).toHaveValue("- Lives in Braga");
    api.getAboutYou.mockResolvedValue(page("- Lives in Lisbon", "v2"));
    api.saveAboutYou.mockRejectedValueOnce(new Error("changed"));
    fireEvent.blur(await box());
    expect(await screen.findByText("An AI tool changed the same line while you were typing.")).toBeInTheDocument();
    api.saveAboutYou.mockResolvedValue({ page: page("- Lives in Braga", "v3"), told: "" });
    fireEvent.click(screen.getByRole("button", { name: "Keep mine" }));
    await waitFor(() => expect(api.saveAboutYou).toHaveBeenLastCalledWith("- Lives in Braga", "v2"));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(await box()).toHaveValue("- Lives in Braga");
  });
});
