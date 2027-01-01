// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { NoteTabs } from "./NoteTabs";
import type { NoteTab } from "./noteTabState";

const tabs: NoteTab[] = [
  { key: "note:one", view: { kind: "page", pageId: "one" }, title: "First page" },
  { key: "note:two", view: { kind: "page", pageId: "two" }, title: "Second page" },
];

function renderTabs(overrides: Partial<React.ComponentProps<typeof NoteTabs>> = {}) {
  const props = {
    tabs,
    activeKey: tabs[0].key,
    onSelect: vi.fn(),
    onClose: vi.fn(),
    onCreate: vi.fn(),
    ...overrides,
  };
  return { ...render(<NoteTabs {...props} />), props };
}

describe("NoteTabs", () => {
  it("names a page tab that has no title yet, instead of leaving it unnamed", () => {
    renderTabs({ tabs: [{ key: "note:one", view: { kind: "page", pageId: "one" }, title: "" }] });
    expect(screen.getByRole("tab", { name: "Loading page…" })).toBeInTheDocument();
  });

  it("renders no home button unless the strip is given a home action", () => {
    renderTabs();

    expect(screen.queryByRole("button", { name: "Home" })).not.toBeInTheDocument();
    expect(document.querySelector(".note-tab-home")).not.toBeInTheDocument();
  });

  it("puts a named home button before the tablist and reports whether home is the current place", async () => {
    const user = userEvent.setup();
    const onHome = vi.fn();
    const { rerender, props } = renderTabs({ onHome, homeActive: true, activeKey: undefined });
    const home = screen.getByRole("button", { name: "Home" });

    expect(home).toHaveAttribute("aria-current", "page");
    expect(home).toHaveAttribute("data-active", "true");
    expect(document.querySelector(".note-tabs")?.firstElementChild).toBe(home);
    expect(home.compareDocumentPosition(screen.getByRole("tablist")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(home.closest('[role="tablist"]')).toBeNull();
    await user.click(home);
    expect(onHome).toHaveBeenCalledTimes(1);

    rerender(<NoteTabs {...props} onHome={onHome} homeActive={false} />);
    expect(screen.getByRole("button", { name: "Home" })).not.toHaveAttribute("aria-current");
    expect(screen.getByRole("button", { name: "Home" })).toHaveAttribute("data-active", "false");
  });

  it("keeps the home button in place while the home is showing, marked as the current view", () => {
    const css = readFileSync(resolve("app/ui/components/memory/pages/noteTabs.css"), "utf8");
    const activeRule = css.match(/\.note-tab-home\[data-active="true"\]\s*\{(?<body>[^}]*)\}/)?.groups?.body ?? "";
    expect(activeRule).toContain("background: var(--mem-hover)");
    expect(css).not.toMatch(/\.note-tab-home\[data-active="true"\][^{]*\{[^}]*(visibility:\s*hidden|display:\s*none)/);
  });

  it("caps a long title with a fixed width, so the list reserves no room past the tab", () => {
    const css = readFileSync(resolve("app/ui/components/memory/pages/noteTabs.css"), "utf8");
    const title = css.match(/\n\.note-tab > \[role="tab"\] > span\s*\{(?<body>[^}]*)\}/)?.groups?.body ?? "";
    const cap = title.match(/max-width:\s*(?<value>[^;]+);/)?.groups?.value ?? "";
    expect(cap).toContain("var(--note-tab-max)");
    // A percentage here is ignored when the list measures itself, which is the bug.
    expect(cap).not.toContain("%");
    expect(css).toMatch(/\.note-tab\s*\{[^}]*--note-tab-max:\s*220px;[^}]*max-width:\s*min\(var\(--note-tab-max\), 100%\);/s);
  });

  it("keeps the home button when no page is open and out of the tab arrow-key order", async () => {
    const user = userEvent.setup();
    renderTabs({ tabs: [], activeKey: undefined, onHome: vi.fn(), homeActive: true });
    expect(screen.getByRole("button", { name: "Home" })).toBeInTheDocument();
    expect(screen.queryByRole("tablist")).not.toBeInTheDocument();
    cleanup();

    renderTabs({ onHome: vi.fn() });
    const first = screen.getByRole("tab", { name: "First page" });
    first.focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("tab", { name: "Second page" })).toHaveFocus();
    await user.keyboard("{Home}");
    expect(first).toHaveFocus();
  });

  it("does not show a direct move action and marks its group and tabs for drag targeting", () => {
    const onMoveToOtherGroup = vi.fn();
    renderTabs({ onMoveToOtherGroup, moveLabel: "Move to other group", groupId: "secondary" });

    expect(document.querySelector(".note-tabs")).toHaveAttribute("data-note-tab-group", "secondary");
    expect(document.querySelector('[data-note-tab-key="note:one"]')).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open beside" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Move back" })).not.toBeInTheDocument();
  });

  it("opens the selected tab's action from the keyboard and restores tab focus on Escape", async () => {
    const user = userEvent.setup();
    const { props } = renderTabs({ onMoveToOtherGroup: vi.fn(), moveLabel: "Move to other group" });
    const tab = screen.getByRole("tab", { name: "First page" });
    tab.focus();

    await user.keyboard("{Shift>}{F10}{/Shift}");

    const action = await screen.findByRole("menuitem", { name: "Move to other group" });
    expect(action).toHaveFocus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(tab).toHaveFocus());
    expect(props.onMoveToOtherGroup).not.toHaveBeenCalled();
  });

  it("reaches every action on a preview tab's menu from the keyboard, named after the tab", async () => {
    const user = userEvent.setup();
    const onKeep = vi.fn();
    const onMoveToOtherGroup = vi.fn();
    const preview = [{ ...tabs[0], preview: true }, tabs[1]];
    renderTabs({ tabs: preview, onKeep, onMoveToOtherGroup, moveLabel: "Move to other group" });
    screen.getByRole("tab", { name: "First page" }).focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");

    expect(await screen.findByRole("menu", { name: "First page" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Keep open" })).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("menuitem", { name: "Move to other group" })).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("menuitem", { name: "Keep open" })).toHaveFocus();
    await user.keyboard("{End}");
    expect(screen.getByRole("menuitem", { name: "Move to other group" })).toHaveFocus();
    await user.keyboard("{Home}");
    expect(screen.getByRole("menuitem", { name: "Keep open" })).toHaveFocus();
    await user.keyboard("{ArrowUp}{Enter}");

    expect(onMoveToOtherGroup).toHaveBeenCalledWith(preview[0]);
    expect(onKeep).not.toHaveBeenCalled();
  });

  it("opens from the pointer context menu and moves the tab that was invoked", async () => {
    const user = userEvent.setup();
    const onMoveToOtherGroup = vi.fn();
    const { props } = renderTabs({ onMoveToOtherGroup, moveLabel: "Move to other group" });
    const tab = screen.getByRole("tab", { name: "Second page" });

    expect(tab).toHaveAttribute("title", "Second page");
    fireEvent.contextMenu(tab, { clientX: 20, clientY: 30 });
    const move = await screen.findByRole("menuitem", { name: "Move to other group" });
    // The browser's own label for the tab would lie over the menu.
    expect(tab).not.toHaveAttribute("title");
    await user.click(move);

    expect(onMoveToOtherGroup).toHaveBeenCalledOnce();
    expect(onMoveToOtherGroup).toHaveBeenCalledWith(tabs[1]);
    expect(props.onSelect).not.toHaveBeenCalled();
  });

  it("offers Keep open on a preview tab from the keyboard, and not on a kept tab", async () => {
    const user = userEvent.setup();
    const onKeep = vi.fn();
    const preview = [{ ...tabs[0], preview: true }, tabs[1]];
    const { props } = renderTabs({ tabs: preview, onKeep });
    const first = screen.getByRole("tab", { name: "First page" });
    first.focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    const keep = await screen.findByRole("menuitem", { name: "Keep open" });
    expect(keep).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onKeep).toHaveBeenCalledWith(preview[0]);
    expect(props.onSelect).not.toHaveBeenCalled();

    const second = screen.getByRole("tab", { name: "Second page" });
    second.focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    expect(screen.queryByRole("menuitem", { name: "Keep open" })).not.toBeInTheDocument();
  });

  it("closes a tab with the middle button, and only that button", () => {
    const { props } = renderTabs();
    const tab = screen.getByRole("tab", { name: "Second page" });
    fireEvent(tab, new MouseEvent("auxclick", { button: 2, bubbles: true }));
    expect(props.onClose).not.toHaveBeenCalled();
    fireEvent(tab, new MouseEvent("auxclick", { button: 1, bubbles: true }));
    expect(props.onClose).toHaveBeenCalledExactlyOnceWith(tabs[1]);
  });

  it.each(["Second page", "First page"])("leaves the cursor in the text when the middle button closes %s", (name) => {
    const { rerender, props } = renderTabs();
    const text = document.body.appendChild(document.createElement("textarea"));
    text.focus();
    fireEvent(screen.getByRole("tab", { name }), new MouseEvent("auxclick", { button: 1, bubbles: true }));
    const left = tabs.filter(tab => tab.title !== name);
    rerender(<NoteTabs {...props} tabs={left} activeKey={left[0].key} />);
    expect(text).toHaveFocus();
    text.remove();
  });

  it.each(["textarea", "button"])("moves to the next tab when the middle button closes the page holding a focused %s", (control) => {
    const { rerender, props } = renderTabs();
    const content = document.body.appendChild(document.createElement("div"));
    // A page's own buttons (its info pane) can sit outside its content; its text never does.
    if (control === "textarea") content.id = "wiki-note-content";
    content.appendChild(document.createElement(control)).focus();
    fireEvent(screen.getByRole("tab", { name: "First page" }), new MouseEvent("auxclick", { button: 1, bubbles: true }));
    rerender(<NoteTabs {...props} tabs={[tabs[1]]} activeKey={tabs[1].key} />);
    expect(screen.getByRole("tab", { name: "Second page" })).toHaveFocus();
    content.remove();
  });

  it("uses a unique content target and supplied tab list label", () => {
    renderTabs({ contentId: "group-two-content", tabListLabel: "Pages in second group" });

    expect(screen.getByRole("tablist", { name: "Pages in second group" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "First page" })).toHaveAttribute("aria-controls", "group-two-content");
    expect(screen.getByRole("tab", { name: "Second page" })).toHaveAttribute("aria-controls", "group-two-content");
  });

  it("retains arrow navigation, close focus, and new tab behavior", async () => {
    const user = userEvent.setup();
    const { props, rerender } = renderTabs();
    const first = screen.getByRole("tab", { name: "First page" });
    const second = screen.getByRole("tab", { name: "Second page" });

    first.focus();
    await user.keyboard("{ArrowRight}");
    expect(second).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Close First page" }));
    expect(props.onClose).toHaveBeenCalledWith(tabs[0]);

    rerender(<NoteTabs {...props} tabs={[tabs[1]]} activeKey={tabs[1].key} />);
    await waitFor(() => expect(screen.getByRole("tab", { name: "Second page" })).toHaveFocus());
    await user.click(screen.getByRole("button", { name: "New page" }));
    expect(props.onCreate).toHaveBeenCalledOnce();
  });

  it.each([
    ["New page", { createDisabled: false, home: true }],
    ["Home", { createDisabled: true, home: true }],
    ["the group's content", { createDisabled: true, home: false }],
  ] as const)("with the new sidebar, moves focus to %s after the last tab closes, never to the page body", async (target, { createDisabled, home }) => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const user = userEvent.setup();
    const content = document.createElement("div");
    content.id = "wiki-note-content";
    document.body.append(content);
    try {
      const { props, rerender } = renderTabs({ tabs: [tabs[0]], onHome: home ? vi.fn() : undefined, createDisabled });
      screen.getByRole("button", { name: "Close First page" }).focus();
      await user.keyboard("{Enter}");
      expect(props.onClose).toHaveBeenCalledWith(tabs[0]);
      rerender(<NoteTabs {...props} tabs={[]} activeKey={undefined} />);
      expect(document.body).not.toHaveFocus();
      if (target === "the group's content") {
        expect(content).toHaveFocus();
        // Focusable only until focus moves on.
        act(() => content.blur());
        expect(content).not.toHaveAttribute("tabindex");
      } else {
        expect(screen.getByRole("button", { name: target })).toHaveFocus();
      }
    } finally {
      content.remove();
      localStorage.removeItem("wenlan-experiment-new-sidebar");
    }
  });

  it("in a team member's browser closes tabs as before, though the new sidebar is on", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.pushState({}, "", "/app");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const user = userEvent.setup();
    try {
      const { props, rerender } = renderTabs({ tabs: [tabs[0]], onHome: vi.fn(), onCreate: undefined });
      screen.getByRole("button", { name: "Close First page" }).focus();
      await user.keyboard("{Enter}");
      rerender(<NoteTabs {...props} tabs={[]} activeKey={undefined} />);
      expect(screen.getByRole("button", { name: "Home" })).not.toHaveFocus();
    } finally {
      vi.unstubAllGlobals();
      window.history.pushState({}, "", "/");
      localStorage.removeItem("wenlan-experiment-new-sidebar");
    }
  });

  it("with the new sidebar off, leaves focus where it falls when the last tab closes and there is no New page, as before", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "off");
    const user = userEvent.setup();
    const content = document.createElement("div");
    content.id = "wiki-note-content";
    document.body.append(content);
    try {
      const { props, rerender } = renderTabs({ tabs: [tabs[0]], onHome: vi.fn(), onCreate: undefined });
      screen.getByRole("button", { name: "Close First page" }).focus();
      await user.keyboard("{Enter}");
      rerender(<NoteTabs {...props} tabs={[]} activeKey={undefined} />);
      expect(screen.getByRole("button", { name: "Home" })).not.toHaveFocus();
      expect(content).not.toHaveFocus();
      expect(document.body).toHaveFocus();
    } finally {
      content.remove();
    }
  });
});

