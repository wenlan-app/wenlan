// SPDX-License-Identifier: AGPL-3.0-only
import { useShares } from "../sharing/sharing";

/** The Spaces this computer hosts for a team: deleting one ends the team's
 *  access to it, which the delete question says. */
export function useHostedSpaceNames(): ReadonlySet<string> {
  const shares = useShares();
  return new Set((shares.data ?? []).filter((share) => share.kind === "space" && share.hosted).map((share) => share.target));
}
