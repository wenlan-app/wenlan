// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { House, Plus, X } from "@phosphor-icons/react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { isTileView, type NoteTab } from "./noteTabState";
import { useExperiment } from "../../../lib/experiments";
import { isTeamMemberMode } from "../../../web/team";
import "./noteTabs.css";
type NoteTabsProps<T extends NoteTab> = {
  readonly tabs: readonly T[];
  readonly activeKey?: string;
  readonly onSelect: (tab: T) => void;
  readonly onClose: (tab: T) => void;
  /** A double-click keeps a preview tab. */
  readonly onKeep?: (tab: T) => void;
  /** Omitted where no page can be created, such as the read-only example wiki. */
  readonly onCreate?: () => void;
  readonly createDisabled?: boolean;
  readonly contentId?: string;
  readonly onMoveToOtherGroup?: (tab: T) => void;
  readonly moveLabel?: string;
  readonly groupId?: "primary" | "secondary";
  readonly tabListLabel?: string;
  /** Primary strip only: a button back to the Wiki home, which has no tab of its own. It stays visible and marks itself current while the home is showing. */
  readonly onHome?: () => void;
  readonly homeActive?: boolean;
};

const PRIMARY_CONTENT_ID = "wiki-note-content";

/** Puts focus in a group that lost the element that held it: the first target
 *  that takes it (New page waits while the teams load, and Home can be hidden
 *  or absent), else the group's content, focusable only until focus moves on,
 *  so a click inside it later never stops there. */
export function focusGroup(targets: readonly (HTMLElement | null | undefined)[], contentId = PRIMARY_CONTENT_ID) {
  for (const target of targets) {
    target?.focus();
    if (target && document.activeElement === target) return;
  }
  const content = document.getElementById(contentId);
  if (!content) return;
  content.tabIndex = -1;
  content.addEventListener("blur", () => content.removeAttribute("tabindex"), { once: true });
  content.focus();
}

type TabContextMenu<T extends NoteTab> = { readonly tab: T; readonly invoker: HTMLButtonElement; readonly x: number; readonly y: number };

