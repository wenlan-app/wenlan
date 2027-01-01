// SPDX-License-Identifier: AGPL-3.0-only
// What the library here and the one in the other place each hold, shown
// before the person says whether they come together.
import { useTranslation } from "react-i18next";
import type { LibraryHolds, TwoLibraries } from "../../../../lib/tauri";
import "./librarySync.css";

export function LibrariesHold({ two, place }: {
  readonly two: TwoLibraries;
  /** Where the other one is. */
  readonly place: string;
}) {
  const { t } = useTranslation();
  const holds = (library: LibraryHolds) =>
    (["pages", "memories", "rules", "skills"] as const)
      .filter((kind) => library[kind] > 0)
      // "2 skills" stays on one line.
      .map((kind) => t(`twoLibraries.${kind}`, { count: library[kind] }).replaceAll(" ", "\u00a0"))
      .join(t("githubFolder.listJoin"));
  return (
    <dl className="library-sync-what">
      <dt>{t("twoLibraries.here")}</dt><dd>{holds(two.here)}</dd>
      <dt>{place}</dt><dd>{holds(two.there)}</dd>
    </dl>
  );
}
