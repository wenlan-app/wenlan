// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { ARCHIVED_PAGES_QUERY_KEY, EXPLICIT_BROWSE_QUERY_POLICY, isKnowledgePage, listAllArchivedPagesExplicitBrowse } from "./listAllPages";

/** Whether there is any archived page to look at. */
export function useHasArchived(enabled: boolean): boolean {
  const archived = useQuery({ queryKey: ARCHIVED_PAGES_QUERY_KEY, queryFn: listAllArchivedPagesExplicitBrowse, ...EXPLICIT_BROWSE_QUERY_POLICY, enabled });
  return enabled && (archived.data ?? []).some(isKnowledgePage);
}
