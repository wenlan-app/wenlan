// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";

/** Every list a topic shows in. */
const TOPIC_LIST_KEYS = [
  "entities", "space-entities", "constellation-entities", "constellation-relations",
  "connections-entities", "searchEntities", "knowledge-graph", "constellation-cartography",
  "pages", "searchPages", "recent-concepts", "spaces-page-counts", "sidebar-space-page-counts",
] as const;

/** Read every list a topic shows in again after a topic is changed, archived,
 *  put back or deleted, including other topics' dossiers, which can still hold
 *  an edge to it. The topic page and the graph's side panel both use this. */
export function invalidateTopicLists(queryClient: QueryClient): Promise<unknown> {
  return Promise.all([
    queryClient.invalidateQueries({ queryKey: ["entityDetail"] }),
    ...TOPIC_LIST_KEYS.map((key) => queryClient.invalidateQueries({ queryKey: [key] })),
  ]);
}
