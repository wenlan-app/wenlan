import { describe, expect, it } from "vitest";
import { firstWithHeld, holdReasonText } from "./heldResults";

describe("firstWithHeld", () => {
  it("UX-MEM-7 keeps held memories after a full page of normal results", () => {
    const normal = [1, 2, 3, 4].map((i) => ({ id: `n${i}`, on_hold: null }));
    const held = { id: "h", on_hold: "Codex remembers it differently." };
    expect(firstWithHeld([...normal, held], 3).map((r) => r.id)).toEqual(["n1", "n2", "n3", "h"]);
    expect(firstWithHeld(normal, 3).map((r) => r.id)).toEqual(["n1", "n2", "n3"]);
  });
});

describe("holdReasonText", () => {
  it("UX-MEM-7 reads a hold reason as plain words in a tooltip, without backticks or its full stop", () => {
    expect(holdReasonText("Codex remembers it differently: sccache lives in `.cargo/config.toml`."))
      .toBe("Codex remembers it differently: sccache lives in .cargo/config.toml");
    expect(holdReasonText("Codex 記得的不一樣。")).toBe("Codex 記得的不一樣");
  });
});
