// SPDX-License-Identifier: AGPL-3.0-only
// The skills Wenlan holds, on the Skills page (UX-SKILL-42): one grid of
// tiles sorted by name, each with its name, a short description and one tag
// saying where it is, under filter chips ("All · N" and one per tool).
// Pressing a tile opens the skill in place. A skill a tool has that Wenlan
// doesn't hold yet is a tile too, with "Use in all tools".
import { useId, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  LOCAL_SKILL_SOURCE, importLocalSkills, listInstalledSkills, readHeldSkill, removeSkill, setSkillAdditions,
  type HeldSkill, type InstalledSkill, type LocalSkill,
} from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { isWebBuild } from "../../../web/runtime";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { targetAgentId, targetDisplayName, ToolMark } from "./RulesToolsHeader";
import { SkillText } from "./RulesNeedYou";
import { toolList } from "./rulesSetupText";
import { dropAnswered, refreshRulesSetup } from "./useRulesSetup";
import "./findSkills.css";

/** Where a skill is listed: the tools that hold it on disk when the daemon
 *  says so, otherwise where it is kept. */
const placed = (skill: HeldSkill) => skill.placed ?? skill.scope;
/** The distinct tool names a skill is listed in. */
const toolNames = (skill: HeldSkill) => {
  const where = placed(skill);
  return where.kind === "tools" ? [...new Set(where.tools.map(targetDisplayName))] : [];
};

