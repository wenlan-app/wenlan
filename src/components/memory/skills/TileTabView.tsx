// SPDX-License-Identifier: AGPL-3.0-only
// A Skills or Rules tile opened as a tab, laid out as a doc page is
// (UX-SKILL-42, UX-SKILL-19): its name as the title, where it applies, what it
// says, where it came from, its actions, then its text read as Markdown.
import { useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { listHeldSkills, readHeldSkill, listInstalledSkills, scanLocalSkills, type HeldSkill } from "../../../lib/tauri";
import { recordRecentPlace } from "../../../lib/recentPlaces";
import { DetailReadingFrame } from "../DetailLayout";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { skillBodyText } from "./RulesNeedYou";
import { InstalledParts, SkillTags, skillOrigin, toolNames, useInAllTools, usedNoteText, waitingReview, placed } from "./SkillsList";
import { storeRuleEntries, useRulesOverview, rulePreview } from "./RulesStoreList";
import { useRulesSetup, useRulesSetupRead, useRulesSetupReview, readHealth } from "./useRulesSetup";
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

/** A held skill, opened as a tab: what it says it does, where it came from,
 *  Use in all tools, the person's additions and Remove (for a skill Wenlan
 *  installed or took in), then its text. */
export function SkillTabView({ name, onBackToList, onTitle }: { readonly name: string; readonly onBackToList: () => void; readonly onTitle?: (title: string) => void }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const held = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, retry: false });
  const skill: HeldSkill | undefined = held.data?.find((item) => item.name === name);
  const gone = held.isSuccess && !skill;
  const rulesSetup = useRulesSetup(true);
  const rulesRead = useRulesSetupRead(true);
  const review = useRulesSetupReview(!!rulesSetup);
  const local = useQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: scanLocalSkills, retry: false });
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
  if (!skill) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    {held.isError ? <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p> : <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
  </DetailReadingFrame></div>;
  const description = read.data?.description ?? skill.description;
  const more = (read.data?.files.length ?? 1) - 1;
  const canShare = !!source && !waiting && skill.store === "personal" && placed(skill).kind === "tools" && toolNames(skill).length === 1 && !use.refusedForKey && !use.refusedForSize;
  const actions = canShare || use.isError || installed ? <>
    {canShare && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
      aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name })} onClick={() => use.mutate()}>
      {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
    {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    {installed && <InstalledParts key={name} skill={installed} onRemoved={() => void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY })} />}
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

/** A Rules tile that is not a page (shared rules, one tool's own rules, or
 *  what is read when needed), opened as a tab. */
export function RuleTabView({ tileKey, title, onBackToList, onTitle }: { readonly tileKey: string; readonly title: string; readonly onBackToList: () => void; readonly onTitle?: (title: string) => void }) {
  const { t, i18n } = useTranslation();
  const overview = useRulesOverview(true);
  const entry = overview.data ? storeRuleEntries(overview.data, t, i18n.resolvedLanguage).find((item) => item.key === tileKey) : undefined;
  // A query that is off (a team's side, the example wiki) with nothing cached
  // never loads: that is "not here", not "loading".
  const gone = (overview.isSuccess && !entry) || (overview.isPending && overview.fetchStatus === "idle");
  const shown = entry ? rulePreview(entry.title) : title;
  const liveTitle = entry ? rulePreview(entry.title) : undefined;
  useEffect(() => { if (liveTitle) onTitle?.(liveTitle); }, [liveTitle]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (entry) recordRecentPlace({ kind: "rule", id: tileKey, title: rulePreview(entry.title) }); }, [entry !== undefined, tileKey]); // eslint-disable-line react-hooks/exhaustive-deps
  if (gone) return <TileGone message={t("rulesSetup.tile.ruleGone")} back={t("rulesSetup.tile.backToRules")} onBack={onBackToList} />;
  if (!entry) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    {overview.isError ? <p className="find-skills-note" role="alert">{t("rulesSetup.store.loadFailed")}</p> : <p className="find-skills-muted" role="status">{t("rulesSetup.loadingRules")}</p>}
  </DetailReadingFrame></div>;
  return (
    <TileFrame title={shown} chips={<>{entry.where !== undefined && <WhereChip where={entry.where} panel />}{entry.tag && <span className="skills-tile-tag">{entry.tag}</span>}</>}>
      <TileMarkdown text={entry.body} />
    </TileFrame>
  );
}
