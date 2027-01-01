// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { sentences } from "./briefText";
import { getSpaceBrief } from "../../../lib/tauri";
import { relativeMs } from "../page/format";
import "./space-brief.css";

/** Items shown before "N more". */
export const BRIEF_ITEMS_SHOWN = 3;
export const BRIEF_REFRESH_MS = 5_000;

/** Each line once: not twice among the items, and not again when the summary already says it. */
export function distinctItems<T extends { readonly line: string }>(items: readonly T[], summary: string | null): T[] {
  const norm = (text: string) => text.replace(/^\s*(?:[-*•]|[0-9]+[.)])\s+/, "").replace(/\s+/g, " ").trim().toLowerCase().replace(/[.。]+$/, "");
  // Dropped only when it equals a whole sentence or line the summary already says.
  const said = new Set(sentences(summary ?? "").map(([body, mark]) => norm(body + mark)).filter(Boolean));
  const seen = new Set<string>();
  return items.filter((item) => {
    const key = norm(item.line);
    // Two lines both cut at 80 characters ("…") may differ past the cut: both stay.
    const cut = key.endsWith("…");
    if (key === "" || (!cut && seen.has(key)) || said.has(key)) return false;
    seen.add(key);
    return true;
  });
}

/**
 * A Space's Brief on top of its page (docs/ux/spec.md, UX-SPACE-1): where
 * the work stands, when an AI tool last handed off, and what is in progress,
 * in plain lines the night writes (UX-SPACE-2). Nothing shows while it loads,
 * fails, or the Space has no Brief: the page is then its pages alone.
 */
export function SpaceBrief({ spaceName }: { readonly spaceName: string }) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const [open, setOpen] = useState(false);
  const query = useQuery({
    queryKey: ["space-brief", spaceName],
    queryFn: () => getSpaceBrief(spaceName),
    retry: false,
    // Brief writes come through the daemon, which has no Tauri event bridge.
    // Refresh promptly when the person returns and while this page is visible.
    refetchOnWindowFocus: true,
    refetchInterval: BRIEF_REFRESH_MS,
  });
  const brief = query.data;
  if (!brief) return null;
  const active = distinctItems(brief.active, brief.summary);
  const shown = open ? active : active.slice(0, BRIEF_ITEMS_SHOWN);
  const hidden = active.length - BRIEF_ITEMS_SHOWN;
  return (
    <section className="space-brief" aria-label={t("spaceDetail.brief.label")} data-testid="space-brief" data-split={Boolean(brief.summary) && active.length > 0}>
      {brief.summary || brief.handed_off_at ? (
        <div className="space-brief-now">
          {brief.summary ? <p className="space-brief-summary">{brief.summary}</p> : null}
          {brief.handed_off_at ? (
            <p className="space-brief-meta">{t("spaceDetail.brief.handedOff", { when: relativeMs(brief.handed_off_at * 1000, locale) })}</p>
          ) : null}
        </div>
      ) : null}
      {active.length > 0 ? (
        <div className="space-brief-items">
          <h2 className="space-brief-heading">{t("spaceDetail.brief.inProgress")}</h2>
          <ul>
            {shown.map((item) => {
              const text = item.line;
              return (
                <li key={item.id}>
                  {text}
                  {item.filled_by_wenlan ? <span className="space-brief-filled">{t("spaceDetail.brief.filledByWenlan")}</span> : null}
                </li>
              );
            })}
          </ul>
          {hidden > 0 ? (
            <button type="button" className="space-brief-more" aria-expanded={open} onClick={() => setOpen((value) => !value)}>
              {open ? t("spaceDetail.brief.less") : t("spaceDetail.brief.more", { count: hidden })}
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6" /></svg>
            </button>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
