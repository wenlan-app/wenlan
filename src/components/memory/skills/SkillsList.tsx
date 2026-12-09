// SPDX-License-Identifier: AGPL-3.0-only
// The skills Wenlan holds, on the Skills page (UX-SKILL-42): one grid of
// tiles sorted by name, each with its name, a short description and one tag
// saying where it is, under filter chips ("All · N" and one per tool).
// Pressing a tile opens the skill in a side panel beside the grid. A skill a tool has that Wenlan
// doesn't hold yet is a tile too, with "Use in all tools".
import { useEffect, useId, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  LOCAL_SKILL_SOURCE, importLocalSkills, listInstalledSkills, readHeldSkill, removeSkill, setSkillAdditions,
  type HeldSkill, type InstalledSkill, type LocalSkill,
} from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { OPEN_RECENT_PLACE_EVENT, recordRecentPlace, takeRequestedPlace } from "../../../lib/recentPlaces";
import { isWebBuild } from "../../../web/runtime";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { targetDisplayName } from "./RulesToolsHeader";
import { matchesQuery, TileSearch } from "./TileSearch";
import { WhereChip } from "./WhereChip";
import { ToolMarks } from "./ToolMarks";
import { ALL_PLACES, inPlace, reachOf, ToolFilterChips, type WhereFilter } from "./ToolFilterChips";
import { skillBodyText } from "./RulesNeedYou";
import { focusTile, PanelMarkdown, TileDetailPanel } from "./TileDetailPanel";
import { toolList } from "./rulesSetupText";
import { dropAnswered, readHealth, refreshRulesSetup, useRulesSetupReview } from "./useRulesSetup";
import { isSkillItem } from "./RulesNeedYou";
import { TileUpdate } from "./SkillsNeedYou";
import "./findSkills.css";

/** Where a skill is listed: the tools that hold it on disk when the daemon
 *  says so, otherwise where it is kept. */
const placed = (skill: HeldSkill) => skill.placed ?? skill.scope;
/** Where a held skill applies, as its chip says: a Space's name, null for
 *  Shared (every tool), or undefined for a skill in some tools only (its tag says which). */
export function skillWhere(skill: HeldSkill): string | null | undefined {
  const where = placed(skill);
  if (skill.scope.kind === "space") return skill.scope.name;
  if (where.kind === "space") return where.name;
  return where.kind === "every" ? null : undefined;
}
/** The distinct tool names a skill is listed in. */
const toolNames = (skill: HeldSkill) => {
  const where = placed(skill);
  return where.kind === "tools" ? [...new Set(where.tools.map(targetDisplayName))] : [];
};

/** The distinct tools a skill is listed in, with their ids for the logos. */
const toolsOf = (skill: HeldSkill) => {
  const where = placed(skill);
  const seen = new Map<string, { id: string; name: string }>();
  if (where.kind === "tools") for (const id of where.tools) seen.set(targetDisplayName(id), { id, name: targetDisplayName(id) });
  return [...seen.values()];
};

