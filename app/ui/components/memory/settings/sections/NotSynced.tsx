// SPDX-License-Identifier: AGPL-3.0-only
// Under the library in Settings: what does not come along to the person's
// other computers, and what has not come here yet. Nothing to answer.
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import type { NotSynced } from "../../../../lib/tauri";
import { targetDisplayName } from "../../skills/RulesToolsHeader";
import "./githubFolders.css";

const SHOWN = 3;
const TO_COME: readonly NotSynced["why"][] = ["needs_answer", "not_written"];

function what({ kind, name = "" }: NotSynced, t: TFunction): string {
  if (kind === "picture") return name;
  if (kind === "skill") return t("notSynced.skill", { name });
  if (name.startsWith("tool-")) return t("notSynced.tool", { name: targetDisplayName(name.slice(5)) });
  if (name.startsWith("when-")) return t("notSynced.rule", { name: name.slice(5) });
  return t(name ? "notSynced.shared" : "notSynced.rules");
}

function line(items: readonly NotSynced[], t: TFunction): string {
  const shown = items.slice(0, SHOWN).map((item) => item.why === "does_not_fit" ? what(item, t) : t("notSynced.item", {
    what: what(item, t),
    why: t(`notSynced.why.${item.kind === "picture" && item.why === "too_large" ? "picture_too_large" as const : item.why}`),
  }));
  if (items.length > SHOWN) shown.push(t("notSynced.more", { count: items.length - SHOWN }));
  return shown.join(t("notSynced.join"));
}

export function NotSyncedLines({ items = [] }: { readonly items: readonly NotSynced[] | undefined }) {
  const { t } = useTranslation();
  const toCome = items.filter((item) => TO_COME.includes(item.why));
  const apart = items.filter((item) => item.why === "does_not_fit");
  const onlyHere = items.filter((item) => !toCome.includes(item) && !apart.includes(item));
  return (
    <>
      {onlyHere.length > 0 && <p className="github-folder-kept">{t("notSynced.onlyHere", { items: line(onlyHere, t) })}</p>}
      {toCome.length > 0 && <p className="github-folder-kept">{t("notSynced.toCome", { items: line(toCome, t) })}</p>}
      {apart.length > 0 && <p className="github-folder-kept">{t("notSynced.apart", { items: line(apart, t) })}</p>}
    </>
  );
}
