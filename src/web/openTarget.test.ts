// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { parseOpenTarget } from "./openTarget";

describe("parseOpenTarget", () => {
  it("recognizes supported destinations", () => {
    expect(parseOpenTarget("#/page/a%2Db_1.test")).toEqual({ kind: "page", pageId: "a-b_1.test" });
    expect(parseOpenTarget(`#/page/${"a".repeat(128)}`)).toEqual({ kind: "page", pageId: "a".repeat(128) });
    for (const kind of ["review", "search", "capture", "skills"] as const) {
      expect(parseOpenTarget(`#/${kind}`)).toEqual({ kind });
    }
  });

  it("refuses empty, malformed, unknown and unsafe destinations", () => {
    for (const hash of ["", "#", "#/unknown", "#/review/extra", "#/page/", "#/page/%", "#/page/%2F", "#/page/%C3%A9", `#/page/${"a".repeat(129)}`]) {
      expect(parseOpenTarget(hash)).toBeNull();
    }
  });
});
