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

export function WhereChip({ where }: { readonly where: Where }) {
  const { t } = useTranslation();
  return <span className="skills-tile-where" data-where={where === null ? "everywhere" : "space"}
    title={where === null ? t("rulesSetup.where.everywhereHint") : t("rulesSetup.where.spaceHint", { space: where })}>
    {where !== null && <RepoMark space={where} />}{where ?? t("rulesSetup.where.everywhere")}</span>;
}
