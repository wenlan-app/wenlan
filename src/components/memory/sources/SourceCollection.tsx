// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Funnel, CaretRight, Plus } from "@phosphor-icons/react";
import { SourceTypeIcon } from "./SourceTypeIcon";
import type { NoteApp, SourceApp, SourceKind } from "./sourcePresentation";
import type { AssetLens } from "../../../lib/assetLens";
import { AssetLensToggle } from "../assets/AssetLensToggle";
import type { SourceLibraryFilter } from "./SourceLibrary";
import { isSourceApp, sourceAppName } from "./sourcePresentation";
import "./SourceCollection.css";

export interface SourceCollectionItem {
  id: string;
  title: string;
  metadata: string;
  kind: SourceKind | SourceApp | "folder" | NoteApp;
  onSelect: () => void;
  /** Takes the source out. The row's ⋯ menu (and a right-click) offers it; the owner asks first. */
  onRemove?: () => void;
  /** The menu step's word when it is not Remove: a saved link is deleted, a folder is only stopped. */
  removeLabel?: string;
}

/** One row's ⋯ menu. It has the one step the row offers: Remove. */
function SourceRowMenu({ title, onRemove, removeLabel, openRef }: { title: string; onRemove: () => void; removeLabel?: string; openRef: { current: (() => void) | null } }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const anchorRef = useRef<HTMLSpanElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  openRef.current = () => setOpen(true);
  useEffect(() => {
    if (!open) return;
    const outside = (event: Event) => {
      if (!anchorRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      triggerRef.current?.focus();
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside);
      document.removeEventListener("keydown", escape, true);
    };
  }, [open]);
  return <span className="source-row-menu-anchor" ref={anchorRef}>
    <button ref={triggerRef} type="button" className="mem-icon-action source-row-menu-trigger"
      aria-label={t("sourceLibrary.actionsFor", { name: title })} aria-haspopup="menu" aria-expanded={open}
      onClick={() => setOpen((value) => !value)}>
      <svg aria-hidden="true" width="16" height="4" viewBox="0 0 16 4" fill="currentColor">
        <circle cx="2" cy="2" r="1.5" /><circle cx="8" cy="2" r="1.5" /><circle cx="14" cy="2" r="1.5" />
      </svg>
    </button>
    {open && <div className="mem-popover-surface source-row-menu" role="menu">
      <button type="button" role="menuitem" autoFocus className="source-row-menu-danger"
        onClick={() => { setOpen(false); onRemove(); }}>{removeLabel ?? t("sourceLibrary.remove")}</button>
    </div>}
  </span>;
}

function SourceCollectionRow({ item }: { item: SourceCollectionItem }) {
  const openMenu = useRef<(() => void) | null>(null);
  return <li className={`source-collection-item${item.onRemove ? " source-collection-item--menu" : ""}`}
    onContextMenu={item.onRemove ? (event) => { event.preventDefault(); openMenu.current?.(); } : undefined}>
    <button className="source-library-row" data-source-key={item.id} type="button" onClick={(event) => {
      event.currentTarget.focus({ preventScroll: true });
      item.onSelect();
    }}>
      <span className={`source-library-icon${item.kind === "obsidian" ? " source-library-icon-obsidian" : ""}`}>
        <SourceTypeIcon kind={item.kind} />
      </span>
      <span className="source-library-row-content">
        <span className="source-library-row-title">{item.title}</span>
        <span className="source-library-row-meta">{item.metadata}</span>
      </span>
      {(item.kind === "folder" || item.kind === "obsidian" || item.kind === "logseq") && <CaretRight className="source-collection-chevron" size={16} aria-hidden="true" />}
    </button>
    {item.onRemove && <SourceRowMenu title={item.title} onRemove={item.onRemove} removeLabel={item.removeLabel} openRef={openMenu} />}
  </li>;
}

export function SourceCollection({ items, lens, label }: { items: SourceCollectionItem[]; lens: AssetLens; label: string }) {
  return <ul className="source-library-list source-collection-list" data-lens={lens} aria-label={label}>
    {items.map((item) => <SourceCollectionRow key={item.id} item={item} />)}
  </ul>;
}

export function SourceCollectionBreadcrumbs({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  return <nav className="source-collection-breadcrumbs" aria-label={t("sourceContainer.breadcrumb")}>{children}</nav>;
}

export function SourceCollectionToolbar({ search, filter, lens, apps = [], onSearchChange, onFilterChange, onLensChange, onAdd, trailing, breadcrumbs }: {
  search: string;
  /** Apps with saved sources; each gets its own filter, and none shows when nothing was saved from it. */
  apps?: readonly SourceApp[];
  filter: SourceLibraryFilter;
  lens: AssetLens;
  onSearchChange: (value: string) => void;
  onFilterChange: (value: SourceLibraryFilter) => void;
  onLensChange: (value: AssetLens) => void;
  onAdd: () => void;
  trailing?: ReactNode;
  breadcrumbs?: ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const filters: SourceLibraryFilter[] = ["all", "files", "links", ...apps, "folders"];
  return <>
    {breadcrumbs}
    <div className="source-library-toolbar collection-toolbar">
      <label className="source-library-search collection-search">
        <Funnel size={18} aria-hidden="true" />
        <input className="collection-search-input" type="search" value={search} onChange={(event) => onSearchChange(event.target.value)} placeholder={t("sourceLibrary.search")} aria-label={t("sourceLibrary.search")} />
      </label>
      <div className="source-library-actions collection-toolbar-actions">
        <AssetLensToggle value={lens} onChange={onLensChange} />
        {trailing}
        <button className="source-library-add collection-control collection-control--primary" onClick={onAdd} type="button"><Plus size={16} aria-hidden="true" />{t("sourceLibrary.add")}</button>
      </div>
    </div>
    <div className="source-library-filters collection-filter-row" role="group" aria-label={t("sourceLibrary.filterLabel")}>
      {filters.map((value) => <button className="collection-control" key={value} aria-pressed={filter === value} onClick={() => onFilterChange(value)}>{isSourceApp(value) ? sourceAppName(value, i18n.language) : t(`sourceLibrary.filters.${value}`)}</button>)}
    </div>
  </>;
}
