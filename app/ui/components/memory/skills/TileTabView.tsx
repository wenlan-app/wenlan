// SPDX-License-Identifier: AGPL-3.0-only
// A Skills or Rules tile opened as a tab, laid out as a doc page is
// (UX-SKILL-42, UX-SKILL-19): its name as the title, where it applies, what it
// says, where it came from, its actions, then its text read as Markdown.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  LOCAL_SKILL_SOURCE, listHeldSkills, readHeldSkill, listInstalledSkills, previewSkillRemoval, removeSkill, scanLocalSkills,
  type HeldSkill, type LocalSkill, type SkillRemovePreview, type TeamRuleLock,
} from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { forgetRecentPlace, recordRecentPlace } from "../../../lib/recentPlaces";
import { DetailReadingFrame } from "../DetailLayout";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { skillBodyText } from "./RulesNeedYou";
import { AutoShareNotice, InstalledParts, KeepOnlyAction, localSkillsByName, localSkillTag, SkillTags, skillOrigin, skillSetByText, toolNames, useInAllTools, usedNoteText, waitingReview, placed } from "./SkillsList";
import { lockedLine, offerKey, offerRuleEntries, offersTouching, offerTouchLine, ReceivedStateLines, receivedRuleEntries, receivedUpdated, rulesStoreReadable, storeRuleEntries, teamRuleEntries, useReceivedTeamRules, receivedTeamUnreachable, useRulesOverview, useRulesStoreShown, useShownTeamRules, useTeamRulesSide, useTeamRuleShare, rulePreview, ruleLayerText, ruleSetByText, sharedWithTeamText } from "./RulesStoreList";
import { LockCoveredText, teamLockLine, useTeamRuleLocks } from "./TeamRuleLocks";
import { useOfferDecision } from "./TeamOfferTab";
import { ReceivedEverywhereSwitch } from "./ReceivedEverywhereSwitch";
import { targetDisplayName } from "./RulesToolsHeader";
import { REMOVED_NOTE_KEY, type RemovedNote } from "./SkillsNeedYou";
import { RULES_REVIEW_QUERY_KEY, useRulesSetup, useRulesSetupRead, useRulesSetupReview, readHealth, refreshRulesSetup } from "./useRulesSetup";
import { TileMarkdown } from "./TileMarkdown";
import { SkillProposalDetails } from "./RulesSetupReviews";
import { isTeamSkillTile, TeamSkillTabView, useTeamSkillShare } from "./TeamSkills";
import { WhereChip } from "./WhereChip";
import "./findSkills.css";
import "./rulesSetup.css";

function TileFrame({ title, chips, description, origin, notes, actions, children }: {
  readonly title: string; readonly chips?: ReactNode; readonly description?: string; readonly origin?: string | readonly (string | undefined)[]; readonly notes?: ReactNode;
  readonly actions?: ReactNode; readonly children: ReactNode;
}) {
  return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    <h1 className="page-detail-title">{title}</h1>
    {chips && <div className="skills-tile-tags tile-tab-chips">{chips}</div>}
    {description && <p className="skills-detail-what">{description}</p>}
    {(typeof origin === "string" ? [origin] : origin ?? []).filter(Boolean).map((line) => <p key={line} className="skills-detail-from">{line}</p>)}
    {notes}
    {actions && <div className="tile-tab-actions">{actions}</div>}
    {children}
  </DetailReadingFrame></div>;
}

/** What a tab says when its skill or rule has gone (removed, renamed): one line and the way back. */
function TileGone({ message, back, onBack, alert }: { readonly message: string; readonly back: string; readonly onBack: () => void; readonly alert?: boolean }) {
  return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    <p className="find-skills-muted" role={alert ? "alert" : "status"}>{message}</p>
    <button type="button" className="find-skills-link-button tile-tab-back" onClick={onBack}>{back}</button>
  </DetailReadingFrame></div>;
}

function isSharedSkillsFolder(path: string, name: string): boolean {
  const parts = path.replaceAll("\\", "/").split("/").filter(Boolean);
  const end = parts.length - 1;
  return parts[end] === name && parts[end - 1] === "skills" && parts[end - 2] === ".agents";
}