export function SkillsList({ held, local = [], shareable = [], canUse = true, toolIds: knownTools = [], after, reviewEnabled = true }: {
  readonly held: readonly HeldSkill[];
  /** The skills an AI tool has that Wenlan doesn't hold yet. */
  readonly local?: readonly LocalSkill[];
  /** Held skills whose folder Wenlan can copy to the other tools: one that
   *  sits in a single tool gets "Use in all tools" too (UX-SKILL-42). */
  readonly shareable?: readonly LocalSkill[];
  /** Whether Wenlan can give such a skill to the other tools right now. */
  readonly canUse?: boolean;
  readonly toolIds?: readonly string[];
  /** The skill pages Wenlan holds as pages, listed under the held skills. */
  readonly after?: ReactNode;
  /** Whether to read the review list (only when rules setup exists). */
  readonly reviewEnabled?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const panelId = useId();
  const [open, setOpen] = useState<string | null>(null);
  const [filter, setFilter] = useState<string | null>(null);
  const [place, setPlace] = useState<WhereFilter>(ALL_PLACES);
  const [query, setQuery] = useState("");
  const [used, setUsed] = useState<readonly string[]>([]);
  const [note, setNote] = useState<import("./RulesSetupReviews").ReviewNote>();
  const review = useRulesSetupReview(reviewEnabled);
  const data = readHealth(review) === "failed" ? undefined : review.data;
  const waiting = (name: string) => data?.items.find((item) => {
    if (!isSkillItem(item)) return false;
    if (item.kind === "skill_proposal") return item.proposal.name === name;
    if (item.kind === "skill_update") return item.update.name === name;
    if (item.kind !== "tool_edit") return false;
    return item.card.files.some((file) => {
      const parts = file.replace(/\\/g, "/").split("/");
      const index = parts.findIndex((part) => /^(skills|commands?|agents?|prompts)$/.test(part));
      const candidate = parts[index + 1];
      return index >= 0 && !!candidate && candidate.replace(/\.md$/i, "") === name;
    });
  });
  // What Wenlan did by itself for a skill: a new version taken, or an edit sent to the other tools.
  const done: readonly import("./SkillsNeedYou").DoneLine[] = [...data?.updated ?? [], ...data?.sent ?? []];
  const updated = (name: string) => done.filter((line) => line.name === name).sort((a, b) => b.at - a.at)[0];
  const toolIds = new Map<string, string>();
  for (const skill of held) {
    const where = placed(skill);
    if (where.kind === "tools") for (const tool of where.tools) toolIds.set(targetDisplayName(tool), tool);
  }
  for (const skill of held) if (placed(skill).kind === "every") for (const tool of skill.delivered ?? []) toolIds.set(targetDisplayName(tool), tool);
  if (held.some((skill) => placed(skill).kind === "every")) for (const tool of knownTools) toolIds.set(targetDisplayName(tool), tool);
  for (const skill of local) if (skill.tool) toolIds.set(targetDisplayName(skill.tool), skill.tool);
  const tools = [...toolIds].sort(([a], [b]) => a.localeCompare(b));
  const entries = [
    ...held.map((skill) => ({ kind: "held" as const, skill })),
    ...local.map((skill) => ({ kind: "local" as const, skill })),
  ].sort((a, b) => a.skill.name.localeCompare(b.skill.name));
  // A skill with no tile of its own, or whose tile shows it waits for an answer, keeps its Undo here.
  const otherUpdates = done.filter((line) => !!waiting(line.name) || !held.some((skill) => skill.name === line.name));
  // A tool's chip shows the skills that tool has; an every-tool skill counts for every tool.
  const has = (tool: string) => (entry: typeof entries[number]) => {
    if (entry.kind === "local") return !!entry.skill.tool && targetDisplayName(entry.skill.tool) === tool;
    const where = placed(entry.skill);
    return where.kind === "every" || (where.kind === "tools" && toolNames(entry.skill).includes(tool));
  };
  // The search reads a skill's name and what it says it does.
  // The same answer the tile's chip gives: null for Everywhere, a Space, or undefined for no chip.
  const whereOf = (entry: typeof entries[number]) => entry.kind === "held" ? skillWhere(entry.skill) : undefined;
  // Only in some tools: a held skill in at least one tool but not all, or a local skill that names its tool.
  const someOf = (entry: typeof entries[number]) => entry.kind === "held" ? typeof skillWhere(entry.skill) !== "string" && toolNames(entry.skill).length > 0 : !!entry.skill.tool;
  const spaceNames = [...new Set(entries.flatMap((entry) => { const where = whereOf(entry); return typeof where === "string" ? [where] : []; }))].sort((a, b) => a.localeCompare(b));
  // A chosen Space that no longer has anything falls back to All, so the page is never left blank with no chip pressed.
  const shownPlace = place.kind === "space" && !spaceNames.includes(place.name) ? ALL_PLACES : place;
  // The same for a chosen tool that no longer has a chip.
  const shownFilter = filter !== null && tools.some(([name]) => name === filter) ? filter : null;
  const visible = (shownFilter ? entries.filter(has(shownFilter)) : entries)
    .filter((entry) => inPlace(shownPlace, whereOf(entry), someOf(entry)))
    .filter((entry) => matchesQuery(query, entry.skill.name, entry.skill.description));
  const usedNotes = used.flatMap((name) => {
    const skill = held.find((item) => item.name === name);
    if (!skill) return [];
    const names = toolNames(skill);
    // Without the tools' folders read back, only "in Wenlan" is known.
    const text = !skill.placed ? t("rulesSetup.skillList.usedHeld", { name })
      : skill.placed.kind === "every" ? t("rulesSetup.skillList.usedEvery", { name })
      : names.length > 1 ? t("rulesSetup.skillList.usedSome", { name, tools: toolList(i18n.resolvedLanguage, names) })
        : t("rulesSetup.skillList.usedNone", { name });
    return [<p key={name} className="find-skills-muted skills-list-used" role="status">{text}</p>];
  });
  const toggle = (name: string) => {
    if (open !== name) recordRecentPlace({ kind: "skill", id: name, title: name });
    setOpen(open === name ? null : name);
  };
  const openSkill = open ? visible.find((entry) => entry.kind === "held" && entry.skill.name === open) : undefined;
  const [scrollTo, setScrollTo] = useState<string | null>(null);
  // Once the tile is drawn, bring it to the top so what it opens shows below it.
  useEffect(() => {
    if (!scrollTo) return;
    const tile = document.querySelector(`.skills-list-tile[data-skill="${CSS.escape(scrollTo)}"]`);
    if (!tile) return;
    tile.scrollIntoView?.({ block: "start" });
    setScrollTo(null);
  });
  // Recent opens the skill it lists, here or on the next visit.
  useEffect(() => {
    const take = () => {
      const name = takeRequestedPlace("skill");
      if (!name) return;
      setFilter(null);
      setPlace(ALL_PLACES);
      setQuery("");
      setOpen(name);
      setScrollTo(name);
    };
    take();
    window.addEventListener(OPEN_RECENT_PLACE_EVENT, take);
    return () => window.removeEventListener(OPEN_RECENT_PLACE_EVENT, take);
  }, []);
  return (
    <><section className="skills-list" aria-label={t("sidebar.skills")}>
      {usedNotes}
      {note && <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p>}
      <TileSearch value={query} onChange={(value) => { setQuery(value); setOpen(null); }} label={t("rulesSetup.skillList.search")} />
      <ToolFilterChips all={entries.length} active={shownFilter} onChange={(value) => { setFilter(value); setOpen(null); }} label={t("rulesSetup.where.placeLabel")} toolsLabel={t("rulesSetup.skillList.filterLabel")}
        everywhere={entries.filter((entry) => whereOf(entry) === null).length} some={entries.filter(someOf).length} place={shownPlace} onPlace={(value) => { setPlace(value); setOpen(null); }}
        spaces={spaceNames.map((name) => ({ name, count: entries.filter((entry) => whereOf(entry) === name).length }))}
        tools={tools.map(([name, id]) => ({ name, id, count: entries.filter(has(name)).length }))} />
      <div className="skills-list-split"><div className="skills-list-main">
      <ul className="skills-list-tiles" data-place={shownPlace.kind}>
        {visible.map((entry) => entry.kind === "held"
          ? <SkillItem key={`held-${entry.skill.name}`} skill={entry.skill} open={open === entry.skill.name} panelId={panelId} onToggle={() => toggle(entry.skill.name)} waiting={waiting(entry.skill.name)} updated={updated(entry.skill.name)} onNote={setNote}
            source={canUse ? shareable.find((skill) => skill.name === entry.skill.name && !skill.tooLarge) : undefined} onUsed={() => setUsed((names) => [...names, entry.skill.name])} />
          : <LocalSkillItem key={`local-${entry.skill.name}-${entry.skill.tool ?? ""}`} skill={entry.skill} waiting={waiting(entry.skill.name)} canUse={canUse} onUsed={() => setUsed((names) => [...names, entry.skill.name])} />)}
      </ul></div>
      {openSkill?.kind === "held" && <SkillPanel id={panelId} skill={openSkill.skill} waiting={!!waiting(openSkill.skill.name)}
        source={canUse ? shareable.find((skill) => skill.name === openSkill.skill.name && !skill.tooLarge) : undefined}
        onUsed={() => setUsed((names) => [...names, openSkill.skill.name])}
        onClose={() => { setOpen(null); focusTile(`.skills-list-tile[data-skill="${CSS.escape(openSkill.skill.name)}"]`); }} />}
      </div>
      {visible.length === 0 && entries.length > 0 && <p className="skills-list-none" role="status">{query.trim() ? t("rulesSetup.skillList.searchNone", { query: query.trim() }) : t("rulesSetup.where.none")}</p>}
      {after}
    </section>
      {!shownFilter && shownPlace.kind === "all" && !query.trim() && otherUpdates.length > 0 && <ul className="skills-list-tiles skills-other-updates" aria-label={t("rulesSetup.skillList.otherUpdates")}>
        {otherUpdates.map((line) => <li key={line.id} className="skills-list-tile">
          <div className="skills-tile-content"><span className="skills-tile-title">{line.name}</span></div>
          <TileUpdate line={line} onNote={setNote} />
        </li>)}
      </ul>}
    </>
  );
}

function SkillItem({ skill, open, panelId, onToggle, waiting, updated, onNote, source, onUsed }: {
  readonly skill: HeldSkill; readonly open: boolean; readonly panelId: string; readonly onToggle: () => void;
  /** The skill's own folder in its one tool, when Wenlan can copy it to the rest. */
  readonly source?: LocalSkill; readonly onUsed: () => void;
  readonly waiting?: import("../../../lib/tauri").RulesReviewItem; readonly updated?: import("./SkillsNeedYou").DoneLine;
  readonly onNote: (note: import("./RulesSetupReviews").ReviewNote) => void;
}) {
  const { t } = useTranslation();
  const detailId = useId();
  const where = placed(skill);
  const names = toolNames(skill);
  // One tool has it and the others could: offer the same press a new skill gets.
  const use = useInAllTools(skill.name, onUsed);
  // Only for a skill brought in from the tools: one saved for a single tool is not shared from here.
  // A refusal for size or a key is final; any other can be tried again (after a sync, say).
  const canShare = !!source && !waiting && skill.store === "personal" && where.kind === "tools" && names.length === 1 && !use.refusedForKey && !use.refusedForSize;
  // Wenlan's own sentence on why the skill stays, when it gave one.
  const stays = use.refused && /stays where it is: /u.test(use.refused[1]) ? use.refused[1] : undefined;
  return (
    <li className="skills-list-tile" data-skill={skill.name} data-open={open || undefined} data-reach={reachOf(skillWhere(skill), names.length > 0)}>
      <button type="button" className="skills-tile-button" aria-expanded={open} aria-controls={open ? panelId : undefined}
        aria-label={t("rulesSetup.skillList.open", { name: skill.name })} aria-describedby={`${skill.description ? `${detailId}-description ` : ""}${detailId}-tag`} onClick={onToggle}>
        <span className="skills-tile-title" title={skill.name}>{skill.name}</span>
        {skill.description && <span id={`${detailId}-description`} className="skills-tile-description" title={skill.description}>{skill.description}</span>}
        <span id={`${detailId}-tag`} className="skills-tile-tags"><SkillTags skill={skill} tile /></span>
      </button>
      {canShare && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
        aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name: skill.name })} onClick={() => use.mutate()}>
        {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
      {waiting ? <TileWaiting name={skill.name} item={waiting} /> : updated && <TileUpdate line={updated} onNote={onNote} />}
      {stays ? <p className="find-skills-note" role="alert">{stays}</p> : use.refused && <p className="find-skills-note" role="alert">{t(use.refusedForKey ? "rulesSetup.skillList.useHoldsKey" : use.refusedForSize ? "rulesSetup.skillList.useTooLarge" : "rulesSetup.skillList.useFailed", { name: skill.name })}</p>}
      {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    </li>
  );
}

/** Where a held skill applies: the chip says it, the tag says which tools hold it when not all do. */
function SkillTags({ skill, tile = false }: { readonly skill: HeldSkill; readonly tile?: boolean }) {
  const { t, i18n } = useTranslation();
  const where = placed(skill);
  const names = toolNames(skill);
  const applies = skillWhere(skill);
  const tag = where.kind === "every" || where.kind === "space" ? null
    : names.length === 1 ? t("rulesSetup.skillList.tagOnly", { name: names[0] })
    : names.length === 2 ? toolList(i18n.resolvedLanguage, names)
    // More than two names would wrap the tag: say how many, and name them on hover.
    : names.length > 2 ? t("rulesSetup.skillList.tagSome", { count: names.length })
    : t("rulesSetup.skillList.tagNone");
  // A tile shows the tools' logos; the opened panel says it in words.
  if (tile && where.kind === "tools" && names.length > 0) return <>{typeof applies === "string" && <WhereChip where={applies} />}<ToolMarks tools={toolsOf(skill)} /></>;
  return <>{applies !== undefined && <WhereChip where={applies} panel={!tile} />}{tag && <span className="skills-tile-tag" title={names.length > 2 ? toolList(i18n.resolvedLanguage, names) : undefined}>{tag}</span>}</>;
}

/** A skill one AI tool has that Wenlan doesn't hold yet: it stays where it
 *  is, and one press gives it to every tool. */
function TileWaiting({ name, item }: { readonly name: string; readonly item: import("../../../lib/tauri").RulesReviewItem }) {
  const { t } = useTranslation();
  return <button type="button" className="skills-tile-state skills-tile-attention" aria-label={t("rulesSetup.skillList.needsAnswerNamed", { name })} onClick={() => window.dispatchEvent(new CustomEvent("wenlan:open-review-row", { detail: item.kind === "skill_update" ? "updates" : `item:${item.id}` }))}>{t("rulesSetup.skillList.needsAnswer")}</button>;
}

/** The press "Use in all tools" for one skill a tool has: Wenlan copies it to
 *  the other tools, then the lists are read again. */
function useInAllTools(skillName: string, onUsed: () => void) {
  const client = useQueryClient();
  const use = useMutation({
    mutationFn: () => importLocalSkills([skillName]),
    onSuccess: async (outcome) => {
      if (!outcome.imported.length) return;
      onUsed();
      // The skill's "New skill" question, if one was waiting, is answered by
      // the press: it leaves at once, before anything rereads what it would do.
      await dropAnswered(client, (item) => item.kind === "skill_proposal" && item.proposal.name === skillName);
      void refreshRulesSetup(client);
      void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY });
      void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY });
    },
    // Also after a refusal: the folder may be gone since the scan.
    onSettled: () => void client.invalidateQueries({ queryKey: LOCAL_SKILLS_KEY }),
  });
  const refused = use.data?.failed.find(([name]) => name === skillName);
  // A skill too large never goes in, so the press is not offered for it.
  const refusedForSize = refused !== undefined && /(is too large to take in|is too long to show in full|exceeds the size limit|has too many files)/u.test(refused[1]);
  // Nor does one that holds a key.
  const refusedForKey = refused !== undefined && /looks like a key/u.test(refused[1]);
  return { mutate: use.mutate, isPending: use.isPending, isError: use.isError, error: use.error, refused, refusedForSize, refusedForKey };
}

