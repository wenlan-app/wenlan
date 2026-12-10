// SPDX-License-Identifier: AGPL-3.0-only
import { isResearchDisputePayload } from "../../lib/disputeApi";
import { reviewApproveBlocked } from "./ReviewDialog";
import type { ReviewItem } from "./useReviewQueue";

/**
 * The refinement kinds that are the person's decisions. Mirrors the daemon's
 * `is_review_decision` (crates/wenlan-types/src/responses.rs), the one
 * filter behind the queue; reviewDisposition.test.ts pins the two lists.
 * Everything else the daemon finds is found, not applied: Activity lists it.
 * The Source repair review a pending repair is bound to is the one extra row
 * the daemon queue lists, so the person can finish an interrupted repair.
 */
export const REVIEW_DECISION_ACTIONS: readonly string[] = [
  "detect_contradiction",
  "relation_conflict",
  "page_merge",
  "page_keep_or_archive",
  "source_classification",
  "research_dispute",
];

/** Whether an item can receive a real decision through the existing dialog. */
export function isActionableReviewItem(item: ReviewItem): boolean {
  if (item.id.startsWith("example:")) return false;
  if (item.kind === "capture" || item.kind === "page_candidate" || item.kind === "topic") {
    return false;
  }
  // Disputes have their own decision controls; generic approval stays blocked.
  if (item.kind === "refinement" && item.action === "research_dispute") {
    return !!item.id.trim() && isResearchDisputePayload(item.payload);
  }
  // Repair proposals use their dedicated SourceRepairReview choice flow. The
  // daemon action tag must match before this item can enter that flow.
  if (item.kind === "refinement" && item.action === "lint_repair_review") {
    return item.payload?.action === "lint_repair_review";
  }
  // Not a decision (duplicate merges, new terms, related finds): never asked.
  if (item.kind === "refinement" && !REVIEW_DECISION_ACTIONS.includes(item.action)) {
    return false;
  }
  return !reviewApproveBlocked(item);
}
