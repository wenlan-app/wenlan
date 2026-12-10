// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { displayTitle } from "./displayTitle";

describe("displayTitle", () => {
  it("drops the section label a brought-in file's copy carries", () => {
    expect(displayTitle("ISP Outage Runbook (section_h1)")).toBe("ISP Outage Runbook");
    expect(displayTitle("Notes (section_h2)")).toBe("Notes");
    expect(displayTitle("Notes (section_h2_part2)")).toBe("Notes");
  });
  it("leaves other titles alone", () => {
    expect(displayTitle("Plan (draft)")).toBe("Plan (draft)");
    expect(displayTitle(null)).toBeNull();
  });
});
