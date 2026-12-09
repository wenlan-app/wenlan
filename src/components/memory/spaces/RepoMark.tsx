// SPDX-License-Identifier: AGPL-3.0-only
// The small mark on a Space that is tied to a code repository. Such a Space
// is the same kind of Space as any other; the mark only says its pages and
// rules belong to that repository's work.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { getRepoWiki, type RepoWikiBinding } from "../../../lib/tauri";
import { isTeamMemberMode } from "../../../web/team";
import "./repoMark.css";

/** The key the Space page's repository button reads under, so one read serves both. */
export const repoWikiKey = (space: string) => ["repo-wiki", space] as const;

/** The repository's short name: "owner/name" from its remote, else its folder's name. */
export function repoName(binding: Pick<RepoWikiBinding, "repo_root" | "remote_url">): string {
  const remote = /[/:]([^/:]+\/[^/]+?)(?:\.git)?\/?$/u.exec(binding.remote_url?.trim() ?? "")?.[1];
  return remote ?? binding.repo_root.replace(/[\\/]+$/u, "").split(/[\\/]/u).pop() ?? binding.repo_root;
}

/** The repository a Space is tied to, by its short name; null when it has none or it is not known yet. */
export function useSpaceRepo(space: string): string | null {
  const example = useExampleWikiActive();
  const binding = useQuery({
    queryKey: repoWikiKey(space),
    queryFn: async () => (await getRepoWiki(space)) ?? null,
    enabled: !example && !isTeamMemberMode() && space.trim() !== "",
    retry: false,
    staleTime: 30_000,
  });
  return binding.data ? repoName(binding.data) : null;
}

/** The mark itself; nothing for a Space with no repository. With `named`, the repository's name follows it. */
export function RepoMark({ space, named = false }: { readonly space: string; readonly named?: boolean }) {
  const { t } = useTranslation();
  const repo = useSpaceRepo(space);
  if (!repo) return null;
  const label = t("spaces.repoMark", { repo });
  return (
    <span className="repo-mark" title={label} data-repo={repo}>
      <svg aria-label={named ? undefined : label} aria-hidden={named || undefined} role={named ? undefined : "img"} viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <circle cx="4" cy="3.5" r="1.75" /><circle cx="4" cy="12.5" r="1.75" /><circle cx="12" cy="5.5" r="1.75" />
        <path d="M4 5.25v5.5M12 7.25c0 2.5-4 1.5-8 3.5" />
      </svg>
      {named && <span>{repo}</span>}
    </span>
  );
}