function LocalSkillItem({ skill, canUse, onUsed, waiting }: { readonly skill: LocalSkill; readonly canUse: boolean; readonly onUsed: () => void; readonly waiting?: import("../../../lib/tauri").RulesReviewItem }) {
  const { t } = useTranslation();
  const use = useInAllTools(skill.name, onUsed);
  const { refused, refusedForSize, refusedForKey } = use;
  const tooLarge = skill.tooLarge === true || refusedForSize;
  return (
    <li className="skills-list-tile skills-tile-local" data-skill={skill.name} data-local data-reach={reachOf(undefined, !!skill.tool)}>
      <div className="skills-tile-content">
        <span className="skills-tile-title" title={skill.name}>{skill.name}</span>
        {skill.description && <span className="skills-tile-description" title={skill.description}>{skill.description}</span>}
        <span className="skills-tile-tags">{!tooLarge && skill.tool ? <ToolMarks tools={[{ id: skill.tool, name: targetDisplayName(skill.tool) }]} /> : <span className="skills-tile-tag">{tooLarge ? (skill.tool ? t("rulesSetup.skillList.tagTooLargeTool", { name: targetDisplayName(skill.tool) }) : t("rulesSetup.skillList.tagTooLarge")) : t("rulesSetup.skillList.tagNone")}</span>}</span>
        {canUse && !tooLarge && !refusedForKey && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
          aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name: skill.name })} onClick={() => use.mutate()}>
          {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
      </div>
      {waiting && <TileWaiting name={skill.name} item={waiting} />}
      {refused && <p className="find-skills-note" role="alert">{t(refusedForKey ? "rulesSetup.skillList.useHoldsKey" : refusedForSize ? "rulesSetup.skillList.useTooLarge" : "rulesSetup.skillList.useFailed", { name: skill.name })}</p>}
      {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    </li>
  );
}

