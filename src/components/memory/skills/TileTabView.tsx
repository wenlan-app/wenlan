// SPDX-License-Identifier: AGPL-3.0-only
// A Skills or Rules tile opened as a tab, laid out as a doc page is
// (UX-SKILL-42, UX-SKILL-19): its name as the title, where it applies, what it
// says, where it came from, its actions, then its text read as Markdown.
import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  LOCAL_SKILL_SOURCE, listHeldSkills, readHeldSkill, listInstalledSkills, removeSkill, scanLocalSkills,
  type HeldSkill, type LocalSkill,
} from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { forgetRecentPlace, recordRecentPlace } from "../../../lib/recentPlaces";
import { DetailReadingFrame } from "../DetailLayout";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { skillBodyText } from "./RulesNeedYou";
import { InstalledParts, SkillTags, skillOrigin, toolNames, useInAllTools, usedNoteText, waitingReview, placed } from "./SkillsList";
import { rulesStoreReadable, storeRuleEntries, teamRuleEntries, useRulesOverview, useRulesStoreShown, useTeamRuleShare, rulePreview, sharedWithTeamText } from "./RulesStoreList";
import { targetDisplayName } from "./RulesToolsHeader";
import { REMOVED_NOTE_KEY, type RemovedNote } from "./SkillsNeedYou";
import { RULES_REVIEW_QUERY_KEY, useRulesSetup, useRulesSetupRead, useRulesSetupReview, readHealth, refreshRulesSetup } from "./useRulesSetup";
import { TileMarkdown } from "./TileMarkdown";
import { WhereChip } from "./WhereChip";
import "./findSkills.css";
import "./rulesSetup.css";

function TileFrame({ title, chips, description, origin, actions, children }: {
  readonly title: string; readonly chips?: ReactNode; readonly description?: string; readonly origin?: string;
  readonly actions?: ReactNode; readonly children: ReactNode;
}) {
  return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    <h1 className="page-detail-title">{title}</h1>
    {chips && <div className="skills-tile-tags tile-tab-chips">{chips}</div>}
    {description && <p className="skills-detail-what">{description}</p>}
    {origin && <p className="skills-detail-from">{origin}</p>}
    {actions && <div className="tile-tab-actions">{actions}</div>}
    {children}
  </DetailReadingFrame></div>;
}

/** What a tab says when its skill or rule has gone (removed, renamed): one line and the way back. */
function TileGone({ message, back, onBack }: { readonly message: string; readonly back: string; readonly onBack: () => void }) {
  return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    <p className="find-skills-muted" role="status">{message}</p>
    <button type="button" className="find-skills-link-button tile-tab-back" onClick={onBack}>{back}</button>
  </DetailReadingFrame></div>;
}

/** Remove, for every kind of skill (UX-SKILL-42): it asks first, then the tab
 *  closes and the Skills page says what went, with Undo while Wenlan holds what
 *  it took away. `tool`: a skill only that tool has, so only its folder goes. */
