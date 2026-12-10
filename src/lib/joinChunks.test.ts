// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { joinChunks } from "./joinChunks";

describe("joinChunks", () => {
  it("keeps an overlapping stretch once", () => {
    const shared = "Local-first, agent-agnostic positioning for people who keep their own notes.";
    const a = `Intro line one.\n\n${shared}`;
    const b = `${shared}\n\nNext part of the note.`;
    expect(joinChunks([a, b])).toBe(`Intro line one.\n\n${shared}\n\nNext part of the note.`);
  });

  it("drops a word fragment a mid-word cut left before the repeat", () => {
    const shared = "Local-first, agent-agnostic positioning for people who keep their own notes.";
    const a = `Goal and conte\n${shared}`;
    const b = `nt\n${shared}\n\nAfter it.`;
    const out = joinChunks([a, b]);
    expect(out).toBe(`Goal and conte\n${shared}\n\nAfter it.`);
    expect(out.split("Local-first").length - 1).toBe(1);
  });

  it("stitches a cut in the middle of a sentence", () => {
    const a = "Found destroyed user data, 300+ complaint threads across forums";
    const b = "royed user data, 300+ complaint threads across forums and then more.";
    expect(joinChunks([a, b])).toBe("Found destroyed user data, 300+ complaint threads across forums and then more.");
  });

  it("separates passages that do not overlap by a blank line", () => {
    expect(joinChunks(["First part.", "Second part."])).toBe("First part.\n\nSecond part.");
    expect(joinChunks([])).toBe("");
  });
});
