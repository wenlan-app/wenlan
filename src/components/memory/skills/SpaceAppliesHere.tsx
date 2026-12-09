// SPDX-License-Identifier: AGPL-3.0-only
// "Applies here" on a Space's page: what an AI tool working in this Space
// goes by. First what is only this Space's (its rules page, its skills), then
// one tile for everything of the person's that applies everywhere. The Rules
// and Skills pages show the same things as one map with a where chip on each
// tile; this is the same answer read from the Space's side.
import { useId } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { requestOpenRecentPlace } from "../../../lib/recentPlaces";
import { listHeldSkills, type Page } from "../../../lib/tauri";
import { isTeamMemberMode } from "../../../web/team";
import { HELD_SKILLS_KEY } from "./FindSkillsView";
import { isHowIWorkPage, parseHowIWorkLines } from "./howIWorkModel";
import { pageRulePreview, storeRuleCount, useRulesOverview } from "./RulesStoreList";
import { skillWhere } from "./SkillsList";
import "./findSkills.css";

export function SpaceAppliesHere({ space, pages, onOpenPage, onOpenSection }: {
  readonly space: string;
  /** The Space's pages, as its page list reads them. */
  readonly pages: readonly Page[];
  readonly onOpenPage: (pageId: string) => void;
  /** Opens the Rules or the Skills page. */
  readonly onOpenSection: (section: "rules" | "skills") => void;
}) {
  const { t } = useTranslation();
  const headingId = useId();
  // A teammate's side and the example library have no rules or skills of the person's own.
  const example = useExampleWikiActive();
  const own = !isTeamMemberMode() && !example;
  const held = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, enabled: own, retry: false });
  const overview = useRulesOverview(own).data;
  if (!own) return null;
  // `pages` is already this Space's list, so its rules page is taken as found;
  // a second one (a leftover copy) would only repeat the tile.
  const rulePages = pages.filter((page) => page.status === "active" && isHowIWorkPage(page)).slice(0, 1);
  const skills = (held.data ?? []).filter((skill) => skillWhere(skill) === space).sort((a, b) => a.name.localeCompare(b.name));
  const everywhereRules = storeRuleCount(overview);
  const everywhereSkills = (held.data ?? []).filter((skill) => skillWhere(skill) === null).length;
  const everywhere = [
    everywhereRules > 0 ? t("rulesSetup.where.rulesN", { count: everywhereRules }) : null,
    everywhereSkills > 0 ? t("rulesSetup.where.skillsN", { count: everywhereSkills }) : null,
  ].filter((part): part is string => part !== null);
  if (rulePages.length + skills.length + everywhere.length === 0) return null;
  return (
    <section className="skills-list space-applies-here" aria-labelledby={headingId}>
      <h2 id={headingId} className="space-applies-heading">{t("rulesSetup.where.appliesHere")}</h2>
      <ul className="skills-list-tiles">
        {rulePages.map((page) => {
          const count = parseHowIWorkLines(page.content ?? "", page).length;
          const preview = pageRulePreview(page);
          return <li key={page.id} className="skills-list-tile" data-page-id={page.id}>
            <button type="button" className="skills-tile-button" onClick={() => onOpenPage(page.id)}>
              <span className="skills-tile-title">{t("rulesSetup.where.spaceRules")}</span>
              {preview && <span className="skills-tile-description">{preview}</span>}
              {count > 0 && <span className="skills-tile-tags"><span className="skills-tile-tag">{t("rulesSetup.where.rulesN", { count })}</span></span>}
            </button>
          </li>;
        })}
        {skills.map((skill) => <li key={skill.name} className="skills-list-tile" data-skill={skill.name}>
          <button type="button" className="skills-tile-button" onClick={() => { requestOpenRecentPlace({ kind: "skill", id: skill.name }); onOpenSection("skills"); }}>
            <span className="skills-tile-title" title={skill.name}>{skill.name}</span>
            {skill.description && <span className="skills-tile-description" title={skill.description}>{skill.description}</span>}
            <span className="skills-tile-tags"><span className="skills-tile-tag">{t("rulesSetup.where.skillTag")}</span></span>
          </button>
        </li>)}
        {everywhere.length > 0 && <li className="skills-list-tile" data-where="everywhere">
          <button type="button" className="skills-tile-button" onClick={() => onOpenSection("rules")}>
            <span className="skills-tile-title">{t("rulesSetup.where.yours")}</span>
            <span className="skills-tile-description">{t("rulesSetup.where.yoursWhat")}</span>
            <span className="skills-tile-tags">{everywhere.map((part) => <span key={part} className="skills-tile-tag">{part}</span>)}</span>
          </button>
        </li>}
      </ul>
    </section>
  );
}
