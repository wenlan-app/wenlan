// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { pagePreview } from "./NewPagesList";

const preview = (content: string) => pagePreview({ title: "Shed habits", content, summary: null, creation_kind: "human" } as never);

describe("pagePreview", () => {
  it("reads a list as words, without its marks", () => {
    expect(preview("# Tools\n\n- Oil the secateurs on Sundays.\n- Hang the rake tines down.\n* Lock the shed."))
      .toBe("Oil the secateurs on Sundays. Hang the rake tines down. Lock the shed.");
    expect(preview("1. Oil the **secateurs**\n2. [ ] Hang the rake\n3) Lock up")).toBe("Oil the secateurs · Hang the rake · Lock up");
  });

  it("leaves dashes and numbers inside a sentence", () => {
    expect(preview("The shed - and its lock - was built in\n2019. It holds.")).toBe("The shed - and its lock - was built in 2019. It holds.");
    expect(preview("**Tools** are kept here.")).toBe("Tools are kept here.");
  });
});
