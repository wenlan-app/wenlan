// SPDX-License-Identifier: AGPL-3.0-only
// The skills Wenlan holds, on the Skills page (UX-SKILL-42): one grid of
// tiles sorted by name, each with its name, a short description and one tag
// saying where it is, under filter chips ("All · N" and one per tool).
// Pressing a tile opens the skill as a tab, the way a doc opens (SkillTabView).
// A skill a tool has that Wenlan doesn't hold yet is a tile too, with "Use in all tools".
import { useId, useState, type ReactNode } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  LOCAL_SKILL_SOURCE, importLocalSkills, shareSkillAcrossTools, undoSkillShare, dismissSkillShare, setSkillAdditions,
  type HeldSkill, type InstalledSkill, type LocalSkill,
} from "../../../lib/tauri";
import { isWebBuild } from "../../../web/runtime";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { targetDisplayName } from "./RulesToolsHeader";
import { BundledSkills, bundledCount, DirectoryMark, directoryName } from "./PluginSkillList";
import { matchesQuery, TileSearch } from "./TileSearch";
import { WhereChip } from "./WhereChip";
import { ToolMarks } from "./ToolMarks";
import { ALL_PLACES, inPlace, reachOf, ToolFilterChips } from "./ToolFilterChips";
import { useTileListState } from "./tileListMemory";
import { toolList } from "./rulesSetupText";
import { dropAnswered, readHealth, refreshRulesSetup, useRulesSetupReview } from "./useRulesSetup";
import { isSkillItem } from "./RulesNeedYou";
import { RefusedSkillLines, TeamSkillTile, teamSkillChip, teamSkillMatches, type TeamSkillEntry } from "./TeamSkills";
import { ReceivedStateLines } from "./RulesStoreList";
import type { TeamRulesReceived, TeamSkillsSharedRow } from "../../../lib/tauri";
import { FROM_LIBRARY, knownSaver, reviewItemTitle } from "./RulesSetupReviews";
import { TileRemoved, TileUpdate, useRemovedNote } from "./SkillsNeedYou";
import { hasUpdatedLine, SkillUpdatedLine } from "./SkillUpdatedLine";
import "./findSkills.css";

/** A skill the AI tools have that Wenlan doesn't hold yet, once by name:
 *  `tools` is every tool with a copy, `tooLargeIn` those whose copy is too large.
 *  `tool` stays the first one found, `tooLarge` is true if any copy is. */
export interface LocalSkillByName extends LocalSkill {
  readonly tools: readonly string[];
  readonly tooLargeIn: readonly string[];
}

/** Each name once, with every tool that has a copy: two tools can have the same skill. */
export function localSkillsByName(skills: readonly LocalSkill[]): LocalSkillByName[] {
  const byName = new Map<string, LocalSkillByName>();
  for (const skill of skills) {
    const seen = byName.get(skill.name);
    const tool = skill.tool ?? undefined;
    if (!seen) {
      byName.set(skill.name, { ...skill, tools: tool ? [tool] : [], tooLargeIn: tool && skill.tooLarge ? [tool] : [] });
      continue;
    }
    byName.set(skill.name, {
      ...seen,
      tool: seen.tool ?? tool ?? null,
      description: seen.description ?? skill.description,
      tooLarge: seen.tooLarge === true || skill.tooLarge === true,
      tools: tool && !seen.tools.includes(tool) ? [...seen.tools, tool] : seen.tools,
      tooLargeIn: tool && skill.tooLarge && !seen.tooLargeIn.includes(tool) ? [...seen.tooLargeIn, tool] : seen.tooLargeIn,
    });
  }
  return [...byName.values()];
}

/** The tag of a skill Wenlan doesn't hold: which tools have it, and which copy is too large. */
export function localSkillTag(t: TFunction, language: string | undefined, skill: LocalSkillByName, tooLarge: boolean): string {
  const names = skill.tools.map(targetDisplayName);
  const large = skill.tooLargeIn.map(targetDisplayName);
  if (tooLarge) {
    if (names.length > 1 && large.length) return t("rulesSetup.skillList.tagTooLargeIn", { names: toolList(language, names), large: toolList(language, large) });
    return names.length ? t("rulesSetup.skillList.tagTooLargeTool", { name: toolList(language, names) }) : t("rulesSetup.skillList.tagTooLarge");
  }
  if (names.length > 1) return t("rulesSetup.where.onlyIn", { tools: toolList(language, names) });
  return names.length ? t("rulesSetup.skillList.tagOnly", { name: names[0] }) : t("rulesSetup.skillList.tagNone");
}

