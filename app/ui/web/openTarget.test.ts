// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { parseOpenTarget } from "./openTarget";

describe("parseOpenTarget", () => {
  it("recognizes supported destinations", () => {
    expect(parseOpenTarget("#/page/a%2Db_1.test")).toEqual({ kind: "page", pageId: "a-b_1.test" });
    expect(parseOpenTarget(`#/page/${"a".repeat(128)}`)).toEqual({ kind: "page", pageId: "a".repeat(128) });
    expect(parseOpenTarget("#/memory/a-1")).toEqual({ kind: "memory", sourceId: "a-1" });
    expect(parseOpenTarget("#/skill/hello%20world")).toEqual({ kind: "skill", name: "hello world" });
    expect(parseOpenTarget("#/rule/received-https%3A%2F%2F%E4%B8%AD")).toEqual({ kind: "rule", key: "received-https://中" });
    expect(parseOpenTarget("#/rule-change/ab12")).toEqual({ kind: "rule-change", planId: "ab12" });
    for (const kind of ["review", "search", "capture", "skills", "activity", "memories"] as const) {
      expect(parseOpenTarget(`#/${kind}`)).toEqual({ kind });
    }
  });

  it("refuses empty, malformed, unknown and unsafe destinations", () => {
    for (const hash of ["", "#", "#/unknown", "#/review/extra", "#/page/", "#/page/%", "#/page/%2F", "#/page/%C3%A9", `#/page/${"a".repeat(129)}`, "#/memory/%2F", "#/skill/", "#/rule/%", "#/rule-change/", "#/rule-change/a%20b", "#/rule/%0A", `#/skill/${"a".repeat(513)}`]) {
      expect(parseOpenTarget(hash)).toBeNull();
    }
  });
});
