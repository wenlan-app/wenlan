import { useTeamAccess } from "../../../web/teamAccess";
import { takeLocalWriter } from "../../onboarding/writerChoice";
import { useEffect, useState } from "react";
import { PageIcon } from "../assets/PageIcon";
import { useTranslation } from "react-i18next";
import type { WikiInventoryScope } from "./pageInventory";
import { useLibraryInventory } from "./useLibraryInventory";
import "./wikiInventoryOverview.css";
import { FirstPageMilestone } from "../../onboarding/FirstPageMilestone";
import { GettingStarted } from "../../onboarding/GettingStarted";
import { EverydayUse } from "../../onboarding/EverydayUse";
import { useGettingStartedState } from "../../onboarding/useGettingStartedState";
import AddSourceMenu from "../sources/AddSourceMenu";
import { LinkedVaultAsk } from "../sources/LinkedVaultAsk";
import { onStartIntent, peekStartIntent, takeStartIntent } from "../../onboarding/startIntent";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import type { SourceContainerLocation } from "../sources/SourceContainer";
import { NoteSuggestionsSummary } from "../sources/VaultNotes";
import { pagesWrittenSince, useWritePages, WritePagesLine } from "../askAi/WritePages";
import { NewPagesList, recentPages } from "./NewPagesList";
import { WorkingOn } from "./WorkingOn";
import { HomeSpaces } from "./HomeSpaces";
import { HomeNightLines } from "./HomeNightLines";
import { useExperiment } from "../../../lib/experiments";
import { useDaemonStartupPhase } from "../../../lib/daemonStartup";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ARCHIVED_PAGES_QUERY_KEY, EXPLICIT_BROWSE_QUERY_POLICY, isKnowledgePage, listAllArchivedPagesExplicitBrowse } from "./listAllPages";
import "./archivedNotes.css";
import { useShares } from "../sharing/sharing";
import { useScope } from "../team/scope";
import { TeamChanges, TeamWaiting } from "../team/TeamPage";
import { JoinedTeamPages, shownJoinedTeamPages, useJoinedTeamLibrary, useShownJoinedSide } from "../team/joinedLibrary";
import { SpaceRecentChanges } from "../space-detail/SpaceRecentChanges";
import { isTeamMemberMode } from "../../../web/team";
import { HomeLookView, useHomeLook } from "./HomeLook";
import { useHomeRetired } from "./homeRetired";
import { listRegisteredSources, type Page } from "../../../lib/tauri";
import { WelcomeStarts } from "../../onboarding/NotesWelcome";
import { CommandText } from "../../../web/CommandText";
import { isWebBuild } from "../../../web/runtime";
import { SkillHomeLine } from "../skills/SkillHomeLine";
import { isHowIWorkPage } from "../skills/howIWorkModel";

interface PagesOverviewProps {
  readonly inventoryScope?: WikiInventoryScope;
  readonly onBrowseAll?: () => void;
  readonly onBrowseArchived?: () => void;
  readonly onBrowseFolder?: (scope: WikiInventoryScope) => void;
  readonly onCreatePage: (space: string | null, folderPath?: string) => void;
  readonly onSelectDraft: (draftId: string, space: string | null) => void;
  readonly onSelectPage: (pageId: string) => void;
  readonly onSelectSpace: (spaceName: string) => void;
  /** Opens the list of every Space. */
  readonly onBrowseSpaces?: () => void;
  /** Opens one thing from 「正在做的事」 (UX-HOME-1). */
  readonly onOpenThing?: (thingId: string) => void;
  /** Opens the big map and plays last night there (UX-GRAPH-6). */
  readonly onReplayNight?: () => void;
  /** Getting-started destinations. The checklist renders only when both are
   *  wired, so no step ever names an action with nothing behind it. Adding a
   *  source opens its dialog in place and needs no destination. */
  readonly onConnectTool?: () => void;
  readonly onSeeExample?: () => void;
  /** Opens the paste-back import, the quick way to bring past AI chats in. */
  readonly onImportChatsQuick?: () => void;
  readonly onOpenIntelligence?: () => void;
  /** Open a vault note an AI wants to change, where Accept and Decline are. */
  readonly onOpenNoteSuggestion?: (location: SourceContainerLocation) => void;
  /** Opens a page of a team this computer joined (it lives on the team's server). */
  readonly onOpenTeamPage?: (teamId: string, pageId: string) => void;
  /** Home has no job here (UX-HOME-8): go where the person left off. */
  readonly onNoHome?: (pages: readonly Page[]) => void;
}

