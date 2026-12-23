// SPDX-License-Identifier: AGPL-3.0-only
import { useLayoutEffect, useRef, useState } from "react";
import { DotsThree } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { readRecentSpaceHistory } from "../../../lib/recentSpaces";
import type { Space } from "../../../lib/tauri";
import { sortConfirmedSpaces } from "../spaces/spaceHelpers";
import { useScope } from "../team/scope";
import { SpaceMark } from "./SpaceMark";

function orderedSpaces(spaces: readonly Space[], inScope: (name: string) => boolean) {
  const confirmed = sortConfirmedSpaces(spaces).filter(space => inScope(space.name));
  const visits = new Map(readRecentSpaceHistory({ spaces: confirmed }).entries.map(item => [item.id, item.visitedAt]));
  // Stable sort preserves saved order for equal or absent visits.
  return confirmed.sort((a, b) => Number(b.starred) - Number(a.starred)
    || (visits.get(b.id) ?? 0) - (visits.get(a.id) ?? 0));
}

type Props = {
  spaces: readonly Space[];
  compact: boolean;
  activeSpaceId: string | null;
  /** The list of Spaces, or one Space, is on screen. */
  current: boolean;
  onOpen?: (id: string, name: string) => void;
  onMore: () => void;
};

export function NewSidebarSpaces({ spaces, compact, activeSpaceId, current, onOpen, onMore }: Props) {
  const { t } = useTranslation();
  const scope = useScope();
  const ordered = orderedSpaces(spaces, scope.inScope);
  const list = useRef<HTMLDivElement>(null);
  const [capacity, setCapacity] = useState(1);
  const shown = Math.min(ordered.length, Math.max(0, capacity - 1));
  const firstRow = shown ? ordered[0].id : null;

  // Flex layout gives the list the space left after the other sections and footer.
  useLayoutEffect(() => {
    const container = list.current;
    const row = container?.firstElementChild;
    if (!container || !row) return;
    const measure = () => {
      const height = row.getBoundingClientRect().height;
      if (height) setCapacity(Math.floor(container.getBoundingClientRect().height / height));
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(container);
    observer.observe(row);
    return () => observer.disconnect();
  }, [firstRow, ordered.length, compact]);

  const remaining = ordered.length - shown;
  const more = remaining > 0 ? t("sidebar.moreSpaces", { count: remaining }) : t("sidebar.allSpaces");
  // A Space with no row of its own here is found through the last row.
  const moreCurrent = current && !ordered.slice(0, shown).some(space => space.id === activeSpaceId);
  const rowClass = compact ? "notes-rail-button" : "notes-primary-link";
  return (
    <section className="notes-new-sidebar-spaces" aria-label={t("sidebar.spaces")}>
      {!compact && <p className="notes-rail-heading">{t("sidebar.spaces")}</p>}
      <div ref={list} className="notes-new-sidebar-space-list">
        {ordered.slice(0, shown).map(space => (
          <button className={rowClass} key={space.id} title={space.name} aria-label={space.name}
            aria-current={space.id === activeSpaceId ? "page" : undefined}
            data-active={space.id === activeSpaceId ? "true" : undefined}
            onClick={() => onOpen?.(space.id, space.name)} type="button">
            <span className="notes-navigation-glyph" aria-hidden="true"><SpaceMark active={space.id === activeSpaceId} inheritColor /></span>
            {!compact && <span className="notes-pinned-page-title">{space.name}</span>}
          </button>
        ))}
          <button className={rowClass} onClick={onMore} title={more} aria-label={more}
            aria-current={moreCurrent ? "page" : undefined}
            data-active={moreCurrent ? "true" : undefined} type="button">
            {compact ? <DotsThree aria-hidden="true" /> : more}
          </button>
      </div>
    </section>
  );
}