function RemoveSkill({ name, ask, tool, undoable, onRemoved }: {
  readonly name: string; readonly ask: string; readonly tool?: string; readonly undoable: boolean; readonly onRemoved: () => void;
}) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const remove = useMutation({
    mutationFn: () => removeSkill(name, tool),
    onSuccess: async (result) => {
      await client.cancelQueries({ queryKey: RULES_REVIEW_QUERY_KEY });
      forgetRecentPlace({ kind: "skill", id: name });
      const restoredHeld = client.getQueryData<HeldSkill[]>(HELD_SKILLS_KEY)?.find((item) => item.name === name);
      const restoredLocal = client.getQueryData<LocalSkill[]>(LOCAL_SKILLS_KEY)?.filter((item) => item.name === name && (!tool || item.tool === tool));
      // The tile leaves the list at once; the lists are read again behind it.
      client.setQueryData<HeldSkill[]>(HELD_SKILLS_KEY, (old) => old?.filter((item) => item.name !== name));
      client.setQueryData<LocalSkill[]>(LOCAL_SKILLS_KEY, (old) => old?.filter((item) => item.name !== name || (!!tool && item.tool !== tool)));
      client.setQueryData<RemovedNote[]>(REMOVED_NOTE_KEY, (old) => [...(old ?? []).filter((note) => result.undoId ? note.undoId !== result.undoId : !!note.undoId || note.name !== name || note.tool !== tool), {
        name, undoId: result.undoId, createdAt: Date.now(), kept: result.kept ?? [], ...(tool ? { tool } : {}),
        ...(result.undoId && restoredHeld ? { held: restoredHeld } : {}), ...(result.undoId && restoredLocal?.length ? { local: restoredLocal } : {}),
      }]);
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
    // What can be undone asks plainly; what cannot keeps the red button.
    if (await confirmAction(ask, { confirm: t("findSkills.remove"), cancel: t("common.cancel"), ...(undoable ? { tone: "neutral" as const } : {}) })) remove.mutate();
  };
  return <>
    <button type="button" className="find-skills-link-button" disabled={remove.isPending} onClick={() => void askRemove()}>{t("findSkills.remove")}</button>
    {remove.isError && <p role="alert" className="find-skills-note">{t("findSkills.removeFailed", { message: refusalText(remove.error, t) })}</p>}
  </>;
}

/** A skill, opened as a tab: what it says it does, where it came from, Use in
 *  all tools, the person's additions and Remove, then its text. A skill only
 *  one tool has shows what the scan knows of it, with Use in all tools and Remove. */
export function SkillTabView({ name, onBackToList, onTitle }: { readonly name: string; readonly onBackToList: () => void; readonly onTitle?: (title: string) => void }) {
  const { t, i18n } = useTranslation();
  const held = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, retry: false });
  const skill: HeldSkill | undefined = held.data?.find((item) => item.name === name);
  const rulesSetup = useRulesSetup(true);
  const rulesRead = useRulesSetupRead(true);
  const review = useRulesSetupReview(!!rulesSetup);
  const local = useQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: scanLocalSkills, retry: false });
  // A skill Wenlan does not hold, that one tool has: the scan is all that is known of it.
  // The scan also lists a held skill's own folders, so it is read as this only once Wenlan's list is in.
  const localSkill: LocalSkill | undefined = held.isSuccess && !skill ? local.data?.find((item) => item.name === name) : undefined;
  const gone = held.isSuccess && !skill && !localSkill && !local.isPending;
  const canUse = rulesRead.hasData && (!rulesSetup || rulesSetup.adopted);
  const source = canUse ? local.data?.find((item) => item.name === name && !item.tooLarge) : undefined;
  const waiting = !!waitingReview(readHealth(review) === "failed" ? undefined : review.data, name);
  const read = useQuery({ queryKey: ["held-skill", name], queryFn: () => readHeldSkill(name), retry: false, staleTime: 30_000, enabled: !!skill });
  const installedList = useQuery({ queryKey: INSTALLED_SKILLS_KEY, queryFn: listInstalledSkills, enabled: skill?.store === "registry", retry: false });
  const installed = installedList.data?.find((item) => item.name === name);
  const [used, setUsed] = useState(false);
  const use = useInAllTools(name, () => setUsed(true));
  useEffect(() => { if (skill) recordRecentPlace({ kind: "skill", id: name, title: name }); }, [skill !== undefined, name]); // eslint-disable-line react-hooks/exhaustive-deps
  const liveName = skill?.name;
  useEffect(() => { if (liveName) onTitle?.(liveName); }, [liveName]); // eslint-disable-line react-hooks/exhaustive-deps
  if (gone) return <TileGone message={t("rulesSetup.tile.skillGone")} back={t("rulesSetup.tile.backToSkills")} onBack={onBackToList} />;
  if (!skill && localSkill) {
    const tool = localSkill.tool ?? undefined;
    const tooLarge = localSkill.tooLarge === true || use.refusedForSize;
    const canShareLocal = !!source && !waiting && !use.refusedForKey && !use.refusedForSize;
    const tag = tooLarge ? (tool ? t("rulesSetup.skillList.tagTooLargeTool", { name: targetDisplayName(tool) }) : t("rulesSetup.skillList.tagTooLarge"))
      : tool ? t("rulesSetup.skillList.tagOnly", { name: targetDisplayName(tool) }) : t("rulesSetup.skillList.tagNone");
    return (
      <TileFrame title={name} chips={<span className="skills-tile-tag">{tag}</span>} description={localSkill.description ?? undefined}
        origin={t("rulesSetup.skillList.localFolder", { path: localSkill.path })} actions={<>
          {canShareLocal && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
            aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name })} onClick={() => use.mutate()}>
            {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
          {/* Any size: Wenlan sets the folder aside unchanged, and Undo moves it back. */}
          {tool && <RemoveSkill name={name} tool={tool} undoable onRemoved={onBackToList}
            ask={t("rulesSetup.skillList.removeLocal", { name, tool: targetDisplayName(tool) })} />}
          {use.refused && <p className="find-skills-note" role="alert">{t(use.refusedForKey ? "rulesSetup.skillList.useHoldsKey" : use.refusedForSize ? "rulesSetup.skillList.useTooLarge" : "rulesSetup.skillList.useFailed", { name })}</p>}
          {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
        </>}>{null}</TileFrame>
    );
  }
  if (!skill) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    {held.isError ? <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p> : <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
  </DetailReadingFrame></div>;
  const description = read.data?.description ?? skill.description;
  const more = (read.data?.files.length ?? 1) - 1;
  const canShare = !!source && !waiting && skill.store === "personal" && placed(skill).kind === "tools" && toolNames(skill).length === 1 && !use.refusedForKey && !use.refusedForSize;
  // A skill Wenlan took in is shared to every tool and can be undone; one it installed or saved asks as it always did.
  const taken = skill.store === "personal";
  const removeKnown = taken || skill.store === "saved" || installedList.isSuccess || installedList.isError;
  const ask = taken ? t("rulesSetup.skillList.removeTaken", { name })
    : installed?.source === LOCAL_SKILL_SOURCE ? t("findSkills.removeLocalConfirm", { name }) : t("findSkills.removeConfirm", { name });
  const actions = canShare || use.isError || installed || removeKnown ? <>
    {canShare && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
      aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name })} onClick={() => use.mutate()}>
      {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
    {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    {installed && <InstalledParts key={name} skill={installed} />}
    {removeKnown && <RemoveSkill key={name} name={name} ask={ask} undoable={taken} onRemoved={onBackToList} />}
  </> : undefined;
  return (
    <TileFrame title={name} chips={<SkillTags skill={skill} />} description={description ?? undefined} origin={skillOrigin(t, skill, installed)} actions={actions}>
      {used && <p className="find-skills-muted" role="status">{usedNoteText(t, i18n.resolvedLanguage, skill)}</p>}
      {read.isPending && <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
      {read.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p>}
      {read.data && <TileMarkdown text={skillBodyText(read.data.text)} name={name} />}
      {more > 0 && <p className="find-skills-muted">{t("rulesSetup.skillList.moreFiles", { count: more })}</p>}
    </TileFrame>
  );
}

/** A Rules tile that is not a page (shared rules, one tool's own rules,
 *  what is read when needed, or a rule on the team's Rules this computer
 *  hosts), opened as a tab. The team owner shares a rule, or takes one back,
 *  from here (UX-RULE-SHARE-1): the actions sit with the tab's other actions,
 *  and the page's notice shows under them, in the tab it came from only, as
 *  it does atop the Rules list. */
export function RuleTabView({ tileKey, title, onBackToList, onTitle }: { readonly tileKey: string; readonly title: string; readonly onBackToList: () => void; readonly onTitle?: (title: string) => void }) {
  const { t, i18n } = useTranslation();
  const overview = useRulesOverview(true);
  const shown = useRulesStoreShown();
  // The same condition as the Rules list: a setup read, with saved rules
  // that can be read. Until the setup is read, a team tile is still opening.
  const rulesRead = useRulesSetupRead(shown);
  const setup = useRulesSetup(shown);
  // A setup read that failed is not "gone": the tab says it could not load.
  const setupFailed = shown && !rulesRead.hasData && !rulesRead.loading;
  const storeKnown = rulesRead.hasData;
  const showStore = shown && rulesStoreReadable(setup);
  const share = useTeamRuleShare(showStore);
  const teamTile = tileKey.startsWith("team-");
  const entry = teamTile
    ? share.team ? teamRuleEntries(share.team, overview.data, t).find((item) => item.key === tileKey) : undefined
    : overview.data ? storeRuleEntries(overview.data, t, i18n.resolvedLanguage, undefined, share.team).find((item) => item.key === tileKey) : undefined;
  // A query that is off (a team's side, the example wiki) with nothing cached
  // never loads: that is "not here", not "loading".
  const gone = teamTile
    ? !shown || (storeKnown && (!showStore || (share.settled && !share.failed && !entry)))
    : (overview.isSuccess && !entry) || (overview.isPending && overview.fetchStatus === "idle");
  const failed = teamTile ? share.failed || setupFailed : overview.isError;
  const heading = entry ? rulePreview(entry.title) : title;
  const liveTitle = entry ? rulePreview(entry.title) : undefined;
  useEffect(() => { if (liveTitle) onTitle?.(liveTitle); }, [liveTitle]); // eslint-disable-line react-hooks/exhaustive-deps
  // Team tiles are not the person's own rules: Recent does not list them.
  useEffect(() => { if (entry && !teamTile) recordRecentPlace({ kind: "rule", id: tileKey, title: rulePreview(entry.title) }); }, [entry !== undefined, tileKey]); // eslint-disable-line react-hooks/exhaustive-deps
  // A rule taken off the team's Rules from here is gone at once: the notice
  // says what happened, with its Undo, above the way back.
  const notice = share.noticeIn(tileKey);
  if (gone) return <>{notice && <div className="page-detail tile-tab tile-tab-notice"><DetailReadingFrame className="page-detail-document">{notice}</DetailReadingFrame></div>}
    <TileGone message={t("rulesSetup.tile.ruleGone")} back={t("rulesSetup.tile.backToRules")} onBack={onBackToList} /></>;
  if (!entry) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    {failed ? <p className="find-skills-note" role="alert">{t("rulesSetup.store.loadFailed")}</p> : <p className="find-skills-muted" role="status">{t("rulesSetup.loadingRules")}</p>}
  </DetailReadingFrame></div>;
  const actions = share.actionsFor(entry);
  return <>
    <TileFrame title={heading} origin={sharedWithTeamText(t, i18n.resolvedLanguage, entry)} chips={<>{entry.where !== undefined && <WhereChip where={entry.where} panel />}{entry.tag && !entry.sharedIn && <span className="skills-tile-tag" data-team={entry.teamSpace !== undefined || undefined}>{entry.tag}</span>}</>}
      actions={actions.length > 0 || notice ? <>
        {actions.map((action) => <button key={action.label} type="button" className="find-skills-link-button" disabled={action.disabled} onClick={action.run}>{action.label}</button>)}
        {notice}
      </> : undefined}>
      <TileMarkdown text={entry.body} />
    </TileFrame>
    {share.dialog}
  </>;
}