export function SkillsList({ held, local = [], canUse = true, toolIds: knownTools = [], after }: {
  readonly held: readonly HeldSkill[];
  /** The skills an AI tool has that Wenlan doesn't hold yet. */
  readonly local?: readonly LocalSkill[];
  /** Whether Wenlan can give such a skill to the other tools right now. */
  readonly canUse?: boolean;
  readonly toolIds?: readonly string[];
  /** The skill pages Wenlan holds as pages, listed under the held skills. */
  readonly after?: ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const [open, setOpen] = useState<string | null>(null);
  const [filter, setFilter] = useState<string | null>(null);
  const [used, setUsed] = useState<readonly string[]>([]);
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
  // A tool's chip shows the skills that tool has; an every-tool skill counts for every tool.
  const has = (tool: string) => (entry: typeof entries[number]) => {
    if (entry.kind === "local") return !!entry.skill.tool && targetDisplayName(entry.skill.tool) === tool;
    const where = placed(entry.skill);
    return where.kind === "every" || (where.kind === "tools" && toolNames(entry.skill).includes(tool));
  };
  const visible = filter ? entries.filter(has(filter)) : entries;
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
  const toggle = (name: string) => setOpen((current) => current === name ? null : name);
  return (
    <section className="skills-list" aria-label={t("sidebar.skills")}>
      {usedNotes}
      <div className="skills-list-filters" role="group" aria-label={t("rulesSetup.skillList.filterLabel")}>
        <button type="button" aria-pressed={filter === null} onClick={() => setFilter(null)}>{t("rulesSetup.skillList.all", { count: entries.length })}</button>
        {tools.map(([name, id]) => <button key={name} type="button" aria-pressed={filter === name} onClick={() => setFilter(name)}>
          <ToolMark id={targetAgentId(id)} badge={name.slice(0, 1)} />{t("rulesSetup.skillList.toolChip", { name, count: entries.filter(has(name)).length })}
        </button>)}
      </div>
      <ul className="skills-list-tiles">
        {visible.map((entry) => entry.kind === "held"
          ? <SkillItem key={`held-${entry.skill.name}`} skill={entry.skill} open={open === entry.skill.name} onToggle={() => toggle(entry.skill.name)} />
          : <LocalSkillItem key={`local-${entry.skill.name}-${entry.skill.tool ?? ""}`} skill={entry.skill} canUse={canUse} onUsed={() => setUsed((names) => [...names, entry.skill.name])} />)}
      </ul>
      {after}
    </section>
  );
}

function SkillItem({ skill, open, onToggle }: {
  readonly skill: HeldSkill; readonly open: boolean; readonly onToggle: () => void;
}) {
  const { t, i18n } = useTranslation();
  const detailId = useId();
  const where = placed(skill);
  const names = toolNames(skill);
  const tag = where.kind === "every" ? t("rulesSetup.skillList.tagEvery")
    : where.kind === "space" ? t("rulesSetup.skillList.tagSpace", { name: where.name })
    : names.length === 1 ? t("rulesSetup.skillList.tagOnly", { name: names[0] })
    : names.length === 2 ? toolList(i18n.resolvedLanguage, names)
    // More than two names would wrap the tag: say how many, and name them on hover.
    : names.length > 2 ? t("rulesSetup.skillList.tagSome", { count: names.length })
    : t("rulesSetup.skillList.tagNone");
  return (
    <>
    <li className="skills-list-tile" data-skill={skill.name} data-open={open || undefined}>
      <button type="button" className="skills-tile-button" aria-expanded={open} aria-controls={open ? detailId : undefined}
        aria-label={t("rulesSetup.skillList.open", { name: skill.name })} aria-describedby={`${skill.description ? `${detailId}-description ` : ""}${detailId}-tag`} onClick={onToggle}>
        <span className="skills-tile-title" title={skill.name}>{skill.name}</span>
        {skill.description && <span id={`${detailId}-description`} className="skills-tile-description" title={skill.description}>{skill.description}</span>}
        <span id={`${detailId}-tag`} className="skills-tile-tag" title={names.length > 2 ? toolList(i18n.resolvedLanguage, names) : undefined}>{tag}</span>
      </button>
    </li>
    {open && <li role="none" className="skills-list-expanded"><SkillDetail id={detailId} skill={skill} /></li>}
    </>
  );
}

/** A skill one AI tool has that Wenlan doesn't hold yet: it stays where it
 *  is, and one press gives it to every tool. */
function LocalSkillItem({ skill, canUse, onUsed }: { readonly skill: LocalSkill; readonly canUse: boolean; readonly onUsed: () => void }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const use = useMutation({
    mutationFn: () => importLocalSkills([skill.name]),
    onSuccess: async (outcome) => {
      if (!outcome.imported.length) return;
      onUsed();
      // The skill's "New skill" question, if one was waiting, is answered by
      // the press: it leaves at once, before anything rereads what it would do.
      await dropAnswered(client, (item) => item.kind === "skill_proposal" && item.proposal.name === skill.name);
      void refreshRulesSetup(client);
      void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY });
    },
    // Also after a refusal: the folder may be gone since the scan.
    onSettled: () => void client.invalidateQueries({ queryKey: LOCAL_SKILLS_KEY }),
  });
  const refused = use.data?.failed.find(([name]) => name === skill.name);
  // A skill too large never goes in, so the press is not offered for it.
  const refusedForSize = refused !== undefined && /(is too large to take in|is too long to show in full|exceeds the size limit|has too many files)/u.test(refused[1]);
  // Nor does one that holds a key.
  const refusedForKey = refused !== undefined && /looks like a key/u.test(refused[1]);
  const tooLarge = skill.tooLarge === true || refusedForSize;
  return (
    <li className="skills-list-tile skills-tile-local" data-skill={skill.name} data-local>
      <div className="skills-tile-content">
        <span className="skills-tile-title" title={skill.name}>{skill.name}</span>
        {skill.description && <span className="skills-tile-description" title={skill.description}>{skill.description}</span>}
        <span className="skills-tile-tag">{tooLarge ? (skill.tool ? t("rulesSetup.skillList.tagTooLargeTool", { name: targetDisplayName(skill.tool) }) : t("rulesSetup.skillList.tagTooLarge")) : skill.tool ? t("rulesSetup.skillList.tagOnly", { name: targetDisplayName(skill.tool) }) : t("rulesSetup.skillList.tagNone")}</span>
        {canUse && !tooLarge && !refusedForKey && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
          aria-label={t("rulesSetup.skillList.useInAllToolsNamed", { name: skill.name })} onClick={() => use.mutate()}>
          {t(use.isPending ? "rulesSetup.skillList.usingInAllTools" : "rulesSetup.skillList.useInAllTools")}</button>}
      </div>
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

/** A held skill opened in place: what it says it does, where it came from,
 *  its text, the person's additions and Remove (for a skill Wenlan installed
 *  or took in, which Wenlan can remove). */
function SkillDetail({ id, skill }: { readonly id: string; readonly skill: HeldSkill }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const read = useQuery({ queryKey: ["held-skill", skill.name], queryFn: () => readHeldSkill(skill.name), retry: false, staleTime: 30_000 });
  const installedList = useQuery({ queryKey: INSTALLED_SKILLS_KEY, queryFn: listInstalledSkills, enabled: skill.store === "registry", retry: false });
  const installed = installedList.data?.find((item) => item.name === skill.name);
  const description = read.data?.description ?? skill.description;
  const more = (read.data?.files.length ?? 1) - 1;
  return (
    <div id={id} className="skills-detail" role="region" aria-label={skill.name}>
      <strong className="skills-detail-title">{skill.name}</strong>
      {description && <p className="skills-detail-what">{description}</p>}
      <p className="skills-detail-from">{skillOrigin(t, skill, installed)}</p>
      {read.isPending && <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
      {read.isError && <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p>}
      {read.data && <SkillText text={read.data.text} />}
      {more > 0 && <p className="find-skills-muted">{t("rulesSetup.skillList.moreFiles", { count: more })}</p>}
      {installed && <InstalledParts skill={installed} onRemoved={() => void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY })} />}
    </div>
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
