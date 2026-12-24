// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { NoteSuggestionsSummary, useAllNoteProposals, useListedNoteProposals } from "../sources/VaultNotes";
import { LINKED_VAULTS_QUERY_KEY, LinkedVaultAsk, vaultToAsk } from "../sources/LinkedVaultAsk";
import { LinkedVaultKept } from "../sources/LinkedVaultKept";
import { useWritePages, WritePagesLine } from "../askAi/WritePages";
import { HomeNightLines } from "../pages/HomeNightLines";
import { SkillHomeLine } from "../skills/SkillHomeLine";
import { isHowIWorkPage } from "../skills/howIWorkModel";
import { useLibraryInventory } from "../pages/useLibraryInventory";
import { listLinkedVaults } from "../../../lib/tauri";
import { isWebBuild } from "../../../web/runtime";
import type { SourceContainerLocation } from "../sources/SourceContainer";

/**
 * Where there is no home (UX-HOME-8), what home used to hold moves to the top
 * of Activity: last night's steep with Replay, what waits for the person (an
 * AI's suggested note edit, the linked-vault question), the line about
 * writing pages, and the "how I work" line. Each part shows nothing when it
 * has nothing to say. `waitingTitle` heads what waits, and only that.
 * `waitingOnly` is for a kept Home, which still holds the rest.
 */
export function ActivityAsks({ waitingTitle, waitingOnly, onOpenNoteSuggestion, onConnectTool, onOpenIntelligence, onOpenPage, onReplayNight }: {
  /** Private Activity's "Waiting for you", given only while something waits; suggestions then list newest first. */
  readonly waitingTitle?: string;
  readonly waitingOnly?: boolean;
  readonly onOpenNoteSuggestion?: (location: SourceContainerLocation) => void;
  readonly onConnectTool?: () => void;
  readonly onOpenIntelligence?: () => void;
  readonly onOpenPage: (pageId: string) => void;
  readonly onReplayNight?: () => void;
}) {
  const web = isWebBuild();
  const { pages } = useLibraryInventory();
  const writePages = useWritePages(pages);
  const howIWork = pages.filter(isHowIWorkPage);
  const waiting = <>
    {onOpenNoteSuggestion ? <NoteSuggestionsSummary onOpen={onOpenNoteSuggestion} newestFirst={!!waitingTitle} /> : null}
    {web ? null : <LinkedVaultAsk />}
  </>;
  const headed = waitingTitle ? (
    <section className="mem-activity-asks">
      <h2 className="mem-activity-section-title">{waitingTitle}</h2>
      {waiting}
    </section>
  ) : waiting;
  if (waitingOnly) return <div className="mem-activity-asks" data-testid="activity-asks">{headed}</div>;
  return (
    <div className="mem-activity-asks" data-testid="activity-asks">
      {headed}
      <LinkedVaultKept />
      {web ? null : (
        <WritePagesLine state={writePages} pages={pages} onConnectTool={onConnectTool} onUseLocalModel={onOpenIntelligence} />
      )}
      {howIWork.length > 0 ? <SkillHomeLine pages={howIWork} onOpenPage={onOpenPage} /> : null}
      <HomeNightLines onReplayNight={onReplayNight} />
    </div>
  );
}

/**
 * Something on Activity waits for the person, so its sidebar row says so.
 * `listedOnly` counts only the suggestions that render, for a heading above them.
 */
export function useActivityNeedsYou(enabled: boolean, listedOnly = false): boolean {
  const web = isWebBuild();
  const proposals = useAllNoteProposals(enabled && !web);
  const listed = useListedNoteProposals(enabled && listedOnly && !web);
  const vaults = useQuery({ queryKey: LINKED_VAULTS_QUERY_KEY, queryFn: () => listLinkedVaults(), retry: false, enabled: enabled && !web });
  if (!enabled) return false;
  const suggestion = !web && (listedOnly ? listed : proposals.data ?? []).length > 0;
  const vault = !web && vaultToAsk(vaults.data?.vaults ?? []) !== null;
  return suggestion || vault;
}
