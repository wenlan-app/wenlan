// SPDX-License-Identifier: AGPL-3.0-only
// The skills Wenlan holds, on the Skills page (UX-SKILL-42): "Every AI tool",
// "Only in one tool" (one closed line per tool) and "In some tools" (each
// line names its tools), with counts that add up to the page's count. Pressing a skill opens it in place: its text, where it
// came from, the person's additions and Remove. A skill a tool has that
// Wenlan doesn't hold yet is listed under its tool with "Use in all tools";
// it asks nothing of the person. The list is sorted by name and never
// reorders after it loads.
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
import { targetDisplayName } from "./RulesToolsHeader";
import { SkillText } from "./RulesNeedYou";
import { toolList } from "./rulesSetupText";
import { dropAnswered, refreshRulesSetup } from "./useRulesSetup";
import "./findSkills.css";

const byName = (a: HeldSkill, b: HeldSkill) => a.name.localeCompare(b.name);

/** Where a skill is listed: the tools that hold it on disk when the daemon
 *  says so, otherwise where it is kept. */
const placed = (skill: HeldSkill) => skill.placed ?? skill.scope;
/** The distinct tool names a skill is listed in. */
const toolNames = (skill: HeldSkill) => {
  const where = placed(skill);
  return where.kind === "tools" ? [...new Set(where.tools.map(targetDisplayName))] : [];
};

/** The held skills in their groups, each sorted by name: a skill in one tool
 *  is in that tool's line, one in several (not all) is under "In some
 *  tools", and one in no tool's folder says so. A skill a tool has that
 *  Wenlan doesn't hold (`local`) follows the held ones in its tool's line. */
export function skillGroups(held: readonly HeldSkill[], local: readonly LocalSkill[] = []) {
  const every: HeldSkill[] = [];
  const some: HeldSkill[] = [];
  const none: HeldSkill[] = [];
  const tools = new Map<string, HeldSkill[]>();
  const spaces = new Map<string, HeldSkill[]>();
  for (const skill of held) {
    const where = placed(skill);
    if (where.kind === "every") every.push(skill);
    else if (where.kind === "space") spaces.set(where.name, [...spaces.get(where.name) ?? [], skill]);
    else {
      const names = toolNames(skill);
      if (names.length === 0) none.push(skill);
      else if (names.length > 1) some.push(skill);
      else tools.set(names[0], [...tools.get(names[0]) ?? [], skill]);
    }
  }
  // A skill only a tool has: under that tool, after the ones Wenlan holds.
  const localByTool = new Map<string, LocalSkill[]>();
  const localElsewhere: LocalSkill[] = [];
  for (const skill of local) {
    if (!skill.tool) { localElsewhere.push(skill); continue; }
    const label = targetDisplayName(skill.tool);
    localByTool.set(label, [...localByTool.get(label) ?? [], skill]);
    if (!tools.has(label)) tools.set(label, []);
  }
  const byLocalName = (a: LocalSkill, b: LocalSkill) => a.name.localeCompare(b.name);
  const sorted = (groups: Map<string, HeldSkill[]>) => [...groups].sort(([a], [b]) => a.localeCompare(b)).map(([label, skills]) => ({ label, skills: skills.sort(byName) }));
  return {
    every: every.sort(byName), some: some.sort(byName), none: none.sort(byName), spaces: sorted(spaces),
    tools: sorted(tools).map((group) => ({ ...group, local: (localByTool.get(group.label) ?? []).sort(byLocalName) })),
    localElsewhere: localElsewhere.sort(byLocalName),
  };
}