/** Remove, for every kind of skill (UX-SKILL-42): it asks first, then the tab
 *  closes and the Skills page says what went, with Undo while Wenlan holds what
 *  it took away. `tool`: a skill only that tool has, so only its folder goes. */
interface SkillRemovalPlan {
  readonly ask: string;
  readonly undoable: boolean;
  readonly preserveHeld: boolean;
  readonly preview?: SkillRemovePreview;
}

function RemoveSkill({ name, tool, getPlan, onRemoved }: {
  readonly name: string; readonly tool?: string; readonly getPlan: () => Promise<SkillRemovalPlan>; readonly onRemoved: () => void;
}) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [checking, setChecking] = useState(false);
  const [previewError, setPreviewError] = useState<string>();
  const remove = useMutation({
    mutationFn: (request: { shared: boolean; expectedFolders?: string[]; preserveHeld: boolean }) => removeSkill(name, tool, request.shared, request.expectedFolders),
    onSuccess: async (result, request) => {
      await client.cancelQueries({ queryKey: RULES_REVIEW_QUERY_KEY });
      if (!request.preserveHeld) forgetRecentPlace({ kind: "skill", id: name });
      const restoredHeld = client.getQueryData<HeldSkill[]>(HELD_SKILLS_KEY)?.find((item) => item.name === name);
      const restoredLocal = client.getQueryData<LocalSkill[]>(LOCAL_SKILLS_KEY)?.filter((item) => item.name === name && (!tool || item.tool === tool));
      // The tile leaves the list at once; the lists are read again behind it.
      if (!request.preserveHeld) {
        client.setQueryData<HeldSkill[]>(HELD_SKILLS_KEY, (old) => old?.filter((item) => item.name !== name));
        client.setQueryData<LocalSkill[]>(LOCAL_SKILLS_KEY, (old) => old?.filter((item) => item.name !== name || (!!tool && item.tool !== tool)));
        client.setQueryData<RemovedNote[]>(REMOVED_NOTE_KEY, (old) => [...(old ?? []).filter((note) => result.undoId ? note.undoId !== result.undoId : !!note.undoId || note.name !== name || note.tool !== tool), {
          name, undoId: result.undoId, createdAt: Date.now(), kept: result.kept ?? [], folders: result.folders ?? [], ...(tool ? { tool } : {}),
          ...(result.undoId && restoredHeld ? { held: restoredHeld } : {}), ...(result.undoId && restoredLocal?.length ? { local: restoredLocal } : {}),
        }]);
      }
      if (result.undoId) client.setQueryData<import("../../../lib/tauri").RulesReviewList>(RULES_REVIEW_QUERY_KEY, (old) => old && ({
        ...old,
        removed: [...(old.removed ?? []).filter((line) => line.id !== result.undoId), {
          id: result.undoId!, name, tools: tool ? [targetDisplayName(tool)] : [], at: Math.floor(Date.now() / 1000),
        }],
      }));
      void refreshRulesSetup(client, true, true);
      void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY });
      onRemoved();
    },
  });
  const askRemove = async () => {
    setChecking(true);
    setPreviewError(undefined);
    try {
      const plan = await getPlan();
      const preview = plan.preview ?? { folders: [], shared: false };
      const sharedPath = preview.shared ? preview.folders.find((path) => isSharedSkillsFolder(path, name)) : undefined;
      if (preview.shared && !sharedPath) throw new Error(t("rulesSetup.skillList.removePreviewIncomplete"));
      const otherFolders = preview.folders.filter((path) => path !== sharedPath);
      const confirmation = preview.shared
        ? `${plan.ask}\n\n${t("rulesSetup.skillList.removeSharedEffect", { path: sharedPath })}${otherFolders.length ? ` ${t("rulesSetup.skillList.removeSharedAlso", { folders: otherFolders.join(", ") })}` : ""}`
        : `${plan.ask}${preview.folders.length ? `\n\n${preview.folders.join("\n")}` : ""}`;
      if (await confirmAction(confirmation, { confirm: t("findSkills.remove"), cancel: t("common.cancel"), ...(plan.undoable ? { tone: "neutral" as const } : {}) })) {
        remove.mutate({ shared: preview.shared, ...(plan.preview ? { expectedFolders: preview.folders } : {}), preserveHeld: plan.preserveHeld });
      }
    } catch (error) {
      const message = refusalText(error, t);
      // A refusal already says what to do next; it is not "couldn't check".
      setPreviewError(
        /skills_need_/.test(error instanceof Error ? error.message : String(error))
          ? message
          : t("rulesSetup.skillList.removePreviewFailed", { message }),
      );
    } finally {
      setChecking(false);
    }
  };
  return <>
    <button type="button" className="find-skills-link-button" disabled={remove.isPending || checking} onClick={() => void askRemove()}>{t("findSkills.remove")}</button>
    {previewError && <p role="alert" className="find-skills-note">{previewError}</p>}
    {remove.isError && <p role="alert" className="find-skills-note">{t("findSkills.removeFailed", { message: refusalText(remove.error, t) })}</p>}
  </>;
}

