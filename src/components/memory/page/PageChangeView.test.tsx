// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { i18n } from "../../../i18n";
import ContentRenderer from "../ContentRenderer";
import { PageChangeView } from "./PageChangeView";

const mermaid = vi.hoisted(() => ({ drawn: [] as string[] }));
vi.mock("../MermaidDiagram", () => ({
  default: ({ source }: { source: string }) => {
    mermaid.drawn.push(source);
    return null;
  },
}));

const blocks = (...parts: string[]) => parts.join("\n\n");
const marked = (container: HTMLElement, kind: string) =>
  Array.from(container.querySelectorAll<HTMLElement>(`[data-page-change="${kind}"]`));

describe("PageChangeView", () => {
  afterEach(async () => {
    await i18n.changeLanguage("en");
    mermaid.drawn.length = 0;
  });

  it("folds three unchanged blocks behind a button the keyboard can open", async () => {
    render(<PageChangeView before={blocks("Alpha.", "Beta.", "Gamma.", "Old end.")} after={blocks("Alpha.", "Beta.", "Gamma.", "New end.")} />);
    const fold = screen.getByRole("button", { name: "Show 3 unchanged parts" });
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("Alpha.")).toBeNull();
    const user = userEvent.setup();
    await user.tab();
    expect(document.activeElement).toBe(fold);
    await user.keyboard("{Enter}");
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    expect(fold.textContent).toBe("Hide unchanged parts");
    expect(screen.getByText("Alpha.")).toBeTruthy();
    expect(document.getElementById(fold.getAttribute("aria-controls") ?? "")?.textContent).toContain("Gamma.");
  });

  it("shows two unchanged blocks in full, with no button", () => {
    render(<PageChangeView before={blocks("Alpha.", "Beta.", "Old end.")} after={blocks("Alpha.", "Beta.", "New end.")} />);
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByText("Alpha.")).toBeTruthy();
    expect(screen.getByText("Beta.")).toBeTruthy();
  });

  it("shows a changed heading as one change with the changed word marked in its own text", () => {
    const { container } = render(<PageChangeView before={blocks("# Plan", "Keep.")} after={blocks("# Plans", "Keep.")} />);
    const [changed] = marked(container, "changed");
    expect(changed.textContent).toBe("Changed# Removed: PlanAdded: Plans");
    expect(marked(container, "removed")).toHaveLength(0);
  });

  it("marks only the changed words of a one-sentence edit, in the page's own text", () => {
    const { container } = render(<PageChangeView
      before={blocks("Intro.", "Tram **28** runs until 10 pm on *weekdays*.", "Outro.")}
      after={blocks("Intro.", "Tram **28** runs until 11 pm on *weekdays*.", "Outro.")}
    />);
    const [changed] = marked(container, "changed");
    expect(Array.from(changed.querySelectorAll("del, ins"), (mark) => mark.textContent)).toEqual(["Removed: 10", "Added: 11"]);
    expect(changed.textContent).toContain("Tram **28** runs until");
    expect(changed.querySelector("strong")).toBeNull();
  });

  it("marks a change to spacing inside formatted text, falling back to the exact word diff", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Gate\u3000\u3000A")} after={blocks("Intro.", "Gate B")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector(".page-change__body p")).toBeNull();
    expect(Array.from(changed.querySelectorAll("del, ins"), (mark) => mark.textContent)).toEqual(["Removed: \u237D\u237D\u3000\u3000A", "Added:  B"]);
  });

  for (const [kind, was, now] of [["paragraph", "Gate  A", "Gate A"], ["heading", "# Gate  A", "# Gate A"]]) {
    it(`marks spacing that alone changed in a ${kind}, as written`, () => {
      const { container } = render(<PageChangeView before={blocks("Intro.", was)} after={blocks("Intro.", now)} />);
      const [changed] = marked(container, "changed");
      expect(changed.querySelector(".page-change__body p, .page-change__body h1")).toBeNull();
      expect(blanks(changed)).toEqual([["Removed: 2 spaces", "··"], ["Added: 1 space", "·"]]);
      expect(marked(container, "removed")).toHaveLength(0);
    });
  }

  /** Each whitespace-only mark: what a screen reader hears, then the symbols shown. */
  const blanks = (container: HTMLElement) => Array.from(container.querySelectorAll("del, ins"))
    .filter((mark) => mark.querySelector(".page-change__blank"))
    .map((mark) => [mark.querySelector(".sr-only")?.textContent, mark.querySelector(".page-change__blank")?.textContent]);

  it("decides on the page's own text: spacing Markdown drops after a heading mark still shows", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "#  Gate A")} after={blocks("Intro.", "# Gate B")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector(".page-change__body h1")).toBeNull();
    expect(blanks(changed)).toEqual([["Removed: 2 spaces", "··"], ["Added: 1 space", "·"]]);
    expect(changed.querySelector("ins:not(:has(.page-change__blank))")?.textContent).toBe("Added: B");
  });

  it("names tabs and spaces by their own words, so a screen reader hears which is which", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Gate\t\tA")} after={blocks("Intro.", "Gate  A")} />);
    expect(blanks(marked(container, "changed")[0]!)).toEqual([["Removed: 2 tabs", "→→"], ["Added: 2 spaces", "··"]]);
  });

  it("shows a hard line break taken out as the exact text, its blanks named", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Stop here  \nthen go.")} after={blocks("Intro.", "Stop here\nthen go.")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector(".page-change__body p")).toBeNull();
    expect(blanks(changed)).toEqual([["Removed: 2 spaces, spacing", "··↵"], ["Added: spacing", "↵\n"]]);
  });

  it("says only spacing changed for an added blank line and a removed one", () => {
    const added = render(<PageChangeView before={"Intro.\n\nOutro."} after={"Intro.\n\n\nOutro."} />);
    expect(marked(added.container, "changed").map((block) => block.textContent)).toEqual(["ChangedOnly spacing or blank lines changed"]);
    expect(added.container.querySelector("del, ins")).toBeNull();
    added.unmount();
    const removed = render(<PageChangeView before={"Intro.\n\n\nOutro."} after={"Intro.\n\nOutro."} />);
    expect(marked(removed.container, "changed").map((block) => block.textContent)).toEqual(["ChangedOnly spacing or blank lines changed"]);
  });

  it("marks a leading space that left along with a word edit", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", " Gate A")} after={blocks("Intro.", "Gate B")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector(".page-change__blank")?.closest("del")).toBeTruthy();
    expect(changed.querySelector("del:has(.page-change__blank) .sr-only")?.textContent).toBe("Removed: 1 space");
    expect(changed.querySelector("ins")?.textContent).toBe("Added: B");
  });

  it("marks a non-breaking space written as &nbsp; in the page's own text", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Gate&nbsp;A closes")} after={blocks("Intro.", "Gate A opens")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector("del")?.textContent).toContain("&nbsp;");
  });

  it("says only spacing changed when the page gained nothing but blanks", () => {
    const { container } = render(<PageChangeView before="" after={"   \n"} />);
    expect(marked(container, "changed")[0]?.textContent).toBe("ChangedOnly spacing or blank lines changed");
  });

  it("word-diffs a changed quote in its own text, so an embed that changed shows", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "> ![[old.png|Map]]")} after={blocks("Intro.", "> ![[new.png|Map]]")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector("del")?.textContent).toBe("Removed: ![[old.png|Map]]");
    expect(changed.querySelector("ins")?.textContent).toBe("Added: ![[new.png|Map]]");
  });

  it("shows spacing in blocks that changed side by side, each block as its own text", () => {
    const { container } = render(<PageChangeView
      before={blocks("Intro.", "#  Gate", "Some text.")}
      after={blocks("Intro.", "# Gate", "Other text.")}
    />);
    const removed = marked(container, "removed");
    expect(removed.map((block) => block.querySelector(".page-change__blank")?.textContent)).toEqual(["··", undefined]);
    expect(removed[0].querySelector("del .sr-only")?.textContent).toBe("Removed: ");
    expect(container.querySelector("h1")).toBeNull();
  });

  it("says only spacing changed when the page gained a block of only a non-breaking space", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.")} after={blocks("Intro.", "\u00A0")} />);
    expect(marked(container, "changed").map((block) => block.textContent)).toEqual(["ChangedOnly spacing or blank lines changed"]);
    expect(marked(container, "added")).toHaveLength(0);
  });

  it("shows a space that became a non-breaking space next to a word change", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Gate A closes")} after={blocks("Intro.", "Gate\u00A0B closes")} />);
    const ins = marked(container, "changed")[0].querySelector("ins");
    expect(ins?.querySelector(".page-change__blank")?.textContent).toBe("\u237D");
    expect(ins?.textContent).toBe("Added: \u237D\u00A0B");
  });

  it("shows a non-breaking space in a block too long to diff by word", () => {
    const words = Array.from({ length: 1001 }, (_, i) => `w${i}`);
    const after = [...words];
    after[500] = `${after[500]}\u00A0${after[501]}`;
    after.splice(501, 1);
    const { container } = render(<PageChangeView before={blocks("Intro.", words.join(" "))} after={blocks("Intro.", after.join(" "))} />);
    const ins = marked(container, "changed")[0].querySelector("ins");
    expect(Array.from(ins?.querySelectorAll(".page-change__blank") ?? [], (blank) => blank.textContent)).toEqual(["\u237D"]);
  });

  it("shows two or more plain spaces inside a word mark as symbols, a single space as itself", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Go now.")} after={blocks("Intro.", "Go to  the gate now.")} />);
    const ins = marked(container, "changed")[0].querySelector("ins");
    expect(ins?.textContent).toBe("Added: to··  the gate ");
  });

  it("shows a zero-width space inside a word mark", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Gate A closes")} after={blocks("Intro.", "Gate\u200BB closes")} />);
    const ins = marked(container, "changed")[0].querySelector("ins");
    expect(ins?.querySelector(".page-change__blank")?.textContent).toBe("\u237D");
    expect(ins?.querySelector(".sr-only:not(:first-child)")?.textContent).toBe("\u200B");
  });

  it("keeps an emoji built with joiners whole in a mark, and shows a lone joiner between letters", () => {
    const family = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}";
    const thumbs = "\u{1F44D}\u{1F3FD}\u200D\u{1F525}";
    const { container } = render(<PageChangeView before={blocks("Intro.", "Go now.")} after={blocks("Intro.", `Go ${family} ${thumbs} a\u200Db now.`)} />);
    const ins = marked(container, "changed")[0].querySelector("ins");
    expect(ins?.textContent).toContain(`${family} ${thumbs}`);
    expect(Array.from(ins?.querySelectorAll(".page-change__blank") ?? [], (blank) => blank.textContent)).toEqual(["\u237D"]);
  });

  it("says only spacing changed when the page gained a block of only a zero-width space", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.")} after={blocks("Intro.", "\u200B")} />);
    expect(marked(container, "changed").map((block) => block.textContent)).toEqual(["ChangedOnly spacing or blank lines changed"]);
    expect(marked(container, "added")).toHaveLength(0);
  });

  it("marks a change to formatting alone, such as a word made bold, as its own text", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Book ahead.")} after={blocks("Intro.", "Book **ahead**.")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector("ins")?.textContent).toBe("Added: **ahead**.");
    expect(changed.querySelector("del")?.textContent).toBe("Removed: ahead.");
  });

  it("word-diffs a changed list item as written", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "- Ramiro\n- Time Out Market")} after={blocks("Intro.", "- Ramiro\n- Time Out Market, go early")} />);
    const [changed] = marked(container, "changed");
    expect(Array.from(changed.querySelectorAll("del, ins"), (mark) => mark.textContent)).toEqual(["Removed: Market", "Added: Market, go early"]);
    expect(changed.querySelector(".page-change__source")?.textContent?.startsWith("- Ramiro\n- Time Out ")).toBe(true);
  });

  it("shows both sides of a paragraph that became a heading, each as its own text", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Getting around")} after={blocks("Intro.", "## Getting around")} />);
    expect(marked(container, "changed")).toHaveLength(0);
    expect(marked(container, "removed").map((block) => block.textContent)).toEqual(["RemovedRemoved: Getting around"]);
    expect(marked(container, "added").map((block) => block.textContent)).toEqual(["AddedAdded: ## Getting around"]);
    expect(container.querySelector("h2")).toBeNull();
  });

  it("keeps each side's own spacing in a word diff that also changed indentation", () => {
    const before = "```\nif ready:\n    run(old)\n```";
    const after = "```\nif ready:\nrun(new)\n```";
    const { container } = render(<PageChangeView before={blocks("Intro.", before)} after={blocks("Intro.", after)} />);
    const [changed] = marked(container, "changed");
    // Each part's raw text: its spacing symbols are drawn for the eye only.
    const raw = (part: Element) => {
      const copy = part.cloneNode(true) as Element;
      copy.querySelectorAll(".page-change__blank").forEach((blank) => blank.remove());
      return (copy.textContent ?? "").replace(/^(Removed|Added): /, "");
    };
    const words = Array.from(changed.querySelector(".page-change__source")?.children ?? []).map((part) => ({ tag: part.tagName, text: raw(part) }));
    const side = (skip: string) => words.filter((word) => word.tag !== skip).map((word) => word.text).join("");
    expect(side("INS")).toBe(before);
    expect(side("DEL")).toBe(after);
    // The indentation that left is marked removed, not shown as if it stayed.
    expect(words.find((word) => word.tag === "DEL")?.text).toContain("    run(old)");
    expect(changed.querySelector("del .page-change__blank")?.textContent).toBe("····");
    expect(words.find((word) => word.tag === "INS")?.text).toMatch(/^run\(new\)/);
  });

  it("shows a diagram and an image as text, never drawing or loading them", () => {
    const diagram = "```mermaid\ngraph TD\n  A[\"<img src=https://example.com/x.png>\"] --> B\n```";
    render(<ContentRenderer content={diagram} variant="detail" preserveMarkdown allowImages={false} />);
    // The page view does draw it, so the spy can see a diagram drawn.
    expect(mermaid.drawn).toHaveLength(1);
    mermaid.drawn.length = 0;
    const { container } = render(<PageChangeView
      before={blocks(diagram, "![Map of the trams](https://example.com/map.png)", "Old end.")}
      after={blocks(diagram, "![Map of the trams](https://example.com/map.png)", "New end.")}
    />);
    expect(mermaid.drawn).toEqual([]);
    expect(container.querySelector(".page-change pre")?.textContent).toContain("graph TD");
    expect(container.querySelector(".page-change img")).toBeNull();
    expect(screen.getByText("Map of the trams")).toBeTruthy();
  });

  it("word-diffs one removed and one added table between unchanged text, with the marks spoken", () => {
    const { container } = render(<PageChangeView
      before={blocks("Intro.", "| Stop | Hour |\n| --- | --- |\n| Tram 28 | 10 pm |", "Outro.")}
      after={blocks("Intro.", "| Stop | Hour |\n| --- | --- |\n| Tram 28 | 11 pm |", "Outro.")}
    />);
    const [changed] = marked(container, "changed");
    expect(changed.textContent?.startsWith("Changed")).toBe(true);
    expect(container.querySelector("table")).toBeNull();
    expect(changed.querySelector("del")?.textContent).toMatch(/^Removed: +10$/);
    expect(changed.querySelector("ins")?.textContent).toMatch(/^Added: +11$/);
    expect(changed.querySelector("del .sr-only")?.textContent).toBe("Removed: ");
    expect(marked(container, "removed")).toHaveLength(0);
  });

  it("word-diffs a formatted block against one that can't show formatted, such as a sentence that gained a link", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "Tram 28 runs late.")} after={blocks("Intro.", "Tram 28 runs [late](https://example.com/28).")} />);
    const [changed] = marked(container, "changed");
    expect(changed.querySelector("ins")?.textContent).toContain("https://example.com/28");
    expect(container.querySelector("a")).toBeNull();
  });

  it("shows unpaired blocks as their own text, each whole in one mark", () => {
    const { container } = render(<PageChangeView
      before={blocks("Intro.", "| a |\n| --- |\n| 1 |")}
      after={blocks("Intro.", "| a |\n| --- |\n| 2 |", "A new **closing** line.")}
    />);
    const [removed] = marked(container, "removed");
    const added = marked(container, "added");
    expect(removed.querySelector("del")?.textContent).toBe("Removed: | a |\n| --- |\n| 1 |");
    expect(added.map((block) => block.querySelector("ins")?.textContent)).toEqual(["Added: | a |\n| --- |\n| 2 |", "Added: A new **closing** line."]);
    expect(container.querySelector("strong, table")).toBeNull();
  });

  it("marks spacing that alone changed in a table, as written", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "| a |\n| --- |")} after={blocks("Intro.", "|  a |\n| --- |")} />);
    const [changed] = marked(container, "changed");
    expect(blanks(changed)).toEqual([["Removed: 1 space", "·"], ["Added: 2 spaces", "··"]]);
    expect(marked(container, "removed")).toHaveLength(0);
  });

  it("says so when the text did not change", () => {
    render(<PageChangeView before={"Same.\r\n"} after={"Same.\n"} />);
    expect(screen.getByText("The text didn’t change.")).toBeTruthy();
  });

  it("reads in Chinese: the fold button and every mark", async () => {
    await i18n.changeLanguage("zh-Hant");
    const { container } = render(<PageChangeView
      before={blocks("第一段。", "第二段。", "第三段。", "| 天氣 |\n| --- |\n| 下雨 |", "今天出門。")}
      after={blocks("第一段。", "第二段。", "第三段。", "| 天氣 |\n| --- |\n| 晴天 |", "今天在家。")}
    />);
    expect(screen.getByRole("button", { name: "顯示 3 段沒變的內容" })).toBeTruthy();
    expect(marked(container, "changed")).toHaveLength(0);
    // A table and a paragraph both changed: two removed and two added, so none pair up.
    expect(marked(container, "removed").map((block) => block.textContent)).toEqual(["刪除刪除： | 天氣 |\n| --- |\n| 下雨 |", "刪除刪除： 今天出門。"]);
    expect(marked(container, "added").map((block) => block.textContent)).toEqual(["新增新增： | 天氣 |\n| --- |\n| 晴天 |", "新增新增： 今天在家。"]);
  });

  it("word-diffs a Chinese table cell", async () => {
    await i18n.changeLanguage("zh-Hans");
    const { container } = render(<PageChangeView before={blocks("前言。", "| 天气 |\n| --- |\n| 下雨 |")} after={blocks("前言。", "| 天气 |\n| --- |\n| 晴天 |")} />);
    const [changed] = marked(container, "changed");
    expect(changed.textContent?.startsWith("修改")).toBe(true);
    expect(changed.querySelector("del")?.textContent).toContain("删除：");
    expect(changed.querySelector("del")?.textContent).toContain("雨");
    expect(changed.querySelector("ins")?.textContent).toContain("新增：");
    expect(changed.querySelector("ins")?.textContent).toContain("晴");
  });
});