export function SkillsList({ held, local = [], canUse = true, after }: {
  readonly held: readonly HeldSkill[];
  /** The skills an AI tool has that Wenlan doesn't hold yet. */
  readonly local?: readonly LocalSkill[];
  /** Whether Wenlan can give such a skill to the other tools right now. */
  readonly canUse?: boolean;
  /** The skill pages Wenlan holds as pages, listed under the held skills. */
  readonly after?: ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const id = useId();
  const [open, setOpen] = useState<string | null>(null);
  const { every, some, none, tools, spaces, localElsewhere } = skillGroups(held, local);
  // What each press of Use in all tools did, said once the skill is held.
  const [used, setUsed] = useState<readonly string[]>([]);
  const localItems = (skills: readonly LocalSkill[]) => skills.length > 0 && <ul className="section-list-pages skills-list-items">
    {skills.map((skill) => <LocalSkillItem key={skill.name} skill={skill} canUse={canUse} onUsed={() => setUsed((names) => [...names, skill.name])} />)}
  </ul>;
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
  const items = (skills: readonly HeldSkill[], withTools = false) => <ul className="section-list-pages skills-list-items">
    {skills.map((skill) => <SkillItem key={skill.name} skill={skill} open={open === skill.name} onToggle={() => toggle(skill.name)}
      where={withTools ? toolList(i18n.resolvedLanguage, toolNames(skill)) : undefined} />)}
  </ul>;
  const oneTool = tools.reduce((sum, group) => sum + group.skills.length + group.local.length, 0) + localElsewhere.length;
  const oneSpace = spaces.reduce((sum, group) => sum + group.skills.length, 0);
  return (
    <section className="skills-list" aria-label={t("sidebar.skills")}>
      {usedNotes}
      {every.length > 0 && <>
        <h2 className="section-list-label" id={`${id}-every`}>{t("rulesSetup.skillList.everyTool", { count: every.length })}</h2>
        {items(every)}
      </>}
      {oneTool > 0 && <div role="group" aria-labelledby={`${id}-tools`}>
        <h2 className="section-list-label" id={`${id}-tools`}>{t("rulesSetup.skillList.oneTool", { count: oneTool })}</h2>
        {tools.map((group) => <SkillGroup key={group.label} label={group.label} count={group.skills.length + group.local.length}>
          {group.skills.length > 0 && items(group.skills)}{localItems(group.local)}
        </SkillGroup>)}
        {localItems(localElsewhere)}
      </div>}
      {some.length > 0 && <>
        <h2 className="section-list-label" id={`${id}-some`}>{t("rulesSetup.skillList.someTools", { count: some.length })}</h2>
        {items(some, true)}
      </>}
      {none.length > 0 && <>
        <h2 className="section-list-label" id={`${id}-none`}>{t("rulesSetup.skillList.noTool", { count: none.length })}</h2>
        {items(none)}
      </>}
      {spaces.length > 0 && <div role="group" aria-labelledby={`${id}-spaces`}>
        <h2 className="section-list-label" id={`${id}-spaces`}>{t("rulesSetup.skillList.oneSpace", { count: oneSpace })}</h2>
        {spaces.map((group) => <SkillGroup key={group.label} label={group.label} count={group.skills.length}>{items(group.skills)}</SkillGroup>)}
      </div>}
      {after}
    </section>
  );
}

/** One tool's (or Space's) skills: a closed line with its count, like the rule groups. */
function SkillGroup({ label, count, children }: { readonly label: string; readonly count: number; readonly children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <details className="rules-store-group skills-list-group">
      <summary>
        <span className="rules-store-group-title">{label}</span>
        <span className="rules-store-group-count">{t("rulesSetup.skills", { count })}</span>
      </summary>
      <div className="skills-list-group-body">{children}</div>
    </details>
  );
}

function SkillItem({ skill, open, onToggle, where }: {
  readonly skill: HeldSkill; readonly open: boolean; readonly onToggle: () => void;
  /** The tools it is kept for, on a line under "In some tools". */
  readonly where?: string;
}) {
  const { t } = useTranslation();
  const detailId = useId();
  return (
    <li data-skill={skill.name} data-open={open || undefined}>
      <button type="button" className="section-list-page skills-list-item" aria-expanded={open} aria-controls={open ? detailId : undefined}
        aria-label={t("rulesSetup.skillList.open", { name: skill.name })} onClick={onToggle}>
        <span className="section-list-page-title">{skill.name}</span>
        {where && <span className="skills-list-where">{where}</span>}
      </button>
      {open && <SkillDetail id={detailId} skill={skill} />}
    </li>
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
  const tooLarge = skill.tooLarge === true || refusedForSize || refusedForKey;
  return (
    <li data-skill={skill.name} data-local>
      <div className="section-list-page skills-list-item skills-list-local" title={skill.description ?? undefined}>
        <span className="section-list-page-title">{skill.name}</span>
        {skill.tooLarge && <span className="skills-list-where">{t("rulesSetup.skillList.tooLarge")}</span>}
        {canUse && !tooLarge && <button type="button" className="find-skills-link-button skills-list-use" disabled={use.isPending}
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