export function NoteTabs<T extends NoteTab = NoteTab>({ tabs, activeKey, onSelect, onClose, onKeep, onCreate, createDisabled = false, contentId = PRIMARY_CONTENT_ID, onMoveToOtherGroup, moveLabel, groupId = "primary", tabListLabel, onHome, homeActive = false }: NoteTabsProps<T>) {
  const { t } = useTranslation();
  const id = useId();
  const list = useRef<HTMLDivElement>(null);
  const createButton = useRef<HTMLButtonElement>(null);
  const homeButton = useRef<HTMLButtonElement>(null);
  const [newSidebarChosen] = useExperiment("new-sidebar");
  const newSidebar = newSidebarChosen && !isTeamMemberMode();
  const closing = useRef<{ key: string; index: number; keepFocus?: boolean } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuItemRef = useRef<HTMLButtonElement>(null);
  const [contextMenu, setContextMenu] = useState<TabContextMenu<T> | null>(null);
  const canMove = Boolean(onMoveToOtherGroup && moveLabel);
  // A skill or Rules tab is not a page: only pages go to the other group. Only a preview tab can be kept.
  const canMoveTab = (tab: T) => canMove && !isTileView(tab.view);
  const canKeepTab = (tab: T) => Boolean(onKeep && tab.preview);
  const hasMenu = (tab: T) => canMoveTab(tab) || canKeepTab(tab);
  useEffect(() => {
    const pending = closing.current;
    if (!pending || tabs.some(tab => tab.key === pending.key)) return;
    closing.current = null;
    // The middle button never took focus, so whatever still holds it keeps it.
    if (pending.keepFocus && document.activeElement && document.activeElement !== document.body) return;
    if (tabs.length === 0) {
      // Off, New page takes focus when it is there, as before.
      if (newSidebar) focusGroup([createButton.current, homeButton.current], contentId);
      else createButton.current?.focus();
      return;
    }
    const buttons = list.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]');
    const active = tabs.findIndex(tab => tab.key === activeKey);
    buttons?.[active >= 0 ? active : Math.min(pending.index, tabs.length - 1)]?.focus();
  }, [tabs, activeKey, contentId, newSidebar]);
  useEffect(() => {
    const strip = list.current;
    if (!strip) return;
    const revealActive = () => {
      const active = strip.querySelector<HTMLElement>('.note-tab[data-active="true"]');
      if (!active) return;
      const bounds = strip.getBoundingClientRect();
      const tabBounds = active.getBoundingClientRect();
      if (tabBounds.left < bounds.left) strip.scrollLeft += tabBounds.left - bounds.left;
      else if (tabBounds.right > bounds.right) strip.scrollLeft += tabBounds.right - bounds.right;
    };
    revealActive();
    // A sidebar or inspector can resize the strip without changing the tab.
    if (typeof ResizeObserver === "undefined") {
      window.addEventListener("resize", revealActive);
      return () => window.removeEventListener("resize", revealActive);
    }
    const observer = new ResizeObserver(revealActive);
    observer.observe(strip);
    return () => observer.disconnect();
  }, [activeKey, tabs]);
  useLayoutEffect(() => {
    if (!contextMenu) return;
    const menu = menuRef.current;
    if (menu) {
      const bounds = menu.getBoundingClientRect();
      const x = Math.max(8, Math.min(contextMenu.x, window.innerWidth - bounds.width - 8));
      const y = Math.max(8, Math.min(contextMenu.y, window.innerHeight - bounds.height - 8));
      if (x !== contextMenu.x || y !== contextMenu.y) {
        setContextMenu(current => current ? { ...current, x, y } : current);
      }
    }
    menuItemRef.current?.focus();
    const onPointerDown = (event: PointerEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setContextMenu(null);
    };
    const onViewportChange = () => setContextMenu(null);
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  }, [contextMenu]);
  const openContextMenu = (tab: T, invoker: HTMLButtonElement, x: number, y: number) => {
    if (!hasMenu(tab)) return;
    setContextMenu({ tab, invoker, x, y });
  };
  const contextMenuTitle = contextMenu ? contextMenu.tab.title.trim() : "";
  const dismissContextMenu = (restoreFocus: boolean) => {
    const invoker = contextMenu?.invoker;
    setContextMenu(null);
    if (restoreFocus) invoker?.focus();
  };
  // Tauri only drags the window when the pressed element itself is marked, so
  // the strip and its list mark themselves; the tabs and buttons stay clickable.
  return <div className="note-tabs" data-note-tab-group={groupId} data-tauri-drag-region>
    {onHome && <button type="button" className="note-tab-home" aria-label={t("pages.tabs.home")} title={t("pages.tabs.home")} ref={homeButton}
      data-active={homeActive} aria-current={homeActive ? "page" : undefined} onClick={onHome}>
      <House size={18} aria-hidden="true" />
    </button>}
    {tabs.length > 0 && <div className="note-tabs-list" role="tablist" aria-label={tabListLabel ?? t("pages.tabs.label")} ref={list} data-tauri-drag-region>
      {tabs.map((tab, index) => {
        // A page not yet loaded shows no name rather than "New page"; only a draft is called that.
        const title = tab.title.trim() || (tab.view.kind === "page" ? "" : t("pages.overview.untitledDraft"));
        return <div className="note-tab" data-note-tab-key={tab.key} data-active={tab.key === activeKey} data-preview={tab.preview ? "true" : undefined} key={tab.key}
          onMouseDown={event => { if (event.button === 1) event.preventDefault(); }}
          onAuxClick={event => {
            if (event.button !== 1) return;
            // Closing the page showing moves to the next tab, as its close button does, unless
            // the person is typing somewhere else (the other group, a filter box).
            const focused = document.activeElement;
            const typingElsewhere = focused instanceof HTMLElement && focused.matches("input, textarea, [contenteditable='true']")
              && !document.getElementById(contentId)?.contains(focused);
            closing.current = { key: tab.key, index, keepFocus: tab.key !== activeKey || typingElsewhere };
            onClose(tab);
          }}>
          <button type="button" role="tab" id={`${id}-${index}`} aria-selected={tab.key === activeKey}
            aria-controls={contentId} tabIndex={tab.key === activeKey || (!activeKey && index === 0) ? 0 : -1}
            title={contextMenu ? undefined : title || undefined} aria-label={title ? undefined : t("pages.editor.loading")} onDoubleClick={() => onKeep?.(tab)}
            onClick={event => {
              if (event.currentTarget.dataset.noteDragSwallowClick === "true") {
                delete event.currentTarget.dataset.noteDragSwallowClick;
                event.preventDefault();
                event.stopPropagation();
                return;
              }
              onSelect(tab);
            }} onKeyDown={event => {
              if (hasMenu(tab) && (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey))) {
                event.preventDefault();
                event.stopPropagation();
                const bounds = event.currentTarget.getBoundingClientRect();
                openContextMenu(tab, event.currentTarget, bounds.left, bounds.bottom);
                return;
              }
              const offset = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
              if (offset || event.key === "Home" || event.key === "End") {
                event.preventDefault();
                const target = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : (index + offset + tabs.length) % tabs.length;
                list.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[target]?.focus();
              }
            }} onContextMenu={event => {
              if (!hasMenu(tab)) return;
              event.preventDefault();
              openContextMenu(tab, event.currentTarget, event.clientX, event.clientY);
            }}><span>{title}</span></button>
          <button type="button" className="note-tab-close" aria-label={t("pages.tabs.close", { title: title || t("pages.editor.loading") })}
            onClick={() => { closing.current = { key: tab.key, index }; onClose(tab); }}><X size={14} aria-hidden="true" /></button>
        </div>;
      })}
    </div>}
    {contextMenu && createPortal(<div className="mem-popover-surface note-tab-context-menu" role="menu" aria-label={contextMenuTitle || t("pages.tabs.label")} ref={menuRef} style={{ left: contextMenu.x, top: contextMenu.y }} onKeyDown={event => {
      if (event.key === "Escape") {
        event.preventDefault(); event.stopPropagation(); dismissContextMenu(true);
      } else if (event.key === "Tab") dismissContextMenu(false);
      else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
        const items = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
        if (items.length === 0) return;
        event.preventDefault();
        const current = items.indexOf(document.activeElement as HTMLButtonElement);
        const next = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1
          : event.key === "ArrowDown" ? (current + 1) % items.length : (current - 1 + items.length) % items.length;
        items[next]?.focus();
      }
    }}>
      {canKeepTab(contextMenu.tab) && <button type="button" role="menuitem" ref={menuItemRef} onClick={() => {
        const { tab: target, invoker } = contextMenu;
        setContextMenu(null);
        invoker.focus();
        onKeep?.(target);
      }}>{t("pages.tabs.keep")}</button>}
      {canMoveTab(contextMenu.tab) && onMoveToOtherGroup && <button type="button" role="menuitem" ref={canKeepTab(contextMenu.tab) ? undefined : menuItemRef} onClick={() => {
        const { tab: target, invoker } = contextMenu;
        setContextMenu(null);
        invoker.focus();
        onMoveToOtherGroup(target);
      }}>{moveLabel}</button>}
    </div>, document.body)}
    {onCreate && <button type="button" className="note-tab-create" aria-label={t("pages.overview.newPage")} title={t("pages.overview.newPage")} onClick={onCreate} disabled={createDisabled} ref={createButton}>
      <Plus size={18} aria-hidden="true" />
    </button>}
  </div>;
}