describe("NoteTabs window dragging", () => {
  it("lets the empty strip drag the window while tabs and buttons stay plain", () => {
    renderTabs({ onHome: vi.fn() });
    expect(document.querySelector(".note-tabs")).toHaveAttribute("data-tauri-drag-region");
    expect(screen.getByRole("tablist")).toHaveAttribute("data-tauri-drag-region");
    expect(screen.getByRole("tab", { name: "First page" })).not.toHaveAttribute("data-tauri-drag-region");
    expect(screen.getByRole("button", { name: "Home" })).not.toHaveAttribute("data-tauri-drag-region");
  });
});

describe("NoteTabs skill and rules tabs", () => {
  it("UX-SKILL-42: a skill tab shows its name and closes like a page tab, but is not offered to the other group", async () => {
    const user = userEvent.setup();
    const mixed: NoteTab[] = [...tabs, { key: "skill:ship", view: { kind: "skill-tile", name: "ship" }, title: "ship" }];
    const { props } = renderTabs({ tabs: mixed, activeKey: "skill:ship", onMoveToOtherGroup: vi.fn(), moveLabel: "Move to the right" });
    expect(screen.getByRole("tab", { name: "ship", selected: true })).toBeInTheDocument();
    // A page tab offers the move; the skill tab does not.
    await user.pointer({ keys: "[MouseRight]", target: screen.getByRole("tab", { name: "ship" }) });
    expect(screen.queryByRole("menu")).toBeNull();
    await user.pointer({ keys: "[MouseRight]", target: screen.getByRole("tab", { name: "First page" }) });
    expect(screen.getByRole("menuitem", { name: "Move to the right" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Close ship" }));
    expect(props.onClose).toHaveBeenCalledWith(mixed[2]);
  });
});