/** Where a held skill came from, in a few plain words. */
function skillOrigin(t: TFunction, skill: HeldSkill, installed: InstalledSkill | undefined): string {
  if (skill.store === "personal") return t("rulesSetup.skillList.fromTools");
  if (skill.store === "saved") return t("rulesSetup.skillList.fromSaved");
  if (installed?.source === LOCAL_SKILL_SOURCE) return t("rulesSetup.skillList.fromComputer");
  return installed ? t("rulesSetup.skillList.fromSource", { source: installed.source }) : t("rulesSetup.skillList.fromInstalled");
}

/** A held skill opened in the side panel: what it says it does, where it came
 *  from, Use in all tools, the person's additions and Remove (for a skill
 *  Wenlan installed or took in, which Wenlan can remove), then its text. */
function SkillPanel({ id, skill, source, waiting, onUsed, onClose }: {
  readonly id: string; readonly skill: HeldSkill; readonly source?: LocalSkill; readonly waiting: boolean;
  readonly onUsed: () => void; readonly onClose: () => void;
}) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const read = useQuery({ queryKey: ["held-skill", skill.name], queryFn: () => readHeldSkill(skill.name), retry: false, staleTime: 30_000 });
  const installedList = useQuery({ queryKey: INSTALLED_SKILLS_KEY, queryFn: listInstalledSkills, enabled: skill.store === "registry", retry: false });
  const installed = installedList.data?.find((item) => item.name === skill.name);
  const description = read.data?.description ?? skill.description;
  const more = (read.data?.files.length ?? 1) - 1;
  const use = useInAllTools(skill.name, onUsed);
  const names = toolNames(skill);
  const canShare = !!source && !waiting && skill.store === "personal" && placed(skill).kind === "tools" && names.length === 1 && !use.refusedForKey && !use.refusedForSize;
  const actions = <>
    {canShare && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
      aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name: skill.name })} onClick={() => use.mutate()}>
      {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
    {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    {installed && <InstalledParts key={skill.name} skill={installed} onRemoved={() => void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY })} />}
  </>;
  return (
    <TileDetailPanel id={id} name={skill.name} chips={<SkillTags skill={skill} />} description={description ?? undefined} origin={skillOrigin(t, skill, installed)}
      actions={canShare || use.isError || installed ? actions : undefined} onClose={onClose}>
      {read.isPending && <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
      {read.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p>}
      {read.data && <PanelMarkdown text={skillBodyText(read.data.text)} name={skill.name} />}
      {more > 0 && <p className="find-skills-muted">{t("rulesSetup.skillList.moreFiles", { count: more })}</p>}
    </TileDetailPanel>
  );
}

