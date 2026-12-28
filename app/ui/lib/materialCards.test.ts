// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { coverOf, headingOf, isFullPath, typedPath, withNewPath } from "./materialCards";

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

  it("changes only the named path, and only to a full one", () => {
    const text = "> [!material] A\n> `/f/a`\n> `/f/a2`";
    expect(withNewPath(text, "/f/a", "/g/a")).toBe("> [!material] A\n> `/g/a`\n> `/f/a2`");
    expect(withNewPath(text, "/f/a", "a.mp4")).toBeNull();
    expect(withNewPath(text, "/f/none", "/g/a")).toBeNull();
    const around = "See `/f/a`.\r\n\r\n> [!material] A\r\n> `/f/a`\r\n\r\n> [!note] N\r\n> `/f/a`";
    expect(withNewPath(around, "/f/a", "/g/a")).toBe(around.replace("A\r\n> `/f/a`", "A\r\n> `/g/a`"));
  });

  it("takes a path as Windows copies it, in quotes", () => {
    expect(typedPath(' "C:\\f\\a b.mp4" ')).toBe("C:\\f\\a b.mp4");
    expect(typedPath("/f/it's.mp4")).toBe("/f/it's.mp4");
  });
});