/** The skill names a waiting answer is about: a new skill, a new version of it, or the skills a tool's edit touched. */
export function reviewItemSkillNames(item: import("../../../lib/tauri").RulesReviewItem): string[] {
  if (!isSkillItem(item)) return [];
  if (item.kind === "skill_proposal") return [item.proposal.name];
  if (item.kind === "skill_update") return [item.update.name];
  if (item.kind !== "tool_edit") return [];
  return item.card.files.flatMap((file) => {
    const parts = file.replace(/\\/g, "/").split("/");
    const index = parts.findIndex((part) => /^(skills|commands?|agents?|prompts)$/.test(part));
    const candidate = parts[index + 1];
    return index >= 0 && candidate ? [candidate.replace(/\.md$/i, "")] : [];
  });
}

/** The answer still waiting for a skill: a new skill, a new version of it, or an edit a tool made to its folder. */
export function waitingReview(data: { readonly items: readonly import("../../../lib/tauri").RulesReviewItem[] } | undefined, name: string) {
  return data?.items.find((item) => reviewItemSkillNames(item).includes(name));
}

/** Whether the search keeps a card that needs the person: by the card's title,
 *  and by the same name and description a skill's tile is searched by, so a
 *  tile the search keeps never loses the card its "Needs your answer" opens. */
export function reviewItemMatches(query: string, title: string, item: import("../../../lib/tauri").RulesReviewItem, describe: (name: string) => string | null | undefined): boolean {
  const names = reviewItemSkillNames(item);
  if (matchesQuery(query, title, ...names)) return true;
  return names.some((name) => matchesQuery(query, name, describe(name)));
}

/** What a press of "Use in all tools" did, in words. */
export function usedNoteText(t: TFunction, language: string | undefined, skill: HeldSkill, reached?: readonly string[]): string {
  // A share names the tools it reached, read back from their folders: that
  // beats the list read before the press.
  if (reached?.length) return t("rulesSetup.skillList.usedSome", { name: skill.name, tools: toolList(language, [...reached]) });
  const names = toolNames(skill);
  // Without the tools' folders read back, only "in Wenlan" is known.
  return !skill.placed ? t("rulesSetup.skillList.usedHeld", { name: skill.name })
    : skill.placed.kind === "every" ? t("rulesSetup.skillList.usedEvery", { name: skill.name })
    : names.length > 1 ? t("rulesSetup.skillList.usedSome", { name: skill.name, tools: toolList(language, names) })
      : t("rulesSetup.skillList.usedNone", { name: skill.name });
}

/** Where a skill is listed: the tools that hold it on disk when the daemon
 *  says so, otherwise where it is kept. */
export const placed = (skill: HeldSkill) => skill.placed ?? skill.scope;
/** Where a held skill applies, as its chip says: a Space's name, null for
 *  Shared (every tool), or undefined for a skill in some tools only (its tag says which). */
