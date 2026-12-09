// SPDX-License-Identifier: AGPL-3.0-only
// The side panel a Skills or Rules tile opens (UX-SKILL-42, UX-SKILL-19): the
// name, where it applies, what it says, its actions and its text read as
// Markdown. The tile grid stays beside it; on a narrow window it is a sheet.
import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import "./findSkills.css";
import "./rulesSetup.css";

/** Text from the person's tools, read as Markdown. Raw HTML is never run,
 *  links are plain words and an image shows only its description. */
export function PanelMarkdown({ text, name }: { readonly text: string; /** The panel's title: a first heading that only repeats it is left out. */ readonly name?: string }) {
  const first = /^#{1,2}[ \t]+(.+?)[ \t]*#*[ \t]*(?:\n|$)/u.exec(text);
  if (name && first && first[1].trim().toLowerCase() === name.trim().toLowerCase()) text = text.slice(first[0].length).replace(/^\n+/u, "");
  return <div className="rules-store-body tile-panel-body" dir="auto"><ReactMarkdown remarkPlugins={[remarkGfm]} components={{
    a: ({ children, href }) => <span className="rules-store-link" title={href}>{children}</span>,
    img: ({ alt }) => <span>{alt}</span>,
  }}>{text}</ReactMarkdown></div>;
}

/** Focus the tile that opened a panel (after Escape or Close). */
export function focusTile(selector: string) {
  document.querySelector<HTMLElement>(`${selector} .skills-tile-button`)?.focus();
}

export function TileDetailPanel({ id, name, chips, description, origin, actions, onClose, children }: {
  readonly id: string; readonly name: string;
  /** Where it applies: the where chip and the tool tag the tile shows. */
  readonly chips?: ReactNode;
  readonly description?: string; readonly origin?: string;
  readonly actions?: ReactNode; readonly onClose: () => void; readonly children: ReactNode;
}) {
  const { t } = useTranslation();
  const heading = useRef<HTMLHeadingElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  // The panel opens, or shows another tile: reading starts at its name.
  useEffect(() => { heading.current?.focus(); }, [name]);
  useEffect(() => {
    // Escape while typing (the search box, the additions box) or inside a menu or dialog is theirs, not the panel's.
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest('input, textarea, select, [contenteditable="true"], [role="dialog"], [role="menu"]')) return;
      close.current();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
  return (
    <section id={id} className="tile-panel" role="region" aria-labelledby={`${id}-title`}>
      <header className="tile-panel-head">
        <h2 id={`${id}-title`} ref={heading} tabIndex={-1} className="tile-panel-title">{name}</h2>
        <button type="button" className="tile-panel-close" aria-label={t("rulesSetup.where.closePanel")} onClick={onClose}>×</button>
      </header>
      {chips && <div className="skills-tile-tags tile-panel-chips">{chips}</div>}
      {description && <p className="skills-detail-what">{description}</p>}
      {origin && <p className="skills-detail-from">{origin}</p>}
      {actions && <div className="tile-panel-actions">{actions}</div>}
      {children}
    </section>
  );
}
