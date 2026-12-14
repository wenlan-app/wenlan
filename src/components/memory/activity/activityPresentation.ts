// SPDX-License-Identifier: AGPL-3.0-only
import type { KnownActivityAssetKind } from "../../../lib/activitySentence";

/** Stable ordering for background activity rows. */
export const ACTIVITY_ASSET_ORDER: readonly KnownActivityAssetKind[] = [
  "pages",
  "memories",
  "entities",
];

/**
 * The summary popover shows Pages only: the app has no Memories or Topics
 * view anywhere else (UX-FIND-4), so those rows live on the Activity page.
 */
export const ACTIVITY_SUMMARY_ASSETS: readonly KnownActivityAssetKind[] = ["pages"];
