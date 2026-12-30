// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { cardSection, cardSectionOf, coverOf, fileNames, headingOf, isFullPath, materialCard, namesFiles, typedPath, withNewPath } from "./materialCards";

describe("materialCards", () => {
  it("reads the same full paths the daemon does", () => {
    for (const path of ["/f/a.mp4", "~/Movies/a.mp4", "C:\\f\\a.mp4", "D:/f"]) expect(isFullPath(path)).toBe(true);
    for (const path of ["a.mp4", "//server/a", "\\\\server\\a", "/\\server\\a", "~/\\\\server\\a", "~//server/a", "/", "~", "C:"]) expect(isFullPath(path)).toBe(false);
  });

  it("finds the preview of the card that names the file", () => {
    const text = "> [!material] A\n> ![](_attachments/a.png)\n> `/f/a`\n\n> [!material] B\n> ![[b.png|300]]\n> `/f/b`\n\n> [!material] C\n> `/f/c`";
    expect(coverOf(text, "/f/a")).toEqual({ src: "_attachments/a.png" });
    expect(coverOf(text, "/f/b")).toEqual({ embed: "b.png|300" });
    expect(coverOf(text, "/f/c")).toBeNull();
    expect(headingOf(text, "/f/b")).toBe("[!material] B");
  });

  it("leaves out a place for a path that is not filled in", () => {
    const drawn = materialCard([{ type: "text", value: "A" }], [{ type: "paragraph", children: [{ type: "text", value: "Low sun\n``" }] }]);
    expect(JSON.stringify(drawn)).toContain("Low sun");
    expect(JSON.stringify(drawn)).not.toContain("``");
  });

  it("changes only the named path, and only to a full one", () => {
    const text = "> [!material] A\n> `/f/a`\n> `/f/a2`";
    expect(withNewPath(text, "/f/a", "/g/a")).toBe("> [!material] A\n> `/g/a`\n> `/f/a2`");
    expect(withNewPath(text, "/f/a", "a.mp4")).toBeNull();
    expect(withNewPath(text, "/f/none", "/g/a")).toBeNull();
    const around = "See `/f/a`.\r\n\r\n> [!material] A\r\n> `/f/a`\r\n\r\n> [!note] N\r\n> `/f/a`";
    expect(withNewPath(around, "/f/a", "/g/a")).toBe(around.split("`/f/a`").join("`/g/a`"));
    const code = "```\n`/f/a`\n```\n- `/f/a`";
    expect(withNewPath(code, "/f/a", "/g/a")).toBe("```\n`/f/a`\n```\n- `/g/a`");
    // Code blocks of any shape stay, and nothing below them is missed.
    for (const block of ["- ```sh\n  `/f/a`\n  ```", "```x``` and more", "````md\n```js\n`/f/a`\n````", "    `/f/a`"]) {
      expect(withNewPath(`${block}\n\nSee \`/f/a\`.`, "/f/a", "/g/a")).toBe(`${block}\n\nSee \`/g/a\`.`);
    }
    expect(withNewPath("See `/f/a\nb`.", "/f/a b", "/g/a")).toBe("See `/g/a`.");
    const table = "| A |\n| --- |\n| `/f/a\\|b` |\n\nIn `/f/a|b`.";
    expect(withNewPath(table, "/f/a|b", "/g/c|d")).toBe("| A |\n| --- |\n| `/g/c\\|d` |\n\nIn `/g/c|d`.");
  });

  it("asks about a page's files only when it may name one", () => {
    for (const text of ["> [!material] A", "- Glints `/f/water glints.mp4`", "| Boat | `C:\\f\\boat.MOV` |"]) expect(namesFiles(text)).toBe(true);
    for (const text of ["Call `/api/pages`", "`a.mp4`", "See /f/a.mp4", "`~/code/main.rs`"]) expect(namesFiles(text)).toBe(false);
  });

  it("reads the same dropped lines the daemon does", () => {
    const card = (line: string) => {
      const drawn = materialCard([{ type: "text", value: "First try" }], [{ type: "paragraph", children: [{ type: "text", value: `Picture\n${line}` }] }]);
      return { dropped: JSON.parse(drawn.data!.hProperties!.dataMaterial as string).dropped, bold: JSON.stringify(drawn).match(/"strong".*?"value":"([^"]*)"/)?.[1] };
    };
    expect(card("Dropped for Hall: the tail is cut off")).toEqual({ dropped: true, bold: "Dropped for Hall:" });
    for (const line of ["Dropped", "dropped: old", "Dropped For Hall: x", "Dropped for Act 1: Lake: x", "弃用，改用Hall：尾巴被切掉", "棄用：尾巴被切掉"]) expect(card(line).dropped).toBe(true);
    for (const line of ["Dropped frames: none", "Not dropped: yes", "droppedout"]) expect(card(line).dropped).toBe(false);
  });

  it("calls a file by its name, and by its folder too when two share one", () => {
    expect(fileNames(["/f/a.mp4", "/f/clips/", "C:\\f\\b.mp4"])).toEqual(["a.mp4", "clips", "b.mp4"]);
    expect(fileNames(["/f/one/Mix.flac", "/f/two/Mix.flac", "/f/c.png"])).toEqual(["one/Mix.flac", "two/Mix.flac", "c.png"]);
    expect(fileNames(["/a/one/Mix.flac", "/b/one/Mix.flac"])).toEqual(["a/one/Mix.flac", "b/one/Mix.flac"]);
  });

  it("finds a path wherever a card holds one", () => {
    const text = (value: string) => ({ type: "text", value });
    const path = (value: string) => ({ type: "inlineCode", value });
    const cell = (value: string) => ({ type: "tableCell", children: [path(value)] });
    const drawn = materialCard(
      [text("Songs "), { type: "strong", children: [path("/f/a.m4a")] }],
      [
        { type: "table", children: [{ type: "tableRow", children: [cell("/f/b.m4a"), cell("/f/c.m4a")] }] },
        { type: "paragraph", children: [{ type: "linkReference", children: [text("Take "), path("/f/d.m4a")] }] },
        { type: "paragraph", children: [text("Dropped "), { type: "strong", children: [path("/f/e.m4a")] }] },
      ],
    );
    const card = JSON.parse(drawn.data!.hProperties!.dataMaterial as string);
    expect(card.paths).toEqual(["/f/a.m4a", "/f/b.m4a", "/f/c.m4a", "/f/d.m4a", "/f/e.m4a"]);
    expect(card.dropped).toBe(true);
    const shown = JSON.stringify(drawn.children);
    for (const name of "abcde") expect(shown).toContain(`"value":"${name}.m4a"`);
    expect(shown).not.toContain('"value":"/f/');
    expect(JSON.stringify(drawn).match(/"linkReference".*?d\.m4a"/)![0]).not.toContain("dataMaterialFile");
  });

  it("knows a card by its title however the line is marked up", () => {
    for (const line of ["> [!material] Hall", "  >[!Material]- **Hall** "]) expect(cardSectionOf(line)?.toLowerCase()).toBe(cardSection("hall"));
    expect(cardSectionOf("> [!material] shot_01")).toBe(cardSection("shot_01"));
    for (const line of ["> Hall", "> [!note] Hall", "# Hall"]) expect(cardSectionOf(line)).toBeNull();
  });

  it("takes a path as Windows copies it, in quotes", () => {
    expect(typedPath(' "C:\\f\\a b.mp4" ')).toBe("C:\\f\\a b.mp4");
    expect(typedPath("/f/it's.mp4")).toBe("/f/it's.mp4");
  });
});
