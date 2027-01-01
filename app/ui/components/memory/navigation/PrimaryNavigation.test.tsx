// SPDX-License-Identifier: AGPL-3.0-only
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Pulse } from "@phosphor-icons/react";
import { NEW_SIDEBAR_ORDER, PrimaryNavigation } from "./PrimaryNavigation";
import { movePinnedPage, pinPage, readPinnedPages } from "./pinnedPages";
import type { GlobalNavigation } from "./viewState";

const labels = {
  entities: "Topics",
  graph: "Graph",
  home: "Home",
  navigation: "Primary navigation",
  pages: "Docs",
  skills: "Skills",
  plugins: "Plugins",
  rules: "Rules",
  spaces: "Spaces",
} as const;

const SECTIONS = { onNavigatePages: vi.fn(), onNavigateSkills: vi.fn(), onNavigateRules: vi.fn() };

function renderNavigation(active: GlobalNavigation | null = null, compact = true) {
  const callbacks = {
    entities: vi.fn(), graph: vi.fn(), home: vi.fn(),
    pages: vi.fn(), skills: vi.fn(), rules: vi.fn(), spaces: vi.fn(),
  };
  render(<PrimaryNavigation
    active={active}
    compact={compact}
    labels={labels}
    onNavigateEntities={callbacks.entities}
    onNavigateGraph={callbacks.graph}
    onNavigateHome={callbacks.home}
    onNavigatePages={callbacks.pages}
    onNavigateSkills={callbacks.skills}
    onNavigateRules={callbacks.rules}
    onNavigateSpaces={callbacks.spaces}
  />);
  return callbacks;
}

function railLabels() {
  return screen.getAllByRole("button").map((button) => button.getAttribute("aria-label"));
}