/** A skill, opened as a tab: what it says it does, where it came from, Use in
 *  all tools, the person's additions and Remove, then its text. A skill only
 *  one tool has shows what the scan knows of it, with Use in all tools and Remove. */
export function SkillTabView(props: { readonly name: string; readonly onBackToList: () => void; readonly onGone?: () => void; readonly onTitle?: (title: string) => void }) {
  // A team's skill (UX-SKILL-SHARE-3): read only, or one the owner no longer holds.
  if (isTeamSkillTile(props.name)) return <TeamSkillTabView tileKey={props.name} onBackToList={props.onBackToList} onTitle={props.onTitle} onGone={props.onGone}
    frame={({ title, chips, description, notes, actions, children }) => <TileFrame title={title} chips={chips} description={description} notes={notes} actions={actions}>{children}</TileFrame>} />;
  return <OwnSkillTabView {...props} />;
}

/** Why a skill's text does not show: one too long says so, and which file to
 *  open (UX-SKILL-42). The folder ends the daemon's reason, which the browser
 *  gets as JSON. */
function readRefusalText(t: TFunction, error: unknown): string {
  const reason = refusalText(error, t);
  if (!reason.includes("held_skill_file_too_long")) return t("rulesSetup.skillList.readFailed");
  const folder = / in (~\/.+)\.(?:"\})?\s*$/u.exec(reason)?.[1];
  return folder ? t("rulesSetup.skillList.readTooLongAt", { path: folder }) : t("rulesSetup.skillList.readTooLong");
}

function OwnSkillTabView({ name, onBackToList, onTitle, onGone }: { readonly name: string; readonly onBackToList: () => void; readonly onGone?: () => void; readonly onTitle?: (title: string) => void }) {
  const { t, i18n } = useTranslation();
  const held = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, retry: false });
  const skill: HeldSkill | undefined = held.data?.find((item) => item.name === name);
  const rulesSetup = useRulesSetup(true);
  const rulesRead = useRulesSetupRead(true);
  const review = useRulesSetupReview(!!rulesSetup);
  const local = useQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: scanLocalSkills, retry: false });
  // A skill Wenlan does not hold, that one tool has: the scan is all that is known of it.
  // The scan also lists a held skill's own folders, so it is read as this only once Wenlan's list is in.
  // Two tools can have the same skill: the tile names every tool with a copy.
  const localSkill = held.isSuccess && !skill ? localSkillsByName((local.data ?? []).filter((item) => item.name === name))[0] : undefined;
  const gone = held.isSuccess && !skill && !localSkill && local.isSuccess;
  const seen = useRef(false);
  if ((skill || localSkill) && !held.isFetching && !local.isFetching) seen.current = true;
  useEffect(() => { if (gone && !held.isFetching && !local.isFetching && !seen.current) onGone?.(); }, [gone, held.isFetching, local.isFetching, onGone]);
  const canUse = rulesRead.hasData && (!rulesSetup || rulesSetup.adopted);
  const source = canUse ? local.data?.find((item) => item.name === name && !item.tooLarge) : undefined;
  const waiting = !!waitingReview(readHealth(review) === "failed" ? undefined : review.data, name);
  const read = useQuery({ queryKey: ["held-skill", name], queryFn: () => readHeldSkill(name), retry: false, staleTime: 30_000, enabled: !!skill });
  const installedList = useQuery({ queryKey: INSTALLED_SKILLS_KEY, queryFn: listInstalledSkills, enabled: skill?.store === "registry" || skill?.store === "personal" || skill?.store === "saved", retry: false });
  const installed = installedList.data?.find((item) => item.name === name);
  // A copy the person removed by hand from some tools: the reason and Use in all tools win over an older share's notice.
  const leftOut = !!skill?.leftOut?.length && skill.store === "personal";
  const autoShared = leftOut ? undefined : held.data?.autoShared?.find((receipt) => receipt.name === name);
  const [used, setUsed] = useState<{ readonly reached?: readonly string[] } | false>(false);
  const [showAside, setShowAside] = useState(false);
  const use = useInAllTools(name, (reached) => setUsed({ reached }), !!skill?.onlyToolId || leftOut);
  // On the computer that hosts a team: share it with the team, update the team's copy, or stop (UX-SKILL-SHARE-3).
  const team = useTeamSkillShare(name, true);
  useEffect(() => { if (skill) recordRecentPlace({ kind: "skill", id: name, title: name }); }, [skill !== undefined, name]); // eslint-disable-line react-hooks/exhaustive-deps
  const liveName = skill?.name;
  useEffect(() => { if (liveName) onTitle?.(liveName); }, [liveName]); // eslint-disable-line react-hooks/exhaustive-deps
  if (gone) return <TileGone message={t("rulesSetup.tile.skillGone")} back={t("rulesSetup.tile.backToSkills")} onBack={onBackToList} />;
  if (!skill && localSkill) {
    const tool = localSkill.tool ?? undefined;
    const tooLarge = localSkill.tooLarge === true || use.refusedForSize;
    const canShareLocal = !!source && !waiting && !use.refusedForKey && !use.refusedForSize;
    const tag = localSkillTag(t, i18n.resolvedLanguage, localSkill, tooLarge);
    return (
      <TileFrame title={name} chips={<span className="skills-tile-tag">{tag}</span>} description={localSkill.description ?? undefined}
        origin={t("rulesSetup.skillList.localFolder", { path: localSkill.path })} actions={<>
          {canShareLocal && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
            aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name })} onClick={() => use.mutate()}>
            {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
          {/* Any size: Wenlan sets the folder aside unchanged, and Undo moves it back. */}
          {tool && <RemoveSkill name={name} tool={tool} onRemoved={onBackToList} getPlan={async () => ({
            ask: t("rulesSetup.skillList.removeLocal", { name, tool: targetDisplayName(tool) }), undoable: true, preserveHeld: false,
            preview: await previewSkillRemoval(name, tool),
          })} />}
          {use.refused && <p className="find-skills-note" role="alert">{t(use.refusedForKey ? "rulesSetup.skillList.useHoldsKey" : use.refusedForSize ? "rulesSetup.skillList.useTooLarge" : "rulesSetup.skillList.useFailed", { name })}</p>}
          {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
        </>}>{null}</TileFrame>
    );
  }
  if (!skill) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    {held.isError || (held.isSuccess && local.isError) ? <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p> : <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
  </DetailReadingFrame></div>;
  const description = read.data?.description ?? skill.description;
  const more = (read.data?.files.length ?? 1) - 1;
  const managedByWenlan = skill.setBy?.kind === "wenlan" || skill.store === "builtin";
  const canShare = !skill.oldCopy && !managedByWenlan && !waiting && !use.refusedForKey && !use.refusedForSize && (leftOut || ((!!source || !!skill.onlyToolId) && skill.store === "personal" && placed(skill).kind === "tools" && toolNames(skill).length === 1));
  const names = toolNames(skill);
  const canKeepOnly = !skill.oldCopy && !managedByWenlan && !leftOut && skill.store === "personal" && skill.shared === false && placed(skill).kind === "tools" && names.length === 1 && !autoShared;
  // A skill Wenlan took in is shared to every tool and can be undone; one it installed or saved asks as it always did.
  const personal = skill.store === "personal";
  const taken = personal && !installed;
  const removeKnown = taken || skill.store === "saved" || installedList.isSuccess || installedList.isError;
  const actions = canShare || use.isError || installed || removeKnown || canKeepOnly || team.actions ? <>
    {canShare && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
      aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name })} onClick={() => use.mutate()}>
      {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
    {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    {canKeepOnly && <KeepOnlyAction name={name} tool={skill.onlyTool ?? names[0]} alreadyKept={!!skill.onlyToolId} />}
    {installed && <InstalledParts key={`additions:${name}`} skill={installed} />}
    {removeKnown && <RemoveSkill key={`remove:${name}`} name={name} onRemoved={onBackToList} getPlan={async () => {
      let rows = installedList.data;
      if (personal && !installedList.isSuccess) {
        let result = await installedList.refetch();
        if (!result.data) result = await installedList.refetch();
        if (!result.data) throw new Error(t("rulesSetup.skillList.removeManagedCheckFailed"));
        rows = result.data;
      } else if (!installedList.isSuccess && !installedList.isError) {
        rows = (await installedList.refetch()).data;
      }
      const managedCopy = rows?.find((item) => item.name === name);
      const personalOnly = personal && !managedCopy;
      const preserveHeld = personal && !!managedCopy;
      return {
        ask: personalOnly ? t("rulesSetup.skillList.removeTaken", { name })
          : managedCopy?.source === LOCAL_SKILL_SOURCE ? t("findSkills.removeLocalConfirm", { name }) : t("findSkills.removeConfirm", { name }),
        undoable: personalOnly,
        preserveHeld,
        ...(personalOnly ? { preview: await previewSkillRemoval(name) } : {}),
      };
    }} />}
    {team.actions}
    {team.notice}
  </> : undefined;
  return (<>
    <TileFrame title={name} chips={<><SkillTags skill={skill} hideOnly={!!(canKeepOnly && skill.onlyToolId)} />{team.chip && <span className="skills-tile-tag" data-team>{team.chip}</span>}</>}
      description={description ?? undefined} origin={skill.oldCopy ? undefined : skillSetByText(t, i18n.resolvedLanguage, skill) ?? skillOrigin(t, skill, installed)} notes={team.notes} actions={actions}>
      {used && <p className="find-skills-muted" role="status">{usedNoteText(t, i18n.resolvedLanguage, skill, used ? used.reached : undefined)}</p>}
      {skill.oldCopy ? <p className="find-skills-muted" role="note">{t("rulesSetup.skillList.oldCopyTab")}</p> : <>
        {skill.store === "builtin" && <p className="find-skills-muted" role="note">{t("rulesSetup.skillList.builtinTab")}</p>}
        {!skill.shared && skill.reason && !autoShared && !(canKeepOnly && skill.onlyToolId) && <p className="find-skills-muted" role="note">{skill.reason}</p>}
      </>}
      {!skill.oldCopy && <AutoShareNotice name={name} onlyTool={skill.onlyTool} receipt={autoShared} pending={waiting} />}
      {read.isPending && <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
      {read.isError && <p className="find-skills-note" role="alert">{readRefusalText(t, read.error)}</p>}
      {read.data?.set_aside && <div>
        <p className="skills-detail-from">{t("rulesSetup.skillList.setAside", { count: read.data.set_aside.count, date: new Date(read.data.set_aside.at * 1000).toLocaleDateString(i18n.resolvedLanguage, { year: "numeric", month: "short", day: "numeric" }) })}{" "}
        {read.data.set_aside.newest && <button type="button" className="rules-need-link" aria-expanded={showAside} onClick={() => setShowAside(!showAside)}>{t(showAside ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</button>}</p>
        {showAside && read.data.set_aside.newest && <SkillProposalDetails proposal={read.data.set_aside.newest} inRow hypothetical />}
      </div>}
      {read.data && <TileMarkdown text={skillBodyText(read.data.text)} name={name} />}
      {more > 0 && <p className="find-skills-muted">{t("rulesSetup.skillList.moreFiles", { count: more })}</p>}
    </TileFrame>
    {team.dialog}
  </>);
}

/** A Rules tile that is not a page (shared rules, one tool's own rules,
 *  what is read when needed, or a rule on the team's Rules this computer
 *  hosts), opened as a tab. The team owner shares a rule, or takes one back,
 *  from here (UX-RULE-SHARE-1): the actions sit with the tab's other actions,
 *  and the page's notice shows under them, in the tab it came from only, as
 *  it does atop the Rules list. */
export function RuleTabView({ tileKey, title, onBackToList, onTitle, onOpenTile, onGone }: { readonly tileKey: string; readonly title: string; readonly onBackToList: () => void; readonly onGone?: () => void; readonly onTitle?: (title: string) => void;
  /** Opens another Rules tile as its tab: a team rule's tab opens the offer that changes it. */
  readonly onOpenTile?: (key: string, title: string) => void }) {
  const { t, i18n } = useTranslation();
  const teamTile = tileKey.startsWith("team-");
  // A team rule this computer received (a teammate's computer): read only.
  const receivedTile = tileKey.startsWith("received-");
  // A change a teammate offers to the team's Rules this computer hosts (UX-RULE-SHARE-4).
  const offerTile = tileKey.startsWith("offer-");
  // On a team's side only that team's rules open, and they wait for no setup.
  const side = useTeamRulesSide();
  const onTeamSide = side !== null && (teamTile || receivedTile || offerTile);
  const overview = useRulesOverview(true, onTeamSide && side.hosted);
  const shown = useRulesStoreShown();
  // The same condition as the Rules list: a setup read, with saved rules
  // that can be read. Until the setup is read, a team tile is still opening.
  const rulesRead = useRulesSetupRead(shown);
  const setup = useRulesSetup(shown);
  // A setup read that failed is not "gone": the tab says it could not load.
  const setupFailed = shown && !rulesRead.hasData && !rulesRead.loading;
  const storeKnown = rulesRead.hasData;
  const showStore = onTeamSide || (shown && rulesStoreReadable(setup));
  const share = useTeamRuleShare(showStore);
  const teamRules = useShownTeamRules(showStore, side);
  // Lock and Unlock on a team rule (UX-RULE-SHARE-8): the owner's, or an admin's.
  // Each says only what was done last: one clears the other's notice.
  const locks = useTeamRuleLocks(showStore, share.clearNotice);
  // What the owner's answer did: said in the tab, also once the offer has left the list.
  const [decided, setDecided] = useState<string | null>(null);
  const receivedRead = useReceivedTeamRules(showStore);
  const received = teamRules.received;
  const entry = offerTile
    ? teamRules.offers ? offerRuleEntries(teamRules.team, teamRules.offers, t, i18n.resolvedLanguage).find((item) => item.key === tileKey) : undefined
    : receivedTile
    ? received ? receivedRuleEntries(received, t).find((item) => item.key === tileKey) : undefined
    : teamTile
    ? teamRules.team ? teamRuleEntries(teamRules.team, overview.data, t).find((item) => item.key === tileKey) : undefined
    : overview.data ? storeRuleEntries(overview.data, t, i18n.resolvedLanguage, undefined, share.team).find((item) => item.key === tileKey) : undefined;
  // A query that is off (a team's side, the example wiki) with nothing cached
  // never loads: that is "not here", not "loading".
  const offer = useOfferDecision(entry?.offer, setDecided);
  const ownTile = !offerTile && !receivedTile && !teamTile;
  // The hosted team's Rules decide how the person's shared rules split into tiles, so those wait for them.
  const teamDecides = !ownTile || tileKey.startsWith("shared-");
  const settled = !(shown || onTeamSide) || !teamDecides || ((storeKnown || onTeamSide) && (!showStore || (offerTile ? share.offersSettled : receivedTile ? receivedRead.settled : share.settled)));
  // What decides whether the tile exists could not be read: that is "could not load", never "gone".
  const storeUnreadable = shown && teamDecides && storeKnown && !!setup && !showStore;
  const unread = (shown || onTeamSide) && teamDecides && (setupFailed || storeUnreadable || (offerTile ? share.offersFailed || share.offersUnread
    : receivedTile ? receivedRead.failed || receivedTeamUnreachable(received, tileKey, "received-", "-")
    : share.failed || share.unread));
  const failed = !entry && (ownTile ? overview.isError || (overview.isSuccess && unread) : unread);
  const gone = !entry && !failed && settled && (!ownTile || overview.isSuccess || (overview.isPending && overview.fetchStatus === "idle"));
  const seen = useRef(false);
  if (entry && !overview.isFetching) seen.current = true;
  useEffect(() => { if (gone && !overview.isFetching && !seen.current) onGone?.(); }, [gone, overview.isFetching, onGone]);
  const heading = entry ? rulePreview(entry.title) : title;
  const liveTitle = entry ? rulePreview(entry.title) : undefined;
  useEffect(() => { if (liveTitle) onTitle?.(liveTitle); }, [liveTitle]); // eslint-disable-line react-hooks/exhaustive-deps
  // Team tiles are not the person's own rules: Recent does not list them.
  useEffect(() => { if (entry && !teamTile && !receivedTile && !offerTile) recordRecentPlace({ kind: "rule", id: tileKey, title: rulePreview(entry.title) }); }, [entry !== undefined, tileKey]); // eslint-disable-line react-hooks/exhaustive-deps
  // A rule taken off the team's Rules from here is gone at once: the notice
  // says what happened, with its Undo, above the way back.
  const notice = share.noticeIn(tileKey) ?? locks.noticeIn(tileKey);
  // An answered offer leaves the list: the tab says what the answer did, with the way back.
  if (!entry && decided) return <TileGone message={decided} back={t("rulesSetup.tile.backToRules")} onBack={onBackToList} />;
  if (gone) return <>{notice && <div className="page-detail tile-tab tile-tab-notice"><DetailReadingFrame className="page-detail-document">{notice}</DetailReadingFrame></div>}
    <TileGone message={t("rulesSetup.tile.ruleGone")} back={t("rulesSetup.tile.backToRules")} onBack={onBackToList} /></>;
  if (failed) return <TileGone message={t(storeUnreadable ? "rulesSetup.tile.ruleUnreadable" : "rulesSetup.store.loadFailed")} back={t("rulesSetup.tile.backToRules")} onBack={onBackToList} alert />;
  if (!entry) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    <p className="find-skills-muted" role="status">{t("rulesSetup.loadingRules")}</p>
  </DetailReadingFrame></div>;
  if (entry.received) {
    // The team's own rule: no edit, share or delete here. An Everywhere
    // rule's tab holds the one switch for that team's Everywhere rules.
    // "Last updated" shows here, in the tab, not on the tile.
    // A locked rule says who locked it, why and when, and that it stays on
    // and wins; it has no control to remove it (UX-RULE-SHARE-9).
    const { team, everywhere, updatedAt, lock, lockInactive } = entry.received;
    const updated = receivedUpdated(t, i18n.resolvedLanguage, updatedAt);
    const lineOf = (of: TeamRuleLock) => lockedLine(t, i18n.resolvedLanguage, team.team?.trim() || t("rulesSetup.store.teamReceived.theTeam"), of, everywhere, !!received?.tool_sync_off);
    const locked = lock ? <p className="rules-received-line">{lineOf(lock)}</p>
      : lockInactive ? <p className="rules-received-line">{t("rulesSetup.store.teamLock.inactive")}</p> : null;
    // The team's owner or an admin locks or unlocks it from here too.
    const lockActions = locks.actionsFor(entry);
    const cannotLock = locks.cannotLockLine(entry);
    return <>
      <TileFrame title={heading} notes={<>{received && <ReceivedStateLines received={received} teams={new Set([team.url])} />}{locked}{cannotLock && <p className="rules-received-line">{cannotLock}</p>}</>}
        chips={<><span className="skills-tile-tag" data-team>{entry.tag}</span>{[...entry.moreTags ?? [], ...updated ? [updated] : []].map((tag) => <span key={tag} className="skills-tile-tag">{tag}</span>)}</>}
        actions={everywhere || lockActions.length > 0 || notice ? <>
          {everywhere && <ReceivedEverywhereSwitch team={team} received={receivedRead.received} />}
          {lockActions.map((action) => <button key={action.label} type="button" className="find-skills-link-button" disabled={action.disabled} onClick={action.run}>{action.label}</button>)}
          {notice}
        </> : undefined}>
        {/* Under a lock: everything the lock covers, as the Lock question showed it. */}
        <LockCoveredText body={entry.body} covered={lock ? entry.lockText : undefined} />
      </TileFrame>
      {locks.dialog}
    </>;
  }
  if (entry.offer && offer) {
    return <TileFrame title={heading} notes={offer.notes}
      chips={<><span className="skills-tile-tag" data-team>{entry.tag}</span>{entry.moreTags?.map((tag) => <span key={tag} className="skills-tile-tag">{tag}</span>)}</>}
      actions={<>{offer.actions}{decided && <div className="rules-share-notice"><p role="status">{decided}</p></div>}</>}>
      {offer.body}
    </TileFrame>;
  }
  const actions = [
    ...share.actionsFor(entry).map((action) => ({ ...action, run: () => { locks.clearNotice(); action.run(); } })),
    ...locks.actionsFor(entry, share.team),
  ];
  const teamName = share.team?.team.trim() || t("rulesSetup.store.teamReceived.theTeam");
  // A locked team rule says who locked it, why and what that does (UX-RULE-SHARE-8);
  // a lock that does not hold says that, and what to fix.
  const cannotLock = locks.cannotLockLine(entry, share.team);
  const lockLine = entry.teamLockCopies ? <>
    <p className="rules-received-line">{t("rulesSetup.store.teamLock.twice")}</p>
    {!entry.teamLock && <p className="rules-received-line">{t("rulesSetup.store.teamLock.inactive")}</p>}
  </>
    : cannotLock ? <p className="rules-received-line">{cannotLock}</p>
    : entry.teamLock ? <p className="rules-received-line">{teamLockLine(t, i18n.resolvedLanguage, teamName, entry.teamLock)}</p>
    : entry.teamLockInactive ? <p className="rules-received-line">{t("rulesSetup.store.teamLock.inactive")}</p> : null;
  const locksUnreadable = entry.teamSpace !== undefined && share.team?.locks_unreadable
    ? <p className="rules-received-line">{t("rulesSetup.store.teamLock.listUnreadable")}</p> : null;
  // Each open offer that changes this team rule: one line that opens its tab.
  const touching = offersTouching(share.offers, entry, share.team);
  const offerLines = touching.length > 0 ? <>{touching.map((item) => {
    const line = offerTouchLine(t, item);
    const target = offerRuleEntries(share.team, [item], t, i18n.resolvedLanguage)[0];
    return onOpenTile
      ? <p key={item.id} className="rules-received-line"><button type="button" className="rules-need-link rules-offer-open" onClick={() => onOpenTile(offerKey(item), rulePreview(target.title))}>{line}</button></p>
      : <p key={item.id} className="rules-received-line">{line}</p>;
  })}</> : undefined;
  return <>
    <TileFrame title={heading} notes={offerLines || lockLine || locksUnreadable ? <>{lockLine}{locksUnreadable}{offerLines}</> : undefined} origin={[[ruleLayerText(t, entry), ruleSetByText(t, i18n.resolvedLanguage, entry.origin)].filter(Boolean).join(" · "), sharedWithTeamText(t, i18n.resolvedLanguage, entry)]} chips={<>{entry.where !== undefined && <WhereChip where={entry.where} panel />}{entry.tag && !entry.sharedIn && <span className="skills-tile-tag" data-team={entry.teamSpace !== undefined || undefined}>{entry.tag}</span>}{entry.teamSpace !== undefined && entry.moreTags?.map((tag) => <span key={tag} className="skills-tile-tag">{tag}</span>)}</>}
      actions={actions.length > 0 || notice ? <>
        {actions.map((action) => <button key={action.label} type="button" className="find-skills-link-button" disabled={action.disabled} onClick={action.run}>{action.label}</button>)}
        {notice}
      </> : undefined}>
      {/* Under a lock: everything the lock covers, as the Lock question showed it. */}
      <LockCoveredText body={entry.body} covered={entry.teamLock ? entry.lockText : undefined} />
    </TileFrame>
    {share.dialog}
    {locks.dialog}
  </>;
}
