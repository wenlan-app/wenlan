// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterAll, beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import {
  getAiMemoryImport,
  stopAiMemoryImport,
  tellAiMemoryImport,
  listAgents,
  listSetAsideMaterial,
  listThings,
  type SetAsideGroup,
  type ThingSummary,
} from "../../../lib/tauri";
import { HomeNightLines } from "./HomeNightLines";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  listThings: vi.fn(),
  listAgents: vi.fn(),
  listSetAsideMaterial: vi.fn(),
  releaseSetAsideMaterial: vi.fn(),
  openToolWithPrompt: vi.fn(),
  clipboardWrite: vi.fn(),
  setUiLanguage: vi.fn(() => Promise.resolve()),
  getAiMemoryImport: vi.fn(() => Promise.resolve({ found: [], ready: false, import: null })),
  stopAiMemoryImport: vi.fn(() => Promise.resolve({ undone: null })),
  tellAiMemoryImport: vi.fn(() => Promise.resolve({ notice: null })),
}));

// One fixed midday clock: these tests seed "last night" with now - 60 and the
// app asks whether that was today. With the real clock, a run in the first
// minute after midnight saw the fixtures' night as yesterday.
vi.useFakeTimers({ toFake: ["Date"] });
vi.setSystemTime(new Date(2026, 10, 9, 12, 0, 0));
afterAll(() => vi.useRealTimers());

const now = Math.floor(Date.now() / 1000);

function group(name: string, ids: string[], space = "reading"): SetAsideGroup {
  return {
    name,
    reason: "too_short",
    items: ids.map((id) => ({ item_id: id, title: `${name} ${id}`, kind: "note", space })),
    set_aside_at: now - 60,
  };
}

function renderLines() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <HomeNightLines onReplayNight={vi.fn()} />
    </QueryClientProvider>,
  );
}

describe("HomeNightLines: not written yet", () => {
  beforeEach(async () => {
    vi.mocked(listThings).mockReset().mockResolvedValue([]);
    vi.mocked(listAgents).mockReset().mockResolvedValue([]);
    vi.mocked(listSetAsideMaterial).mockReset().mockResolvedValue({ groups: [] });
    await i18n.changeLanguage("en");
  });

  it("UX-HOME-7 home says nothing about set-aside material; it lives on Activity", async () => {
    vi.mocked(listSetAsideMaterial).mockResolvedValue({ groups: [group("Driftwood", ["itm_1"])] });
    renderLines();
    await waitFor(() => expect(listThings).toHaveBeenCalled());
    expect(screen.queryByTestId("home-night")).toBeNull();
    expect(screen.queryByText(/Not written yet/)).toBeNull();
    expect(listSetAsideMaterial).not.toHaveBeenCalled();
  });

  it("UX-HOME-7 leaves the steeped line alone on home", async () => {
    vi.mocked(listThings).mockResolvedValue([
      { id: "t1", title: "Home redesign", title_by: "ai", status_line: null, spaces: [], last_activity_at: now, quiet: false, dreamed_at: now - 60 } as ThingSummary,
    ]);
    vi.mocked(listSetAsideMaterial).mockResolvedValue({ groups: [group("Driftwood", ["itm_1"])] });
    renderLines();
    const steeped = await screen.findByTestId("home-steeped");
    expect(steeped.nextElementSibling).toBeNull();
    expect(screen.getByTestId("home-night")).not.toHaveTextContent("Driftwood");
  });
});

describe("HomeNightLines: told once what your AI tools' memory brought in", () => {
  const notice = {
    memories: 14,
    tools: ["Claude Code", "Codex"],
    more: true,
    text: "Wenlan now shares what your AI tools remember. 14 memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team.",
    how: "To take them back or turn this off, run `wenlan sources ai-memory`.",
  };
  const on = { at: now - 60, last_at: now - 60, counts: {} as never, by_tool: [] };

  beforeEach(async () => {
    vi.mocked(listThings).mockResolvedValue([]);
    vi.mocked(listSetAsideMaterial).mockResolvedValue({ groups: [] });
    vi.mocked(listAgents).mockResolvedValue([]);
    vi.mocked(tellAiMemoryImport).mockReset().mockResolvedValue({ notice: null });
    vi.mocked(stopAiMemoryImport).mockClear();
    await i18n.changeLanguage("en");
  });

  it("UX-MEM-9 tells once what came in, naming the tools with no count (UX-HOME-2), and Turn off turns it off", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [{ tool: "codex", memories: 4 }], ready: true, import: on, notice });
    vi.mocked(tellAiMemoryImport).mockResolvedValue({ notice });
    renderLines();
    const line = await screen.findByTestId("home-ai-memory");
    expect(line).toHaveTextContent("Wenlan now shares what your AI tools remember. Memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team.");
    expect(line.textContent).not.toMatch(/\d/);
    expect(tellAiMemoryImport).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Take back" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(stopAiMemoryImport).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("home-ai-memory")).toBeNull());
  });

  it("UX-MEM-9 leaves out \"more are being read\" when nothing more is", async () => {
    const done = { ...notice, more: false };
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [], ready: true, import: on, notice: done });
    vi.mocked(tellAiMemoryImport).mockResolvedValue({ notice: done });
    renderLines();
    const line = await screen.findByTestId("home-ai-memory");
    expect(line).toHaveTextContent("Memories came in from Claude Code and Codex. Every AI tool you use can now use them.");
    expect(line).not.toHaveTextContent("more are being read");
  });

  it("UX-MEM-9 Take back opens the dialog, and closing it ends the notice", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [{ tool: "codex", memories: 4 }], ready: true, import: on, notice });
    vi.mocked(tellAiMemoryImport).mockResolvedValue({ notice });
    renderLines();
    await screen.findByTestId("home-ai-memory");
    fireEvent.click(screen.getByRole("button", { name: "Take back" }));
    expect(await screen.findByTestId("ai-memory-here")).toBeInTheDocument();
  });

  it("UX-MEM-9 stays quiet when another surface already told the person", async () => {
    // The status still showed a notice, but the terminal or an AI tool asked first.
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [], ready: true, import: on, notice });
    renderLines();
    await waitFor(() => expect(tellAiMemoryImport).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("home-ai-memory")).toBeNull();
  });

  it("UX-MEM-9 says nothing, and asks nothing, when nothing came in", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [], ready: true, import: on });
    renderLines();
    await waitFor(() => expect(getAiMemoryImport).toHaveBeenCalled());
    expect(screen.queryByTestId("home-ai-memory")).toBeNull();
    expect(tellAiMemoryImport).not.toHaveBeenCalled();
  });

  it("UX-MEM-9 says the notice in Chinese too", async () => {
    await i18n.changeLanguage("zh-Hant");
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [], ready: true, import: on, notice });
    vi.mocked(tellAiMemoryImport).mockResolvedValue({ notice });
    renderLines();
    const line = await screen.findByTestId("home-ai-memory");
    expect(line).toHaveTextContent("文瀾現在會共用你的 AI 工具記得的事。");
    expect(line).toHaveTextContent("還有一些正在讀");
    expect(screen.getByRole("button", { name: "收回" })).toBeInTheDocument();
    await i18n.changeLanguage("en");
  });
});