/** The person's additions and Remove, for a skill Wenlan installed or took in. */
function InstalledParts({ skill, onRemoved }: { readonly skill: InstalledSkill; readonly onRemoved: () => void }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [text, setText] = useState(skill.additions);
  const [saved, setSaved] = useState(false);
  const save = useMutation({
    mutationFn: () => setSkillAdditions(skill.name, text),
    onSuccess: () => { setSaved(true); void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY }); void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY }); },
  });
  const remove = useMutation({
    mutationFn: () => removeSkill(skill.name),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY });
      void client.invalidateQueries({ queryKey: LOCAL_SKILLS_KEY });
      onRemoved();
    },
  });
  const local = skill.source === LOCAL_SKILL_SOURCE;
  const askRemove = async () => {
    const question = local ? t("findSkills.removeLocalConfirm", { name: skill.name }) : t("findSkills.removeConfirm", { name: skill.name });
    if (await confirmAction(question, { confirm: t("findSkills.remove"), cancel: t("common.cancel") })) remove.mutate();
  };
  return (
    <>
      {/* The browser has nowhere to save additions: it shows them and offers no box. */}
      {isWebBuild() ? skill.additions.trim() !== "" && (
        <div className="find-skills-additions">
          <span>{t("findSkills.additions")}</span>
          <p className="find-skills-muted find-skills-additions-text">{skill.additions}</p>
        </div>
      ) : (
        <>
          <label className="find-skills-additions">
            <span>{t("findSkills.additions")}</span>
            <span className="find-skills-muted">{t("findSkills.additionsHint")}</span>
            <textarea value={text} rows={3} onChange={(event) => { setText(event.target.value); setSaved(false); }} />
          </label>
          <div className="find-skills-installed-actions">
            <button type="button" disabled={save.isPending || text === skill.additions} onClick={() => save.mutate()}>{t("findSkills.save")}</button>
            {saved && <span role="status" className="find-skills-muted">{t("findSkills.saved")}</span>}
          </div>
        </>
      )}
      <div className="find-skills-installed-actions">
        <button type="button" className="find-skills-link-button" disabled={remove.isPending} onClick={() => void askRemove()}>{t("findSkills.remove")}</button>
      </div>
      {remove.isError && <p role="alert" className="find-skills-note">{t("findSkills.removeFailed", { message: refusalText(remove.error, t) })}</p>}
    </>
  );
}
