import { describe, expect, it } from "vitest";
import { i18n } from "../i18n";
import { firstWithHeld, holdReasonText, toolDisagreement, topicMemories } from "./heldResults";

describe("firstWithHeld", () => {
  it("UX-MEM-7 keeps held memories after a full page of normal results", () => {
    const normal = [1, 2, 3, 4].map((i) => ({ id: `n${i}`, on_hold: null }));
    const held = { id: "h", on_hold: "Codex remembers it differently." };
    expect(firstWithHeld([...normal, held], 3).map((r) => r.id)).toEqual(["n1", "n2", "n3", "h"]);
    expect(firstWithHeld(normal, 3).map((r) => r.id)).toEqual(["n1", "n2", "n3"]);
  });
});

describe("topicMemories", () => {
  it("lists the topic's own memories at any score, and others only when they score well", () => {
    const own = { id: "own", entity_id: "topic", score: 0.1 };
    const near = { id: "near", entity_id: null, score: 0.6 };
    const far = { id: "far", entity_id: null, score: 0.4 };
    expect(topicMemories([own, near, far], "topic").map((r) => r.id)).toEqual(["own", "near"]);
  });
});

describe("holdReasonText", () => {
  it("UX-MEM-7 reads a hold reason as plain words in a tooltip, without backticks or its full stop", () => {
    const en = i18n.getFixedT("en");
    expect(holdReasonText(en, "Codex remembers it differently: sccache lives in `.cargo/config.toml`."))
      .toBe("Codex remembers it differently: sccache lives in .cargo/config.toml");
    expect(holdReasonText(en, "Codex 記得的不一樣。")).toBe("Codex 記得的不一樣");
  });

  it("UX-MEM-7 says a tool's disagreement in the person's language, the tool's own words kept as they are", () => {
    const reason = "Codex remembers it differently: releases are manual.";
    expect(holdReasonText(i18n.getFixedT("en"), reason)).toBe("Codex remembers it differently: releases are manual");
    expect(holdReasonText(i18n.getFixedT("zh-Hans"), reason)).toBe("Codex 记得不一样：releases are manual");
    expect(holdReasonText(i18n.getFixedT("zh-Hant"), "Claude Code remembers it differently: by `hand`"))
      .toBe("Claude Code 記得不一樣：by hand");
  });

  it("UX-MEM-7 says a disagreement with no words from the tool in the person's language too", () => {
    expect(holdReasonText(i18n.getFixedT("zh-Hans"), "Claude Code remembers it differently.")).toBe("Claude Code 记得不一样");
    expect(holdReasonText(i18n.getFixedT("zh-Hant"), "Codex remembers it differently")).toBe("Codex 記得不一樣");
    expect(holdReasonText(i18n.getFixedT("en"), "Claude Code remembers it differently.")).toBe("Claude Code remembers it differently");
  });

  it("takes off only the closing full stop of the tool's words", () => {
    expect(holdReasonText(i18n.getFixedT("en"), "Codex remembers it differently: wait..."))
      .toBe("Codex remembers it differently: wait..");
  });

  it("shows any other reason as it is", () => {
    const zh = i18n.getFixedT("zh-Hans");
    expect(holdReasonText(zh, "Cursor remembers it differently: x.")).toBe("Cursor remembers it differently: x");
    expect(holdReasonText(zh, "Held by hand.")).toBe("Held by hand");
  });
});

describe("toolDisagreement", () => {
  it("UX-MEM-7 reads the tool and its words from the stored English reason, and nothing else", () => {
    expect(toolDisagreement("Codex remembers it differently: use npm.")).toEqual({ tool: "Codex", quote: "use npm." });
    expect(toolDisagreement("Claude Code remembers it differently.")).toEqual({ tool: "Claude Code", quote: "" });
    expect(toolDisagreement("Held by hand.")).toBeNull();
  });
});
