// SPDX-License-Identifier: AGPL-3.0-only
import { isResearchDisputePayload } from "../../lib/disputeApi";
import { reviewApproveBlocked } from "./ReviewDialog";
import type { ReviewItem } from "./useReviewQueue";

/** Kinds that are listed on Activity as found, not applied, never in Review. */
export function isHousekeepingAction(action: string): boolean {
  return action === "entity_merge" || action === "vocab_promote" || action === "lint_repair_review";
}

/** Whether an item can receive a real decision through the existing dialog. */
export function isActionableReviewItem(item: ReviewItem): boolean {
  if (item.id.startsWith("example:")) return false;
  if (item.kind === "capture" || item.kind === "page_candidate" || item.kind === "topic") {
    return false;
  }
  // Housekeeping Wenlan found (fuzzy duplicate merges, new terms, source
  // repair) is no decision and has no safe Undo, so it is not applied. The
  // daemon queue leaves it out; Activity lists it as found, not applied.
  if (item.kind === "refinement" && isHousekeepingAction(item.action)) return false;
  // Disputes have their own decision controls; generic approval stays blocked.
  if (item.kind === "refinement" && item.action === "research_dispute") {
    return !!item.id.trim() && isResearchDisputePayload(item.payload);
  }
  return !reviewApproveBlocked(item);
}