describe("PrimaryNavigation", () => {
  it("renders the experimental rows in the exported order, then foldable Starred and three unpinned visits", async () => {
    const user = userEvent.setup();
    const unpin = vi.fn();
    const newLabels = { ...labels, activity: "Activity", pages: "Pages", pinned: "Starred", recent: "Recent" };
    render(<PrimaryNavigation
      {...SECTIONS}
      active={null}
      labels={{ ...newLabels, unpin: (title) => `Unpin ${title}` }}
      newSidebar
      onNavigateActivity={vi.fn()}
      onNavigateSpaces={vi.fn()}
      onOpenPinnedPage={vi.fn()}
      onUnpinPage={unpin}
      pinnedPages={[{ id: "1", title: "Pinned page" }]}
      recentPages={["Pinned page", "One", "Two", "Three", "Four"].map((title, i) => ({
        id: String(i + 1), title, section: "docs",
      }))}
    />);
    expect(railLabels().slice(0, NEW_SIDEBAR_ORDER.length)).toEqual(NEW_SIDEBAR_ORDER.map(key => newLabels[key]));
    const pulse = render(<Pulse size={16} />).container.querySelector("svg");
    expect(screen.getByRole("button", { name: "Activity" }).querySelector("svg")?.innerHTML).toBe(pulse?.innerHTML);
    const toggle = screen.getByRole("button", { name: "Starred" });
    const recent = screen.getByRole("group", { name: "Recent" });
    expect(screen.getByRole("group", { name: "Starred" })).toContainElement(screen.getByTitle("Pinned page"));
    const recentTitles = () => [...recent.querySelectorAll("button[title]")].map(button => button.textContent);
    expect(recentTitles()).toEqual(["One", "Two", "Three"]);
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTitle("Pinned page")).toBeNull();
    expect(recent).toHaveTextContent("Three");
    // Recent folds the same way, and stays folded.
    await user.click(screen.getByRole("button", { name: "Recent" }));
    expect(recentTitles()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Recent" }));
    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: "Unpin Pinned page" }));
    expect(unpin).toHaveBeenCalledWith("1");
  });

  it("new sidebar omits empty section headings", () => {
    render(<PrimaryNavigation {...SECTIONS} active={null} newSidebar onNavigateSpaces={vi.fn()}
      labels={{ ...labels, activity: "Activity", pinned: "Starred", recent: "Recent" }} />);
    expect(screen.queryByText(/^(Starred|Recent|Spaces)$/)).toBeNull();
  });

  it("UX-FIND-4: a page kept in Rules lights the Rules row, which has no folder in the list of pages", () => {
    const navigation = (active: "rules" | "pages") => <PrimaryNavigation {...SECTIONS} newSidebar active={active} activePinnedPageId="p1" labels={labels} onNavigateSpaces={vi.fn()} />;
    const { rerender } = render(navigation("rules"));
    expect(screen.getByRole("button", { current: "page" })).toHaveAccessibleName(labels.rules);
    rerender(navigation("pages"));
    expect(screen.queryByRole("button", { current: "page" })).toBeNull();
  });

  it("UX-FIND-4: Recent leaves out pages open in a tab, but keeps the row just clicked until the person moves on", async () => {
    const open = vi.fn();
    const navigation = (current: string | null, titles: string[], tabs: string[]) => (
      <PrimaryNavigation {...SECTIONS} newSidebar active="pages" activePinnedPageId={current}
        labels={{ ...labels, recent: "Recent" }} onOpenPinnedPage={open} onNavigateSpaces={vi.fn()} isPageOpen={id => tabs.includes(id)}
        recentPages={titles.map(title => ({ id: title, title, section: "docs" }))} />
    );
    const titles = () => screen.queryAllByTitle(/./).filter(row => row.className.includes("notes-recent-page")).map(row => row.title);
    const { rerender } = render(navigation("One", ["One", "Two", "Three"], ["One"]));
    expect(titles()).toEqual(["Two", "Three"]);
    await userEvent.click(screen.getByTitle("Two"));
    expect(open).toHaveBeenCalledWith("Two");
    // Now open in a tab, and still where it was clicked, lit.
    rerender(navigation("Two", ["Two", "One", "Three"], ["One", "Two"]));
    expect(titles()).toContain("Two");
    expect(screen.getByRole("button", { current: "page" })).toBe(screen.getByTitle("Two"));
    rerender(navigation("One", ["One", "Two", "Three"], ["One", "Two"]));
    expect(titles()).toEqual(["Three"]);
    // With nothing left to show, the heading goes too.
    rerender(navigation("One", ["One", "Two"], ["One", "Two"]));
    expect(screen.queryByText("Recent")).toBeNull();
  });

  it("UX-FIND-4: clicking another Recent row replaces the previously clicked open page", async () => {
    const navigation = (current: string | null, pages: string[], tabs: string[]) => (
      <PrimaryNavigation {...SECTIONS} newSidebar active="pages" activePinnedPageId={current}
        labels={{ ...labels, recent: "Recent" }} onOpenPinnedPage={vi.fn()} onNavigateSpaces={vi.fn()}
        isPageOpen={id => tabs.includes(id)}
        recentPages={pages.map(title => ({ id: title, title, section: "docs" }))} />
    );
    const titles = () => screen.queryAllByTitle(/./).filter(row => row.className.includes("notes-recent-page")).map(row => row.title);
    const { rerender } = render(navigation(null, ["A", "B", "C", "D"], []));
    expect(titles()).toEqual(["A", "B", "C"]);
    await userEvent.click(screen.getByTitle("A"));
    rerender(navigation("A", ["A", "B", "C", "D"], ["A"]));
    expect(titles()).toEqual(["A", "B", "C"]);
    await userEvent.click(screen.getByTitle("B"));
    rerender(navigation("B", ["B", "A", "C", "D"], ["A", "B"]));
    expect(titles()).toEqual(["B", "C", "D"]);
  });

  it("UX-FIND-4: shows the same rows in the same order, with no More menu, Topics, Memories or Sources", () => {
    renderNavigation("pages");
    expect(railLabels()).toEqual(["Home", "Spaces", "Rules", "Plugins", "Docs", "Graph"]);
    expect(screen.queryByRole("button", { name: "More" })).not.toBeInTheDocument();
    // Topics open from the graph (Qi-Xuan 2026-11-09 19:37 PT).
    for (const name of ["Topics", "Memories", "Sources", "Library", "Wiki"]) expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  });

  it("navigates from each destination", async () => {
    const user = userEvent.setup();
    const callbacks = renderNavigation(null, false);
    for (const name of ["Home", "Docs", "Plugins", "Rules", "Spaces", "Graph"]) await user.click(screen.getByRole("button", { name }));
    expect(callbacks.home).toHaveBeenCalledOnce();
    expect(callbacks.pages).toHaveBeenCalledOnce();
    expect(callbacks.skills).toHaveBeenCalledOnce();
    expect(callbacks.rules).toHaveBeenCalledOnce();
    expect(callbacks.spaces).toHaveBeenCalledWith(false);
    expect(callbacks.graph).toHaveBeenCalledOnce();
  });

  it("marks exactly one current destination", () => {
    renderNavigation("rules");
    const current = screen.getAllByRole("button").filter((button) => button.getAttribute("aria-current") === "page");
    expect(current.map((button) => button.getAttribute("aria-label"))).toEqual(["Rules"]);
  });

  it("leaves out a destination with no route", () => {
    render(<PrimaryNavigation active={null} labels={labels} onNavigateHome={vi.fn()} {...SECTIONS} onNavigateSpaces={vi.fn()} />);
    expect(railLabels()).toEqual(["Home", "Spaces", "Rules", "Plugins", "Docs"]);
  });

  it("UX-FIND-4: the rows never change with labels or icons and nothing nests under them", () => {
    const navigation = (compact: boolean) => <PrimaryNavigation
      active={null}
      compact={compact}
      labels={labels}
      onNavigateHome={vi.fn()}
      {...SECTIONS}
      onNavigateSpaces={vi.fn()}
      onNavigateGraph={vi.fn()}
    />;
    const { container, rerender } = render(navigation(false));
    const rows = ["Home", "Spaces", "Rules", "Plugins", "Docs", "Graph"];
    expect(railLabels()).toEqual(rows);
    // No page list, folder tree or fold control lives in the navigation.
    expect(container.querySelector(".notes-wiki-section, .wiki-workspace-directory, [aria-expanded]")).toBeNull();
    expect(container.querySelector("nav")?.children).toHaveLength(rows.length);
    rerender(navigation(true));
    expect(railLabels()).toEqual(rows);
  });

  it("UX-FIND-6: shows pinned pages under the destinations with a heading, and opens, unpins and reorders them", async () => {
    const user = userEvent.setup();
    const open = vi.fn();
    const unpin = vi.fn();
    const { container } = render(<PrimaryNavigation
      active={null}
      labels={{ ...labels, pinned: "Pinned", unpin: (title) => `Unpin ${title}` }}
      onNavigateHome={vi.fn()} {...SECTIONS} onNavigateSpaces={vi.fn()} onNavigateGraph={vi.fn()}
      pinnedPages={[{ id: "p1", title: "Weekly review" }, { id: "p2", title: "Agents" }]}
      activePinnedPageId="p2"
      onOpenPinnedPage={open}
      onUnpinPage={unpin}
    />);
    expect(railLabels()).toEqual(["Home", "Spaces", "Rules", "Plugins", "Docs", "Graph", "Weekly review", "Unpin Weekly review", "Agents", "Unpin Agents"]);
    const group = screen.getByRole("group", { name: "Pinned" });
    expect(group.textContent).toBe("PinnedWeekly reviewAgents");
    expect(container.querySelector(".notes-pinned-pages")?.previousElementSibling?.getAttribute("aria-label")).toBe("Graph");
    expect(screen.getByRole("button", { name: "Agents" })).toHaveAttribute("aria-current", "page");
    await user.click(screen.getByRole("button", { name: "Weekly review" }));
    expect(open).toHaveBeenCalledWith("p1");
    await user.click(screen.getByRole("button", { name: "Unpin Agents" }));
    expect(unpin).toHaveBeenCalledWith("p2");
  });

  it("UX-FIND-6: a starred page dragged down lands below the row it is dropped on, dragged up above it", () => {
    const move = vi.fn();
    render(<PrimaryNavigation
      active={null} labels={{ ...labels, pinned: "Pinned" }}
      onNavigateHome={vi.fn()} {...SECTIONS} onNavigateSpaces={vi.fn()}
      pinnedPages={[{ id: "p1", title: "One" }, { id: "p2", title: "Two" }, { id: "p3", title: "Three" }]}
      onOpenPinnedPage={vi.fn()} onMovePinnedPage={move}
    />);
    const row = (title: string) => screen.getByRole("button", { name: title }).closest(".notes-pinned-page") as HTMLElement;
    const drag = (from: string, to: string) => {
      const dataTransfer = { effectAllowed: "", setData: vi.fn() };
      fireEvent.dragStart(row(from), { dataTransfer });
      // WebKitGTK, the Linux app's web view, drops only a drag that carries something.
      expect(dataTransfer.setData).toHaveBeenCalledWith("application/x-wenlan-star", expect.any(String));
      fireEvent.dragOver(row(to), { dataTransfer });
      fireEvent.drop(row(to), { dataTransfer });
    };
    // The handler passes the row that received the drop.
    drag("One", "Two");
    expect(move).toHaveBeenLastCalledWith("p1", "p2");
    // Onto the last row: the last place.
    drag("One", "Three");
    expect(move).toHaveBeenLastCalledWith("p1", "p3");
    // Up: above the row it is dropped on, as before.
    drag("Three", "One");
    expect(move).toHaveBeenLastCalledWith("p3", "p1");
  });

  it("keeps a hidden starred page after a page dropped onto the last visible row", () => {
    localStorage.clear();
    for (const id of ["a", "b", "h"]) pinPage({ id, title: id.toUpperCase() });
    render(<PrimaryNavigation
      active={null} labels={{ ...labels, pinned: "Pinned" }}
      onNavigateHome={vi.fn()} {...SECTIONS} onNavigateSpaces={vi.fn()}
      pinnedPages={readPinnedPages().filter((page) => page.id !== "h")}
      onOpenPinnedPage={vi.fn()} onMovePinnedPage={movePinnedPage}
    />);
    const row = (name: string) => screen.getByRole("button", { name }).closest(".notes-pinned-page") as HTMLElement;
    const dataTransfer = { effectAllowed: "", setData: vi.fn() };
    fireEvent.dragStart(row("A"), { dataTransfer });
    fireEvent.drop(row("B"), { dataTransfer });
    expect(readPinnedPages().map((page) => page.id)).toEqual(["b", "a", "h"]);
    localStorage.clear();
  });

  it("UX-FIND-6: with nothing pinned the left side has no pinned group", () => {
    render(<PrimaryNavigation active={null} labels={labels} onNavigateHome={vi.fn()} {...SECTIONS} onNavigateSpaces={vi.fn()} onOpenPinnedPage={vi.fn()} pinnedPages={[]} />);
    expect(screen.queryByRole("group")).not.toBeInTheDocument();
    expect(railLabels()).toEqual(["Home", "Spaces", "Rules", "Plugins", "Docs"]);
  });

  it("UX-FIND-4: lists the pages opened lately under Recent, each with its section, eight at most", async () => {
    const user = userEvent.setup();
    const open = vi.fn();
    const recent = [
      { id: "r1", title: "Pricing", section: "docs" }, { id: "r2", title: "Write release notes", section: "skills" },
      { id: "r3", title: "How we work", section: "rules" }, { id: "r4", title: "Onboarding", section: "docs" },
      { id: "r5", title: "Fifth", section: "docs" }, { id: "r6", title: "Sixth", section: "docs" },
      { id: "r7", title: "Seventh", section: "docs" }, { id: "r8", title: "Eighth", section: "docs" },
      { id: "r9", title: "One too many", section: "docs" },
    ] as const;
    const navigation = (compact: boolean) => <PrimaryNavigation
      active={null}
      compact={compact}
      labels={{ ...labels, recent: "Recent" }}
      onNavigateHome={vi.fn()} {...SECTIONS} onNavigateSpaces={vi.fn()} onNavigateGraph={vi.fn()}
      recentPages={recent}
      onOpenPinnedPage={open}
    />;
    const { rerender } = render(navigation(false));
    const group = screen.getByRole("group", { name: "Recent" });
    expect([...group.querySelectorAll("button")].map((row) => row.textContent)).toEqual(["Pricing", "Write release notes", "How we work", "Onboarding", "Fifth", "Sixth", "Seventh", "Eighth"]);
    expect(screen.getByRole("button", { name: "How we work" })).toHaveAccessibleDescription("Rules");
    expect(screen.getByRole("button", { name: "How we work" })).toHaveAttribute("title", "How we work");
    await user.click(screen.getByRole("button", { name: "Write release notes" }));
    expect(open).toHaveBeenCalledWith("r2");
    // Icons leave no room for a list of titles.
    rerender(navigation(true));
    expect(screen.queryByRole("group", { name: "Recent" })).not.toBeInTheDocument();
  });

  it("UX-FIND-4: Recent lists Spaces, skills and rules too, and opens each where it lives", async () => {
    const user = userEvent.setup();
    const openPage = vi.fn();
    const openRecent = vi.fn();
    const recent = [
      { id: "s1", title: "Wenlan", section: "spaces", kind: "space" }, { id: "release", title: "release", section: "skills", kind: "skill" },
      { id: "shared-Git", title: "Git", section: "rules", kind: "rule" }, { id: "p1", title: "Pricing", section: "docs" },
    ] as const;
    render(<PrimaryNavigation active={null} labels={{ ...labels, recent: "Recent" }} {...SECTIONS} onNavigateSpaces={vi.fn()}
      recentPages={recent} onOpenPinnedPage={openPage} onOpenRecent={openRecent} activePinnedPageId="s1" />);
    const group = screen.getByRole("group", { name: "Recent" });
    const rule = screen.getByRole("button", { name: "Git" });
    expect({
      icon: rule.querySelector("svg")?.dataset.navigationIcon,
      text: rule.textContent,
      description: rule.getAttribute("aria-description"),
    }).toEqual({ icon: "rules", text: "Git", description: "Rules" });
    expect([...group.querySelectorAll("button")].map((row) => row.textContent)).toEqual(["Wenlan", "release", "Git", "Pricing"]);
    // A Space never reads as the open page, even when an id matches.
    expect(screen.getByRole("button", { name: "Wenlan" })).not.toHaveAttribute("aria-current");
    await user.click(screen.getByRole("button", { name: "release" }));
    expect(openRecent).toHaveBeenCalledWith(recent[1]);
    await user.click(screen.getByRole("button", { name: "Pricing" }));
    expect(openPage).toHaveBeenCalledWith("p1");
    expect(openRecent).toHaveBeenCalledTimes(1);
  });

  it("UX-SKILL-42: a Recent skill or rule reads as open while its tab is the open view", () => {
    const recent = [
      { id: "release", title: "release", section: "skills", kind: "skill" }, { id: "shared-Git", title: "Git", section: "rules", kind: "rule" },
    ] as const;
    const nav = (activeRecentTile: { kind: "skill" | "rule"; id: string } | null) => <PrimaryNavigation active={null} labels={{ ...labels, recent: "Recent" }} {...SECTIONS} onNavigateSpaces={vi.fn()}
      recentPages={recent} onOpenPinnedPage={vi.fn()} onOpenRecent={vi.fn()} activeRecentTile={activeRecentTile} />;
    const { rerender } = render(nav({ kind: "skill", id: "release" }));
    expect(screen.getByRole("button", { name: "release" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "Git" })).not.toHaveAttribute("aria-current");
    rerender(nav({ kind: "rule", id: "shared-Git" }));
    expect(screen.getByRole("button", { name: "Git" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "release" })).not.toHaveAttribute("aria-current");
    rerender(nav(null));
    expect(screen.queryByRole("button", { current: "page" })).toBeNull();
  });

  it("UX-HOME-8 has no Home row where there is no home", () => {
    render(<PrimaryNavigation active={null} labels={labels} {...SECTIONS} onNavigateSpaces={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Home" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Docs" })).toBeInTheDocument();
  });
});
