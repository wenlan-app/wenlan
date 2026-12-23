// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { i18n } from "../../../i18n";
import { PageChangeView } from "./PageChangeView";

const blocks = (...parts: string[]) => parts.join("\n\n");
const marked = (container: HTMLElement, kind: string) =>
  Array.from(container.querySelectorAll<HTMLElement>(`[data-page-change="${kind}"]`));

describe("PageChangeView", () => {
  afterEach(async () => {
    await i18n.changeLanguage("en");
  });

  it("folds three unchanged blocks behind a button the keyboard can open", async () => {
    render(<PageChangeView before={blocks("Alpha.", "Beta.", "Gamma.", "Old end.")} after={blocks("Alpha.", "Beta.", "Gamma.", "New end.")} />);
    const fold = screen.getByRole("button", { name: "Show 3 unchanged parts" });
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("Alpha.")).toBeNull();
    fold.focus();
    await userEvent.setup().keyboard("{Enter}");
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

  it("shows a changed heading formatted: the old one struck and marked removed, the new one marked added", () => {
    const { container } = render(<PageChangeView before={blocks("# Plan", "Keep.")} after={blocks("# Plans", "Keep.")} />);
    const [removed] = marked(container, "removed");
    const [added] = marked(container, "added");
    expect(within(removed).getByRole("heading", { name: "Plan" })).toBeTruthy();
    expect(within(added).getByRole("heading", { name: "Plans" })).toBeTruthy();
    expect(removed.textContent?.startsWith("Removed")).toBe(true);
    expect(added.textContent?.startsWith("Added")).toBe(true);
    // Two formatted blocks are never word-diffed into each other.
    expect(container.querySelector("ins, del")).toBeNull();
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

  it("shows unpaired blocks that can't show formatted as written, each with its mark", () => {
    const { container } = render(<PageChangeView
      before={blocks("Intro.", "| a |\n| --- |\n| 1 |")}
      after={blocks("Intro.", "| a |\n| --- |\n| 2 |", "A new **closing** line.")}
    />);
    expect(container.querySelector("ins, del")).toBeNull();
    const [removed] = marked(container, "removed");
    const added = marked(container, "added");
    expect(removed.textContent).toBe("Removed| a |\n| --- |\n| 1 |");
    expect(added.map((block) => block.textContent)).toEqual(["Added| a |\n| --- |\n| 2 |", "AddedA new closing line."]);
    expect(added[1].querySelector("strong")?.textContent).toBe("closing");
  });

  it("shows both sides as written when a table changed only its spacing", () => {
    const { container } = render(<PageChangeView before={blocks("Intro.", "| a |\n| --- |")} after={blocks("Intro.", "|  a |\n| --- |")} />);
    expect(marked(container, "changed")).toHaveLength(0);
    expect(marked(container, "removed")[0].textContent).toBe("Removed| a |\n| --- |");
    expect(marked(container, "added")[0].textContent).toBe("Added|  a |\n| --- |");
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
    expect(marked(container, "removed").map((block) => block.textContent)).toEqual(["刪除| 天氣 |\n| --- |\n| 下雨 |", "刪除今天出門。"]);
    expect(marked(container, "added").map((block) => block.textContent)).toEqual(["新增| 天氣 |\n| --- |\n| 晴天 |", "新增今天在家。"]);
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
