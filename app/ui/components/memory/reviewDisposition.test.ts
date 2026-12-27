// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { ReviewItem } from "./useReviewQueue";
import { REVIEW_DECISION_ACTIONS, isActionableReviewItem } from "./reviewDisposition";
import { reviewApproveBlocked, reviewDismissBlocked } from "./ReviewDialog";

const revision: ReviewItem = {
  kind: "revision",
  id: "memory-1",
  targetSourceId: "memory-1",
  targetKind: "memory",
  revisionSourceId: "revision-1",
  content: "Updated content",
  agent: null,
  timestampMs: null,
};

describe("isActionableReviewItem", () => {
  it("accepts decision items only when the existing dialog contract allows approval", () => {
    expect(isActionableReviewItem(revision)).toBe(true);
    expect(isActionableReviewItem({ ...revision, targetSourceId: " " })).toBe(false);
    expect(isActionableReviewItem({ ...revision, id: "example:memory-1" })).toBe(false);
  });

  it("admits only valid scoped research disputes to their dedicated decision flow", () => {
    const digest = "a".repeat(64);
    const item: ReviewItem = {
      kind: "refinement", id: "dispute-1", action: "research_dispute", sourceIds: ["paper-a", "paper-b"], confidence: 0, timestampMs: null,
      payload: { action: "research_dispute", space: "Research", payload_digest: digest, dispute: {
        space_id: "space-1", kind: "incomparable_conditions", conditions: "Different methods", reason: "Compare findings", evidence: [
          { source: "file", source_id: "paper-a", source_digest: digest, quote: "First finding" },
          { source: "file", source_id: "paper-b", source_digest: digest, quote: "Second finding" },
        ],
      } },
    };
    expect(isActionableReviewItem(item)).toBe(true);
    expect(reviewApproveBlocked(item)).toBe(true);
    expect(reviewDismissBlocked(item)).toBe(true);
    expect(isActionableReviewItem({ ...item, id: "  " })).toBe(false);
    if (item.payload?.action !== "research_dispute") throw new Error("fixture must be a dispute");
    expect(isActionableReviewItem({ ...item, payload: { ...item.payload, space: " " } })).toBe(false);
    expect(isActionableReviewItem({ ...item, payload: null })).toBe(false);
  });

  it("keeps captures and background discovery outside the decision queue", () => {
    expect(isActionableReviewItem({
      kind: "capture", id: "capture-1", title: "A note", snippet: null, timestampMs: null,
    })).toBe(false);
    expect(isActionableReviewItem({
      kind: "page_candidate", id: "page-1", title: "New page", cluster: {} as never, timestampMs: null,
    })).toBe(false);
    expect(isActionableReviewItem({
      kind: "topic", id: "topic-1", label: "Topic", count: 2, timestampMs: null,
    })).toBe(false);
  });

  it("admits the Source repair review a pending repair is bound to", () => {
    const repair: ReviewItem = {
      kind: "refinement", id: "repair-1", action: "lint_repair_review", sourceIds: ["memory-1"],
      payload: {
        action: "lint_repair_review", check_id: "check-1", occurrence_digest: "occurrence",
        owner_binding_digest: "owner", issue: "Review this source", choices: ["Keep", "Remove"],
        suggested_research_queries: [],
      },
      confidence: 1, timestampMs: null,
    };
    expect(isActionableReviewItem(repair)).toBe(true);
    expect(isActionableReviewItem({ ...repair, payload: null })).toBe(false);
  });

  it("never admits found-not-applied kinds, even with a valid payload", () => {
    const merge: ReviewItem = {
      kind: "refinement", id: "m-1", action: "entity_merge", sourceIds: ["e-new", "e-old"],
      payload: { action: "entity_merge", new_id: "e-new", existing_id: "e-old", similarity: 0.9 } as never,
      confidence: 0.9, timestampMs: null,
    };
    expect(reviewApproveBlocked(merge)).toBe(false);
    expect(isActionableReviewItem(merge)).toBe(false);
    for (const action of ["vocab_promote", "suggest_entity", "dedup_merge", "cross_space_discovery"] as const) {
      expect(isActionableReviewItem({ ...merge, action, payload: null })).toBe(false);
    }
  });

  it("keeps its decision kinds equal to the daemon's is_review_decision list", () => {
    const source = readFileSync(
      join(__dirname, "../../../../crates/wenlan-types/src/responses.rs"), "utf8");
    const body = /fn is_review_decision\(action: &str\) -> bool \{\s*matches!\(([^)]*)\)/u.exec(source)?.[1];
    if (!body) throw new Error("is_review_decision not found in responses.rs");
    const rust = [...body.matchAll(/"([a-z_]+)"/gu)].map(match => match[1]).sort();
    expect(rust.length).toBeGreaterThan(0);
    expect([...REVIEW_DECISION_ACTIONS].sort()).toEqual(rust);
  });

  it("leaves stale page refreshes actionable and rejects unsupported proposals", () => {
    expect(isActionableReviewItem({
      kind: "stale_page", id: "page-1", title: "Page", summary: null, sourcesUpdated: 1, timestampMs: null,
    })).toBe(true);
    expect(isActionableReviewItem({
      kind: "refinement",
      id: "cross-space",
      action: "cross_space_discovery",
      sourceIds: ["memory-1"],
      payload: { action: "cross_space_discovery", memory_count: 1, spaces: ["Other"] },
      confidence: 0.8,
      timestampMs: null,
    })).toBe(false);
  });
});
