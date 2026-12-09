// SPDX-License-Identifier: AGPL-3.0-only
// The chip on a Rules or Skills tile that says where it applies: everywhere
// the person works, or in one Space only. A Space tied to a repository
// carries the small repo mark before its name.
import { useTranslation } from "react-i18next";
import { RepoMark } from "../spaces/RepoMark";
import "./findSkills.css";

/** Where a rule or skill applies: a Space's name, or null for everywhere. */
export type Where = string | null;
/** `undefined` is a tile Wenlan cannot say it for: it carries no chip. */

/** On a tile Shared is the normal case and carries no chip; the side panel
 *  (`panel`) still says it in words (UX-SKILL-42). */
export function WhereChip({ where, panel = false }: { readonly where: Where; readonly panel?: boolean }) {
  const { t } = useTranslation();
  if (where === null && !panel) return null;
  return <span className="skills-tile-where" data-where={where === null ? "everywhere" : "space"}
    title={where === null ? t("rulesSetup.where.everywhereHint") : t("rulesSetup.where.spaceHint", { space: where })}>
    {where !== null && <RepoMark space={where} />}{where ?? t("rulesSetup.where.everywhere")}</span>;
}
