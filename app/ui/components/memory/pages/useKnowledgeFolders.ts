// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { knowledgeFoldersList, type KnowledgeFolder } from "../../../lib/tauri";

export const KNOWLEDGE_FOLDERS_QUERY_KEY = ["knowledge-folders"] as const;
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
export const compareNames = names.compare;
/** Folders A to Z as a person reads them: capitals and small letters together, 2 before 10. */
export function sortFolders<T extends { readonly folders: KnowledgeFolder[] }>(list: T): T {
  const byPath = (left: KnowledgeFolder, right: KnowledgeFolder) => {
    const a = left.path.split("/"), b = right.path.split("/");
    for (let index = 0; index < Math.min(a.length, b.length); index++) {
      const order = names.compare(a[index], b[index]);
      if (order) return order;
    }
    return a.length - b.length;
  };
  return { ...list, folders: [...list.folders].sort(byPath) };
}

export function useKnowledgeFolders({ enabled = true }: { readonly enabled?: boolean } = {}) {
  return useQuery({ queryKey: KNOWLEDGE_FOLDERS_QUERY_KEY, queryFn: () => knowledgeFoldersList(), select: sortFolders, staleTime: 30_000, retry: false, enabled });
}
