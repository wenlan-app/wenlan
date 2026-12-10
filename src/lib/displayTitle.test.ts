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

  it("drops a commit id from a suggested title", () => {
    expect(displayTitle("Fix the importer 16e25880")).toBe("Fix the importer");
    expect(displayTitle("Fix the importer (commit 16e25880a1b2)")).toBe("Fix the importer");
    expect(displayTitle("Release notes for deadbeef1 and more")).toBe("Release notes for and more");
    expect(displayTitle("Decade of defaced pages")).toBe("Decade of defaced pages");
    expect(displayTitle("2026-12-09 notes")).toBe("2026-12-09 notes");
  });

  it("keeps words and dates that only look like hex", () => {
    expect(displayTitle("decade2025 retro")).toBe("decade2025 retro");
    expect(displayTitle("Cafe 2024abc menu")).toBe("Cafe 2024abc menu");
    expect(displayTitle("Fix a1b2c3d")).toBe("Fix");
  });
});
