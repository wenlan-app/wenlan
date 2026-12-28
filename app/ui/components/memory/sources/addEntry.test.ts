import { describe, expect, it } from "vitest";
import { readAddEntries, readAddEntry } from "./addEntry";

describe("what was pasted into Add to Wenlan", () => {
  it.each([
    ["https://example.com/a?b=1", { kind: "link", url: "https://example.com/a?b=1" }],
    ["acme.com/pricing", { kind: "link", url: "https://acme.com/pricing" }],
    ["~/Documents/My notes", { kind: "path", path: "~/Documents/My notes" }],
    ["'/Users/me/My notes'", { kind: "path", path: "/Users/me/My notes" }],
    ["\"C:\\Users\\me\\Notes\"", { kind: "path", path: "C:\\Users\\me\\Notes" }],
    ["file:///Users/me/My%20notes", { kind: "path", path: "/Users/me/My notes" }],
    ["file:///C:/Users/me", { kind: "path", path: "C:/Users/me" }],
  ])("reads %s", (raw, entry) => expect(readAddEntry(raw)).toEqual(entry));

  it.each(["", "plan.md", "Q3-plan.docx", "a sentence about notes", "Documents/notes", "https://user:key@example.com", "https://a b.com", "ftp://example.com"])(
    "does not guess at %j", (raw) => expect(readAddEntry(raw)).toBeNull());

  it("takes several lines, and none of a paragraph that only starts with a link", () => {
    expect(readAddEntries("https://a.com\n\nhttps://b.com\n")).toHaveLength(2);
    expect(readAddEntries("https://a.com\nand then I wrote this")).toBeNull();
    expect(readAddEntries("# My notes\nhttps://a.com")).toBeNull();
  });
});
