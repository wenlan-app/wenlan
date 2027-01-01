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
  const holds = (library: LibraryHolds) => {
    const parts = (["pages", "archived", "memories", "rules", "skills"] as const)
      .filter((kind) => library[kind] > 0)
      // "2 skills" stays on one line.
      .map((kind) => t(`twoLibraries.${kind}`, { count: library[kind] }).replaceAll(" ", "\u00a0"));
    return (
      <>
        {parts.length > 0 ? parts.join(t("githubFolder.listJoin")) : !library.arriving && t(library.something ? "twoLibraries.something" : "twoLibraries.nothing")}
        {library.arriving && <div>{t("twoLibraries.arriving")}</div>}
      </>
    );
  };
  return (
    <dl className="library-sync-what">
      <dt>{t("twoLibraries.here")}</dt><dd>{holds(two.here)}</dd>
      <dt>{place}</dt><dd>{holds(two.there)}</dd>
    </dl>
  );
}