export function PagesOverview({
  onBrowseAll,
  onBrowseArchived,
  onCreatePage,
  onSelectPage,
  onSelectSpace,
  onBrowseSpaces,
  onOpenThing,
  onReplayNight,
  onConnectTool,
  onSeeExample,
  onImportChatsQuick,
  onOpenIntelligence,
  onOpenNoteSuggestion,
  onOpenTeamPage,
  onNoHome,
}: PagesOverviewProps) {
  const web = isWebBuild();
  const queryClient = useQueryClient();
  const { t } = useTranslation();
  const { pages, empty, ready, failed } = useLibraryInventory();
  // On a team's side home is this same home, laid out the same: that team's
  // Spaces and pages, plus what waits for you and who changed what. Getting
  // started, the night and vault questions are the person's own and stay on
  // Private.
  const scope = useScope();
  const teamAccess = useTeamAccess();
  const team = scope.team;
  // A team member's browser: every Space here is one the team shares with
  // them, so who changed what in them is shown the way a team's home shows it.
  const memberSpaces = isTeamMemberMode()
    ? [...new Set(pages.map((page) => page.space).filter((space): space is string => !!space))].sort()
    : [];
  const [showFolderCommand, setShowFolderCommand] = useState(false);
  const checklist = useGettingStartedState();
  const [adding, setAdding] = useState<false | "menu" | "folder" | "chats">(false);
  // What the user picked on the welcome screen happens here, once: the
  // folder picker, the past-chats choice, or a new page. Leaving the example
  // wiki sets one while this home may stay mounted or be replaced, so it is
  // read on arrival and whenever one is set, and a dialog's intent is only
  // let go when that dialog closes.
  const [intentSet, setIntentSet] = useState(0);
  useEffect(() => onStartIntent(() => setIntentSet((count) => count + 1)), []);
  useEffect(() => {
    const intent = peekStartIntent();
    if (intent === "empty") {
      takeStartIntent();
      onCreatePage(null);
    } else if (intent === "material") setAdding("menu");
    else if (intent) setAdding(intent);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- on arrival and when an intent is set
  }, [intentSet]);
  // "Download a local model" on the welcome screen opens the steep settings
  // once, where the model is chosen and its download pressed.
  useEffect(() => {
    if (takeLocalWriter()) onOpenIntelligence?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once, on arrival
  }, []);
  const closeAdding = () => {
    takeStartIntent();
    setAdding(false);
  };
  const writePages = useWritePages(pages);
  // "What you're working on" is an experiment: off, home leads with Spaces.
  const [thingsExperiment] = useExperiment("things");
  // What you're working on is the person's own; a team's home leads with Spaces.
  const thingsOn = thingsExperiment && !team;
  const shares = useShares();
  // "Use Search to find a page" is advice the workspace cannot honour until
  // the daemon answers; the sidebar says it is starting, so this stays quiet.
  // When it never answers, the page area says so in place of the start panel
  // (a page-sized empty state, not a banner) and points at the sidebar row,
  // which holds the one action.
  const daemonPhase = useDaemonStartupPhase();
  const daemonReady = daemonPhase === "ready";
  const gettingStarted = !team && onConnectTool && onSeeExample ? (
    <GettingStarted
      onWriteNote={() => onCreatePage(null)}
      onConnectTool={onConnectTool}
      onAddSources={() => setAdding("menu")}
      onSeeExample={onSeeExample}
      onTurnOnSteeping={onOpenIntelligence}
      writePages={writePages}
      onSelectPage={onSelectPage}
    />
  ) : null;
  const open = gettingStarted !== null && checklist.visible && !checklist.dismissed;
  // Once the three steps are done, a still-new library gets the everyday
  // sentences, once, as an overlay.
  const example = useExampleWikiActive();
  // The way back to archived pages shows only when there is one to go back to.
  const archiveEnabled = !!onBrowseArchived && !example && !team && daemonReady;
  const archived = useQuery({
    queryKey: ARCHIVED_PAGES_QUERY_KEY,
    queryFn: listAllArchivedPagesExplicitBrowse,
    ...EXPLICIT_BROWSE_QUERY_POLICY,
    enabled: archiveEnabled,
  });
  const browserWelcomeEligible = web && !team && !teamAccess.member && !isTeamMemberMode() && !example && !!onSeeExample;
  const hasArchived = !example && !team && (archived.data ?? []).some(isKnowledgePage);
  const welcomeReady = browserWelcomeEligible && daemonReady && ready && !failed && empty
    && !hasArchived && (!archiveEnabled || archived.isSuccess);
  const sources = useQuery({
    queryKey: ["registeredSources"], queryFn: listRegisteredSources, enabled: web && !team && !teamAccess.member, retry: false,
    refetchInterval: (query) => welcomeReady && query.state.status === "success" && query.state.data?.length === 0 ? 5000 : false,
  });
  const browserWelcome = welcomeReady && sources.isSuccess && sources.data.length === 0;
  const browserWelcomePending = browserWelcomeEligible && !failed && !sources.isError && !(archiveEnabled && archived.isError)
    && ((!ready && pages.length === 0) || (empty && (sources.isPending || (archiveEnabled && archived.isPending))));
  useEffect(() => {
    if (!welcomeReady || !browserWelcome) return;
    const timer = setInterval(() => {
      void queryClient.invalidateQueries({ queryKey: ["pages", "active"] });
      void queryClient.invalidateQueries({ queryKey: ["pages", "draft"] });
    }, 5000);
    return () => clearInterval(timer);
  }, [browserWelcome, welcomeReady, queryClient]);
  const everyday = !example && gettingStarted !== null && checklist.loaded && checklist.newLibrary && !checklist.visible && writePages.tool
    ? <EverydayUse tool={writePages.tool} />
    : null;
  // While the open checklist is the screen's content the panel above it shrinks
  // to its title, and the new pages sit inside its "write pages" step, so the
  // home is one card that fits the default window.
  const onboarding = open;
  const newPages = onboarding
    ? null
    : (
      <NewPagesList
        pages={pages}
        onSelectPage={onSelectPage}
        onBrowseAll={onBrowseAll}
        justWritten={new Set(writePages.run ? pagesWrittenSince(pages, writePages.run.startedAt).map((page) => page.id) : [])}
        shares={shares.data}
      />
    );
  // An AI-made HTML view of home (UX-LOOK-10), on Private home only. It
  // stands in for the Spaces and pages; the night line and anything that
  // needs the person stay where they are.
  const homeLook = useHomeLook({ supported: !web && !team && !example && !onboarding && daemonReady, pages });
  const lookShown = homeLook.shown;
  const retired = useHomeRetired();
  // A dialog the welcome screen asked for opens here first.
  const leave = retired === true && !!onNoHome && !adding && peekStartIntent() === null;
  useEffect(() => {
    if (leave) onNoHome?.(pages);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once it is known
  }, [leave]);
  const howIWorkPages = pages.filter(isHowIWorkPage);
  // With pages to list, "open a page" has nothing to add.
  const joinedSide = useShownJoinedSide();
  const joinedLibrary = useJoinedTeamLibrary({ enabled: joinedSide !== null });
  const listsTeamPages = shownJoinedTeamPages(joinedLibrary.data, joinedSide).length > 0;
  const listsPages = lookShown || listsTeamPages || (newPages !== null && recentPages(pages).length > 0);
  // Leaving, or not yet known: nothing, never a home that is about to go.
  if (onNoHome && !adding && retired !== false && peekStartIntent() === null) return null;

  return (
    <section
      className="wiki-overview wiki-reading-start mx-auto w-full max-w-[1130px] pb-16"
      data-library-empty={empty ? "true" : undefined}
      data-onboarding={onboarding ? "true" : undefined}
      data-lists-pages={listsPages ? "true" : undefined}
      data-home="true"
    >
      {/* A changed source shows on the pages that cite it, never on Home (UX-HOME-4). */}
      {onOpenNoteSuggestion && !team && !isTeamMemberMode() && <NoteSuggestionsSummary onOpen={onOpenNoteSuggestion} />}
      {/* Asks once, the day after a vault is linked, whether the AI may change its notes. */}
      {example || team || isTeamMemberMode() ? null : <LinkedVaultAsk />}
      {/* The open checklist carries the same offer as a step; one place at a time. */}
      {web || onboarding || team ? null : (
        <WritePagesLine
          state={writePages}
          pages={pages}
          onConnectTool={onConnectTool}
          onUseLocalModel={onOpenIntelligence}
        />
      )}
      {example || team ? null : <FirstPageMilestone pages={pages} onSelectPage={onSelectPage} />}
      {daemonReady && browserWelcome ? (
        <div className="wiki-browser-welcome" data-testid="browser-welcome">
          <div className="notes-welcome__content">
            <h1 className="notes-welcome__title">{t("setup.welcomeTitle")}</h1>
            <h2 className="notes-welcome__question">{t("setup.notesFirst.welcome.lead")}</h2>
            <WelcomeStarts onStart={(way) => {
              if (way === "empty") onCreatePage(null);
              else if (way === "example") onSeeExample?.();
              else if (way === "chats") setAdding("chats");
              else setShowFolderCommand(true);
            }} afterFolder={<div role="status">{showFolderCommand && <CommandText i18nKey="sourceAccess.webAddPointer" command="wenlan sources add <folder>" />}</div>} />
          </div>
        </div>
      ) : daemonReady && !browserWelcomePending && (
        <div className="wiki-reading-start-panel">
          <PageIcon className="wiki-reading-start-icon" size={32} />
          <h1>{t("pages.overview.readingStartTitle")}</h1>
          {/* A member who writes in no Space of the team has no "+" to point at; the owner writes in all of them. */}
          <p>{t(((team && !team.hosted && scope.teamWritable.length === 0) || (teamAccess.member && teamAccess.writable.length === 0)) ? "pages.overview.readingStartReadOnlyDescription" : "pages.overview.readingStartDescription")}</p>
        </div>
      )}
      {daemonPhase === "failed" && (
        <div className="wiki-reading-start-panel wiki-reading-start-panel--unavailable" data-testid="pages-unavailable">
          <PageIcon className="wiki-reading-start-icon" size={32} />
          <h1>{t("pages.overview.unavailableTitle")}</h1>
          <p>{t("pages.overview.unavailableDescription")}</p>
        </div>
      )}
      {/* The pages come first and the card (or its "show" line) follows;
          the everyday overlay floats over both. */}
      {/* What you're working on leads (UX-HOME-1); the pages edited last sit
          under it as one row of cards that scrolls sideways, so neither pushes
          the other down. */}
      <div className={`home-columns${thingsOn ? "" : " home-columns--spaces"}`}>
        {example || team || onboarding || howIWorkPages.length === 0 ? null : (
          <SkillHomeLine pages={howIWorkPages} onOpenPage={onSelectPage} />
        )}
        {/* What last night steeped spans every Space and the Wiki, so it
            opens home on its own line. "What you're working on" carries its
            own steeped line, so while it is on that line is left to it. */}
        {example || team ? null : <HomeNightLines onReplayNight={onReplayNight} steeped={!thingsOn} />}
        {/* A teammate's AI change waiting on you comes first: it needs a person. */}
        {team ? <TeamWaiting group={team} onOpenPage={onSelectPage} /> : null}
        {/* While the getting-started card is open it is the screen: nothing
            is being worked on yet, so no Spaces lead above it. */}
        <HomeLookView homeLook={homeLook} inScope={scope.inScope} onOpenPage={onSelectPage} />
        {example || onboarding || lookShown ? null : thingsOn
          ? <WorkingOn onSelectSpace={onSelectSpace} onOpenThing={onOpenThing} onReplayNight={onReplayNight} />
          : <HomeSpaces pages={pages} onSelectSpace={onSelectSpace} onBrowseSpaces={onBrowseSpaces} />}
        {lookShown ? null : newPages}
        {/* A joined team's pages live on its server, not in this library. */}
        <JoinedTeamPages variant="home" onOpenPage={onOpenTeamPage} />
        {team ? <TeamChanges group={team} onOpenPage={onSelectPage} /> : !teamAccess.teamLibrary && memberSpaces.length > 0 ? <SpaceRecentChanges space={memberSpaces} onOpenPage={onSelectPage} /> : null}
        {/* With no AI tool connected there is nothing to be working on yet:
            the pages lead, and one line says what connecting adds. Only
            while "what you're working on" is on: it is what the line names. */}
        {thingsOn && !example && !onboarding && onConnectTool && writePages.loaded && writePages.tools.length === 0 ? (
          <p className="home-connect-line">
            <span>{t("pages.overview.workingOnConnect")}</span>
            <button type="button" onClick={onConnectTool}>{t("pages.overview.workingOnConnectAction")}</button>
          </p>
        ) : null}
      </div>
      {gettingStarted}
      {everyday}
      {/* No count beside it: home counts nothing (UX-HOME-2). */}
      {onBrowseArchived && hasArchived && (
        <button className="wiki-archive-entry" type="button" onClick={onBrowseArchived}>
          {t("pages.archive.title")}
        </button>
      )}
      {adding && (!web || adding === "chats") ? <AddSourceMenu start={adding} onQuickChats={onImportChatsQuick} onClose={closeAdding} /> : null}
    </section>
  );
}