export function skillWhere(skill: HeldSkill): string | null | undefined {
  const where = placed(skill);
  if (skill.scope.kind === "space") return skill.scope.name;
  if (where.kind === "space") return where.name;
  return where.kind === "every" && skill.shared !== false ? null : undefined;
}
/** The distinct tool names a skill is listed in. */
export const toolNames = (skill: HeldSkill) => {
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

export function SkillsList({ onOpen, onOpenPlugin, held, pluginSkills = [], local = [], shareable = [], canUse = true, toolIds: knownTools = [], sharedCount, autoShared = [], after, reviewEnabled = true, listState, team, teamOnly = false }: {
  /** Open a held skill as a tab. */
  readonly onOpen: (name: string) => void;
  readonly onOpenPlugin?: (key: string, skill?: string) => void;
  readonly held: readonly HeldSkill[];
  readonly pluginSkills?: readonly import("../../../lib/tauri").PluginSkills[];
  /** The skills an AI tool has that Wenlan doesn't hold yet. */
  readonly local?: readonly LocalSkillByName[];
  /** Held skills whose folder Wenlan can copy to the other tools: one that
   *  sits in a single tool gets "Use in all tools" too (UX-SKILL-42). */
  readonly shareable?: readonly LocalSkill[];
  /** Whether Wenlan can give such a skill to the other tools right now. */
  readonly canUse?: boolean;
  readonly toolIds?: readonly string[];
  /** The daemon's count of held skills read back in every managed tool. */
  readonly sharedCount?: number;
  readonly autoShared?: readonly import("../../../lib/tauri").SkillAutoShareReceipt[];
  /** The skill pages Wenlan holds as pages, listed under the held skills. */
  readonly after?: ReactNode;
  /** Whether to read the review list (only when rules setup exists). */
  readonly reviewEnabled?: boolean;
  /** The filters and search, when the page also narrows the cards above the list with them. */
  readonly listState?: ReturnType<typeof useTileListState>;
  /** Team skills (UX-SKILL-SHARE-3): the owner's shared ones, by name, for
   *  their chip; and the team tiles after the person's own (received, or
   *  shared and no longer held), under All only and outside the counts. */
  /** A team's side: only its tiles, none of the person's own lines. */
  readonly teamOnly?: boolean;
  readonly team?: { readonly name?: string; readonly shared?: readonly TeamSkillsSharedRow[]; readonly tiles: readonly TeamSkillEntry[]; readonly received?: TeamRulesReceived };
}) {
  const { t, i18n } = useTranslation();
  const ownState = useTileListState("skills");
  const { filter, setFilter, place, setPlace, query, setQuery } = listState ?? ownState;
  // Lines whose Undo was just pressed: each stays to say how it went while the page is open.
  const [undone, setUndone] = useState<readonly import("./SkillsNeedYou").DoneLine[]>([]);
  const [openedAt] = useState(() => Math.floor(Date.now() / 1000));
  const [used, setUsed] = useState<readonly string[]>([]);
  const [reachedBy, setReachedBy] = useState<ReadonlyMap<string, readonly string[]>>(new Map());
  const [note, setNote] = useState<import("./RulesSetupReviews").ReviewNote>();
  const review = useRulesSetupReview(reviewEnabled);
  const data = readHealth(review) === "failed" ? undefined : review.data;
  const waiting = (name: string) => waitingReview(data, name);
  // What Wenlan did by itself for a skill: a new version taken, or an edit sent to the other tools.
  const all: readonly import("./SkillsNeedYou").DoneLine[] = [...data?.updated ?? [], ...data?.sent ?? []];
  // An improvement given to the other tools today is a line over the tiles; its tile says it from the next day on.
  const improved = teamOnly ? [] : [...all.filter(hasUpdatedLine), ...undone.filter((line) => !all.some((one) => one.id === line.id))].sort((a, b) => b.at - a.at);
  const done = all.filter((line) => !hasUpdatedLine(line));
  const updated = (name: string) => done.filter((line) => line.name === name && line.answer !== "dismissed" && !(line.answer && line.at >= openedAt)).sort((a, b) => b.at - a.at)[0];
  // What the person just removed, then what the review list still holds Undo for (a skill that is back has no line).
  const removedNote = useRemovedNote();
  // A skill removed from one tool may still be in another: its line goes only once it is back where it was removed from.
  const removedLines = teamOnly ? [] : [
    ...removedNote.map((note) => ({ id: JSON.stringify(note.undoId ? ["undo", note.undoId] : ["note", note.name, note.tool ?? null]), name: note.name, undoId: note.undoId, kept: note.kept, folders: note.folders, tools: note.tool ? [targetDisplayName(note.tool)] : [], undoUnavailable: note.undoUnavailable, byHand: false, recoveryPending: !!data?.removed?.find((line) => line.id === note.undoId)?.recovery_pending })),
    ...(data?.removed ?? []).filter((line) => !removedNote.some((note) => note.undoId === line.id)).map((line) => ({ id: JSON.stringify(["undo", line.id]), name: line.name, undoId: line.id, kept: [] as readonly string[], folders: line.folders, tools: line.tools, undoUnavailable: false, recoveryPending: !!line.recovery_pending, byHand: !!line.by_hand })),
  ].filter((line) => line.byHand || (line.tools.length === 0
    ? line.recoveryPending || !held.some((skill) => skill.name === line.name)
    : line.recoveryPending || (!local.some((skill) => skill.name === line.name && skill.tools.some((tool) => line.tools.includes(targetDisplayName(tool))))
      && !held.some((skill) => skill.name === line.name && toolNames(skill).some((tool) => line.tools.includes(tool))))));
  const toolIds = new Map<string, string>();
  for (const skill of held) {
    const where = placed(skill);
    if (where.kind === "tools") for (const tool of where.tools) toolIds.set(targetDisplayName(tool), tool);
  }
  for (const skill of held) if (placed(skill).kind === "every") for (const tool of skill.delivered ?? []) toolIds.set(targetDisplayName(tool), tool);
  if (held.some((skill) => placed(skill).kind === "every")) for (const tool of knownTools) toolIds.set(targetDisplayName(tool), tool);
  for (const skill of local) for (const tool of skill.tools) toolIds.set(targetDisplayName(tool), tool);
  const pluginTools = new Set(pluginSkills.map(({ tool }) => targetDisplayName(tool)));
  for (const { tool } of pluginSkills) toolIds.set(targetDisplayName(tool), tool);
  const tools = [...toolIds].sort(([a], [b]) => a.localeCompare(b));
  const entries = [
    ...held.map((skill) => ({ kind: "held" as const, skill })),
    ...local.map((skill) => ({ kind: "local" as const, skill })),
  ].sort((a, b) => a.skill.name.localeCompare(b.skill.name));
  // A skill with no tile of its own, or whose tile shows it waits for an answer, keeps its Undo here.
  const recentAnswers = done.filter((line) => !!line.answer && line.at >= openedAt);
  const otherUpdates = teamOnly ? [] : done.filter((line) => line.answer && line.at >= openedAt ? false : line.answer === "dismissed" ? true : !!waiting(line.name) || !held.some((skill) => skill.name === line.name));
  // A tool's chip shows the skills that tool has; an every-tool skill counts for every tool.
  const has = (tool: string) => (entry: typeof entries[number]) => {
    if (entry.kind === "local") return entry.skill.tools.some((id) => targetDisplayName(id) === tool);
    const where = placed(entry.skill);
    return (where.kind === "every" && entry.skill.shared !== false && (entry.skill.delivered == null || entry.skill.delivered.some((id) => targetDisplayName(id) === tool))) || (where.kind === "tools" && toolNames(entry.skill).includes(tool));
  };
  // The search reads a skill's name and what it says it does.
  // The same answer the tile's chip gives: null for Everywhere, a Space, or undefined for no chip.
  const whereOf = (entry: typeof entries[number]) => entry.kind === "held" ? skillWhere(entry.skill) : undefined;
  // Only in some tools: a held skill in at least one tool but not all, or a local skill that names its tool.
  const someOf = (entry: typeof entries[number]) => entry.kind === "held" ? typeof skillWhere(entry.skill) !== "string" && toolNames(entry.skill).length > 0 : entry.skill.tools.length > 0;
  const spaceNames = [...new Set(entries.flatMap((entry) => { const where = whereOf(entry); return typeof where === "string" ? [where] : []; }))].sort((a, b) => a.localeCompare(b));
  // A chosen Space that no longer has anything falls back to All, so the page is never left blank with no chip pressed.
  const bundled = bundledCount(pluginSkills);
  const shownPlace = (!entries.length && bundled) || (!bundled && (place.kind === "plugins" || place.kind === "personal")) || (place.kind === "space" && !spaceNames.includes(place.name)) ? ALL_PLACES : place;
  // The same for a chosen tool that no longer has a chip.
  const shownFilter = filter !== null && tools.some(([name]) => name === filter) ? filter : null;
  const showBundles = (shownPlace.kind === "all" || shownPlace.kind === "plugins")
    && (query || shownFilter ? bundledCount(pluginSkills, query, shownFilter) : bundled) > 0;
  const visible = (shownFilter ? entries.filter(has(shownFilter)) : entries)
    .filter((entry) => inPlace(shownPlace, whereOf(entry), someOf(entry)))
    .filter((entry) => matchesQuery(query, entry.skill.name, directoryName(entry.skill.name), entry.skill.description));
  // A card above the tiles that the search found (a new skill has no tile yet) means something matched,
  // unless a chip emptied the tiles: then the line stays, with its Clear search.
  // Team tiles show under All only, after the person's own, and the search reads them too.
  const teamTiles = !shownFilter && shownPlace.kind === "all" ? (team?.tiles ?? []).filter((entry) => teamSkillMatches(query, entry)) : [];
  const shownTeams = new Set(teamTiles.flatMap((entry) => entry.received ? [entry.received.team.url] : []));
  const sharedRow = (name: string) => team?.shared?.find((row) => row.name === name && !row.not_held);
  const describe = (name: string) => held.find((skill) => skill.name === name)?.description ?? local.find((skill) => skill.name === name)?.description;
  const cardMatches = !!query.trim() && !shownFilter && shownPlace.kind === "all" && !!data && data.items.some((item) => isSkillItem(item) && reviewItemMatches(query, reviewItemTitle(t, item, data), item, describe));
  const openTile = (name: string) => onOpen(name);
  const usedNotes = used.flatMap((name) => {
    const skill = held.find((item) => item.name === name);
    return skill ? [<p key={name} className="find-skills-muted skills-list-used" role="status">{usedNoteText(t, i18n.resolvedLanguage, skill, reachedBy.get(name))}</p>] : [];
  });
  return (
    <><section className="skills-list" aria-label={t("sidebar.skills")}>
      {usedNotes}
      {improved.map((line) => <SkillUpdatedLine key={line.id} line={line} gone={!all.some((one) => one.id === line.id)} onAnswer={(line) => setUndone((lines) => [...lines.filter((one) => one.id !== line.id), line])} />)}
      {recentAnswers.map((line) => <TileUpdate key={line.id} line={line} otherWaiting={!!waiting(line.name)} onNote={setNote} />)}
      {removedLines.map((line) => <TileRemoved key={line.id} name={line.name} undoId={line.undoId} kept={line.kept} folders={line.folders} undoUnavailable={line.undoUnavailable} recoveryPending={!!line.recoveryPending} byHand={line.byHand ? line.tools : undefined} onNote={setNote} />)}
      {note && (!note.waitingSkill || waiting(note.waitingSkill)) && <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p>}
      {!listState && <TileSearch value={query} onChange={setQuery} label={t("rulesSetup.skillList.search")} />}
      {/* Cached files can be filtered by tool without counting as personal tiles. */}
      {/* A team's side shows its few tiles without chips: they would count only some of them. */}
      {!teamOnly && (entries.length > 0 || pluginSkills.length > 0 || !team?.tiles.length) && <ToolFilterChips bundled={bundled} all={!entries.length && pluginSkills.length ? null : entries.length} active={shownFilter} onChange={setFilter} label={t("rulesSetup.where.placeLabel")} toolsLabel={t("rulesSetup.skillList.filterLabel")}
        everywhere={sharedCount ?? entries.filter((entry) => whereOf(entry) === null).length} some={entries.filter(someOf).length} place={shownPlace} onPlace={setPlace}
        spaces={spaceNames.map((name) => ({ name, count: entries.filter((entry) => whereOf(entry) === name).length }))}
        tools={tools.map(([name, id]) => {
          const count = entries.filter(has(name)).length;
          return { name, id, count: !count && pluginTools.has(name) ? null : count };
        })} />}
      {/* Over the tiles, as on Rules: what holds the team's skills back here. */}
      {team?.received && shownTeams.size > 0 && <ReceivedStateLines received={team.received} teams={shownTeams} kind="skills" />}
      <ul className="skills-list-tiles" data-place={shownPlace.kind}>
        {visible.map((entry) => entry.kind === "held"
          ? <SkillItem key={`held-${entry.skill.name}`} skill={entry.skill} autoShared={autoShared.find((receipt) => receipt.name === entry.skill.name)} teamChip={sharedRow(entry.skill.name) ? teamSkillChip(t, team?.name, sharedRow(entry.skill.name)!.space) : undefined}
            changedSinceShared={!!sharedRow(entry.skill.name)?.changed_since_shared} teammateChange={!!sharedRow(entry.skill.name)?.teammate_change} onOpen={() => openTile(entry.skill.name)} waiting={waiting(entry.skill.name)} updated={updated(entry.skill.name)} onNote={setNote}
            source={canUse ? shareable.find((skill) => skill.name === entry.skill.name && !skill.tooLarge) : undefined} onUsed={(reached) => { setUsed((names) => [...names, entry.skill.name]); if (reached) setReachedBy((map) => new Map([...map, [entry.skill.name, reached]])); }} />
          : <LocalSkillItem key={`local-${entry.skill.name}-${entry.skill.tool ?? ""}`} skill={entry.skill} onOpen={() => openTile(entry.skill.name)} waiting={waiting(entry.skill.name)} canUse={canUse} onUsed={() => setUsed((names) => [...names, entry.skill.name])} />)}
        {teamTiles.map((entry) => <TeamSkillTile key={entry.key} entry={entry} onOpen={() => openTile(entry.key)} />)}
      </ul>
      {team?.received && !shownFilter && shownPlace.kind === "all" && !query.trim() && <RefusedSkillLines received={team.received} />}
      {showBundles && <BundledSkills rows={pluginSkills} query={query} tool={shownFilter} onOpen={onOpenPlugin} />}
      {visible.length === 0 && teamTiles.length === 0 && (entries.length > 0 || pluginSkills.length > 0 || (team?.tiles.length ?? 0) > 0) && !showBundles && !cardMatches && <p className="skills-list-none" role="status">{query.trim() ? t("rulesSetup.skillList.searchNone", { query: query.trim() }) : t("rulesSetup.where.none")}{query.trim() && <> <button type="button" className="rules-need-link" onClick={() => setQuery("")}>{t("rulesSetup.where.clearSearch")}</button></>}</p>}
      {after}
    </section>
      {!shownFilter && shownPlace.kind === "all" && !query.trim() && otherUpdates.length > 0 && <ul className="skills-list-tiles skills-other-updates" aria-label={t("rulesSetup.skillList.otherUpdates")}>
        {otherUpdates.map((line) => <li key={line.id} className="skills-list-tile">
          <div className="skills-tile-content"><span className="skills-tile-title">{line.name}</span></div>
          <TileUpdate line={line} otherWaiting={!!waiting(line.name)} onNote={setNote} />
        </li>)}
      </ul>}
    </>
  );
}

/** The tile shows one line under the name; the description is read out and shows in the opened skill. */
function SkillDescription({ id, text }: { readonly id: string; readonly text: string }) {
  return <span id={id} className="sr-only">{text}</span>;
}

function SkillItem({ skill, autoShared, onOpen, waiting, updated, onNote, source, onUsed, teamChip, changedSinceShared, teammateChange }: {
  readonly skill: HeldSkill; readonly onOpen: () => void;
  readonly autoShared?: import("../../../lib/tauri").SkillAutoShareReceipt;
  /** Shared with the team this computer hosts: "Team: Acme · Everywhere". */
  readonly teamChip?: string; readonly changedSinceShared?: boolean;
  /** The team's copy holds a teammate's change the owner accepted. */
  readonly teammateChange?: boolean;
  /** The skill's own folder in its one tool, when Wenlan can copy it to the rest. */
  readonly source?: LocalSkill;
  readonly onUsed: (reached?: readonly string[]) => void;
  readonly waiting?: import("../../../lib/tauri").RulesReviewItem; readonly updated?: import("./SkillsNeedYou").DoneLine;
  readonly onNote: (note: import("./RulesSetupReviews").ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const detailId = useId();
  const where = placed(skill);
  const names = toolNames(skill);
  // A copy the person removed by hand from some tools: the reason and Use in all tools say so, whatever an
  // older share's notice said (that notice is no longer true, so it goes).
  const leftOut = !!skill.leftOut?.length && skill.store === "personal";
  const use = useInAllTools(skill.name, onUsed, !!skill.onlyToolId || leftOut);
  const managedByWenlan = skill.setBy?.kind === "wenlan" || skill.store === "builtin";
  const canShare = !skill.oldCopy && !managedByWenlan && !waiting && !use.refusedForKey && !use.refusedForSize && (leftOut || ((skill.shared === undefined || (skill.shared === false && !!skill.onlyToolId)) && (!!source || !!skill.onlyToolId) && skill.store === "personal" && where.kind === "tools" && names.length === 1));
  const notice = leftOut ? undefined : autoShared;
  const canKeepOnly = !skill.oldCopy && !managedByWenlan && !waiting && !leftOut && skill.store === "personal" && skill.shared === false && where.kind === "tools" && names.length === 1 && !autoShared;
  const stays = use.refused && /stays where it is: /u.test(use.refused[1]) ? use.refused[1] : undefined;
  const setBy = skillSetByText(t, i18n.resolvedLanguage, skill);
  // Wenlan's own skill: its set-by line says so. No reason paragraph and no sharing controls on the tile
  // (it comes with connecting a tool, so there is nothing to share or keep); the opened skill says why.
  const own = skill.setBy?.kind === "wenlan";
  return (
    <li className="skills-list-tile" data-skill={skill.name} data-reach={reachOf(skillWhere(skill), names.length > 0)}>
      <button type="button" className="skills-tile-button"
        aria-label={t("rulesSetup.skillList.open", { name: skill.name })} aria-describedby={`${skill.description ? `${detailId}-description ` : ""}${detailId}-tag`} onClick={onOpen}>
        <DirectoryMark name={managedByWenlan ? "wenlan" : skill.name} skill={!managedByWenlan} iconPng={skill.iconPng} />
        <span className="skills-tile-copy">
        <span className="skills-tile-title" title={skill.name}>{directoryName(skill.name)}</span>
        {skill.description && <SkillDescription id={`${detailId}-description`} text={skill.description} />}
        <span className="skills-tile-line">
        {!skill.oldCopy && setBy && <span className="skills-tile-set-by">{setBy}</span>}
        <span id={`${detailId}-tag`} className="skills-tile-tags"><SkillTags skill={skill} tile />
          {teamChip && <span className="skills-tile-tag" data-team>{teamChip}</span>}
          {teamChip && (teammateChange || changedSinceShared) && <span className="skills-tile-tag">{t(teammateChange ? "rulesSetup.store.teamSkill.teammate.tag" : "rulesSetup.store.teamSkill.changedTag")}</span>}</span>
        </span>
        </span>
      </button>
      {!skill.oldCopy && (waiting ? <TileWaiting name={skill.name} item={waiting} /> : updated && <TileUpdate line={updated} onNote={onNote} />)}
      {skill.oldCopy ? <p className="find-skills-muted skills-list-reason" role="note">{t("rulesSetup.skillList.oldCopy")}</p> : !managedByWenlan && !own && !skill.shared && skill.reason && !notice && <p className="find-skills-muted skills-list-reason" role="note">{skill.reason}</p>}
      {canShare && !own && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending} aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name: skill.name })} onClick={() => use.mutate()}>{t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
      {canKeepOnly && !own && !skill.onlyToolId &&
        <KeepOnlyAction name={skill.name} tool={skill.onlyTool ?? names[0]} />}
      {stays && <p className="find-skills-note" role="alert">{stays}</p>}
      {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
      {!skill.oldCopy && <AutoShareNotice name={skill.name} onlyTool={skill.onlyTool} receipt={notice} pending={!!waiting} />}
    </li>
  );
}

/** Where a held skill applies: the chip says it, the tag says which tools hold it when not all do. */
export function SkillTags({ skill, tile = false, hideOnly = false }: { readonly skill: HeldSkill; readonly tile?: boolean; readonly hideOnly?: boolean }) {
  const { t, i18n } = useTranslation();
  const where = placed(skill);
  const names = toolNames(skill);
  const applies = skillWhere(skill);
  // A withheld skill (its check did not pass): Wenlan stopped updating it, whatever copies an earlier delivery left.
  const tag = skill.withheld ? t("rulesSetup.skillList.tagNotUpdated")
    : where.kind === "every" || where.kind === "space" ? null
    : names.length === 1 ? (hideOnly ? null : t("rulesSetup.skillList.tagOnly", { name: names[0] }))
    : names.length === 2 ? toolList(i18n.resolvedLanguage, names)
    // More than two names would wrap the tag: say how many, and name them on hover.
    : names.length > 2 ? t("rulesSetup.skillList.tagSome", { count: names.length })
    : t("rulesSetup.skillList.tagNone");
  // A tile shows the tools' logos; the opened panel says it in words.
  if (tile && !skill.withheld && where.kind === "tools" && names.length > 0) return <>{typeof applies === "string" && <WhereChip where={applies} />}<ToolMarks tools={toolsOf(skill)} /></>;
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
export function useInAllTools(skillName: string, onUsed: (reached?: readonly string[]) => void, keptOnly = false) {
  const client = useQueryClient();
  const use = useMutation({
    mutationFn: async () => keptOnly
      ? { imported: [skillName], failed: [] as [string, string][], reached: (await shareSkillAcrossTools(skillName)).tools }
      : importLocalSkills([skillName]),
    onSuccess: async (outcome) => {
      if (!outcome.imported.length) return;
      onUsed("reached" in outcome ? outcome.reached : undefined);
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

/** Undo an automatic share and preserve the person's Keep-only choice. */
export function useUndoShare(skillName: string) {
  const client = useQueryClient();
  const mutation = useMutation({
    mutationFn: () => undoSkillShare(skillName),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: HELD_SKILLS_KEY }),
        client.invalidateQueries({ queryKey: LOCAL_SKILLS_KEY }),
      ]);
    },
  });
  return { mutation };
}

export function KeepOnlyAction({ name, tool, alreadyKept = false }: { readonly name: string; readonly tool: string; readonly alreadyKept?: boolean }) {
  const { t } = useTranslation();
  const undo = useUndoShare(name);
  const [keptOnly, setKeptOnly] = useState<string | null>(null);
  return <>
    {keptOnly || alreadyKept
      ? <p className="find-skills-muted skills-list-used" role="status">{t("rulesSetup.skillList.keptOnly", { tool: keptOnly ?? tool })}</p>
      : <button type="button" className="find-skills-link-button" disabled={undo.mutation.isPending} onClick={() => undo.mutation.mutate(undefined, { onSuccess: (result) => setKeptOnly(result.keptOnlyTool) })}>{t("rulesSetup.skillList.keepOnly", { tool })}</button>}
    {undo.mutation.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.undoShareFailed", { name })}</p>}
  </>;
}

export function AutoShareNotice({ name, onlyTool, receipt, pending = false }: { readonly name: string; readonly onlyTool?: string; readonly receipt?: import("../../../lib/tauri").SkillAutoShareReceipt; readonly pending?: boolean }) {
  const { t, i18n } = useTranslation();
  const undo = useUndoShare(name);
  const client = useQueryClient();
  const dismiss = useMutation({ mutationFn: () => dismissSkillShare(name), onSuccess: () => void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY }) });
  const [keptOnly, setKeptOnly] = useState<string | null>(null);
  const deliveryText = !receipt ? null : receipt.complete
    ? pending ? t("rulesSetup.skillList.sharedEarlier")
      : t("rulesSetup.skillList.nowInEveryTool")
    : receipt.tools.length
      ? t("rulesSetup.skillList.autoSharedSome", { name, tools: toolList(i18n.resolvedLanguage, receipt.tools), reason: receipt.reason ?? t("rulesSetup.skillList.incompleteDelivery") })
      : t("rulesSetup.skillList.autoSharedNone", { name, reason: receipt.reason ?? t("rulesSetup.skillList.incompleteDelivery") });
  return <>
    {deliveryText && !keptOnly && <p className="find-skills-muted skills-list-used" role="status">
      {deliveryText} <button type="button" className="rules-need-link" aria-label={`${t("rulesSetup.skillList.undoShare")}: ${name}`} disabled={undo.mutation.isPending} onClick={() => undo.mutation.mutate(undefined, { onSuccess: (result) => setKeptOnly(result.keptOnlyTool) })}>{t("rulesSetup.skillList.undoShare")}</button>
      {" "}<button type="button" className="rules-need-link" aria-label={`${t("rulesSetup.dismiss")}: ${name}`} disabled={dismiss.isPending} onClick={() => dismiss.mutate()}>{t("rulesSetup.dismiss")}</button>
    </p>}
    {keptOnly && <p className="find-skills-muted skills-list-used" role="status">{t("rulesSetup.skillList.keptOnly", { tool: onlyTool ?? keptOnly })}</p>}
    {undo.mutation.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.undoShareFailed", { name })}</p>}
    {dismiss.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.undoShareFailed", { name })}</p>}
  </>;
}

function LocalSkillItem({ skill, onOpen, canUse, onUsed, waiting }: { readonly skill: LocalSkillByName; readonly onOpen: () => void; readonly canUse: boolean; readonly onUsed: () => void; readonly waiting?: import("../../../lib/tauri").RulesReviewItem }) {
  const { t, i18n } = useTranslation();
  const detailId = useId();
  const use = useInAllTools(skill.name, onUsed);
  const { refused, refusedForSize, refusedForKey } = use;
  const tooLarge = skill.tooLarge === true || refusedForSize;
  return (
    <li className="skills-list-tile skills-tile-local" data-skill={skill.name} data-local data-reach={reachOf(undefined, skill.tools.length > 0)}>
      <button type="button" className="skills-tile-button"
        aria-label={t("rulesSetup.skillList.open", { name: skill.name })} aria-describedby={`${skill.description ? `${detailId}-description ` : ""}${detailId}-tag`} onClick={onOpen}>
        <DirectoryMark name={skill.name} skill />
        <span className="skills-tile-copy">
        <span className="skills-tile-title" title={skill.name}>{directoryName(skill.name)}</span>
        {skill.description && <SkillDescription id={`${detailId}-description`} text={skill.description} />}
        <span id={`${detailId}-tag`} className="skills-tile-tags">{!tooLarge && skill.tools.length ? <ToolMarks tools={skill.tools.map((id) => ({ id, name: targetDisplayName(id) }))} /> : <span className="skills-tile-tag">{localSkillTag(t, i18n.resolvedLanguage, skill, tooLarge)}</span>}</span>
        </span>
      </button>
      {canUse && !tooLarge && !refusedForKey && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
        aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name: skill.name })} onClick={() => use.mutate()}>
        {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
      {waiting && <TileWaiting name={skill.name} item={waiting} />}
      {refused && <p className="find-skills-note" role="alert">{t(refusedForKey ? "rulesSetup.skillList.useHoldsKey" : refusedForSize ? "rulesSetup.skillList.useTooLarge" : "rulesSetup.skillList.useFailed", { name: skill.name })}</p>}
      {use.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.useRefused", { message: refusalText(use.error, t) })}</p>}
    </li>
  );
}

/** Who put a skill in the person's set, in one line; nothing when unknown. */
export function skillSetByText(t: TFunction, language: string | undefined, skill: HeldSkill): string | undefined {
  const by = skill.setBy;
  if (!by) return undefined;
  if (by.kind === "person_in_tool") return t("rulesSetup.skillList.setBy.personInTool", { tool: toolList(language, [by.tool, ...by.also ?? []].map(targetDisplayName)) });
  if (by.kind === "installed") return t("rulesSetup.skillList.setBy.installed", { source: by.source });
  if (by.kind === "saved" && by.by) {
    if (by.by === FROM_LIBRARY) return t("rulesSetup.skillList.setBy.fromLibrary");
    const tool = knownSaver(by.by);
    return tool ? t("rulesSetup.skillList.setBy.savedByTool", { tool }) : t("rulesSetup.skillList.setBy.savedByAi");
  }
  return t(by.kind === "saved" ? "rulesSetup.skillList.setBy.saved" : "rulesSetup.skillList.setBy.byWenlan");
}

/** Where a held skill came from, in a few plain words. */
export function skillOrigin(t: TFunction, skill: HeldSkill, installed: InstalledSkill | undefined): string {
  if (skill.store === "personal") return t("rulesSetup.skillList.fromTools");
  if (skill.store === "saved") return t("rulesSetup.skillList.fromSaved");
  if (skill.store === "builtin") return t("rulesSetup.skillList.fromSource", { source: "Wenlan" });
  if (installed?.source === LOCAL_SKILL_SOURCE) return t("rulesSetup.skillList.fromComputer");
  return installed ? t("rulesSetup.skillList.fromSource", { source: installed.source }) : t("rulesSetup.skillList.fromInstalled");
}

/** The person's additions, for a skill Wenlan installed. Remove is the tab's own (RemoveSkill). */
export function InstalledParts({ skill }: { readonly skill: InstalledSkill }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [text, setText] = useState(skill.additions);
  const [saved, setSaved] = useState(false);
  const save = useMutation({
    mutationFn: () => setSkillAdditions(skill.name, text),
    onSuccess: () => { setSaved(true); void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY }); void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY }); },
  });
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
    </>
  );
}
