// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  findPageFile,
  getPage,
  listPageFiles,
  settlePageFile,
  updatePage,
  type Page,
  type PageFile,
} from "../../../lib/tauri";
import { coverOf, headingOf, isFullPath, namesFiles, typedPath, withNewPath } from "../../../lib/materialCards";
import { MarkdownImage } from "../ContentRenderer";
import type { MaterialGrids } from "../editor/materialCardsEditing";
import { Button } from "../settings/primitives";
import { isShowable, needsALook, PageFileMedia, PageFilesContext, TextFileState, type PageFilesValue } from "./MaterialCard";
import "./NoteReviewNotice.css";
import "./BasisDiffDialog.css";

/**
 * Follows the original files a page names while it is read: its cards and its
 * text show each file's state, one line above says how many need a look, and
 * the dialog settles them one after another. A page that names none asks for
 * nothing.
 */
export function PageFiles({ page, onEdit, beforeChange, onOpenCard, grids, textFiles, renderCards, children }: {
  page: Page;
  /** Edit what names this path; absent when the reader cannot change this page. */
  onEdit?: (path: string) => void;
  /** Save what is still being typed, before a card gets its file's new place; false when that failed. */
  beforeChange?: () => Promise<boolean>;
  /** Open another page at one of its cards. */
  onOpenCard?: PageFilesValue["onOpenCard"];
  /** The cards the open editor shows, drawn here so they share this page's files. */
  grids?: MaterialGridStore;
  renderCards?: (markdown: string) => React.ReactNode;
  /** The files the open editor's text names, whose state is drawn after each. */
  textFiles?: MaterialGridStore;
  children: React.ReactNode;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const hasFiles = namesFiles(page.content);
  const { data } = useQuery({
    queryKey: ["page-files", page.id, page.version],
    queryFn: () => listPageFiles(page.id),
    enabled: hasFiles,
    // The person may have just changed a file in another window.
    staleTime: 0,
    refetchOnWindowFocus: true,
    // Typing on this page keeps the states shown; another page starts without any.
    placeholderData: (before, query) => (query?.queryKey[1] === page.id ? before : undefined),
    retry: false,
  });
  const files = hasFiles ? data : undefined;
  // The files as they stood when the dialog opened, so settling one does not move the step.
  const [queue, setQueue] = useState<PageFile[] | null>(null);
  const [failed, setFailed] = useState(false);
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["page-files", page.id] });
  const canSettle = Boolean(onEdit);

  const value = useMemo<PageFilesValue>(() => ({
    pageId: page.id,
    files: new Map((files ?? []).map((file) => [file.path, file])),
    onOpenCard,
    ...(canSettle ? {
      onOpen: setQueue,
      onTrackAgain: (stopped) => {
        setFailed(false);
        void Promise.all(stopped.map((file) => settlePageFile(page.id, file.path, "fine")))
          .catch(() => setFailed(true))
          .finally(() => { void queryClient.invalidateQueries({ queryKey: ["page-files", page.id] }); });
      },
    } : {}),
  }), [files, page.id, canSettle, queryClient, onOpenCard]);
  const toSettle = (files ?? []).filter(needsALook);

  return <PageFilesContext.Provider value={value}>
    {canSettle && toSettle.length > 0 && <div className="note-review-notice note-review-notice--attention" role="status">
      <span className="note-review-notice__summary">{t("pageFiles.notice", { count: toSettle.length })}</span>
      <button type="button" className="note-review-notice__button" onClick={() => setQueue(toSettle)}>
        {t(toSettle.length === 1 ? "pageFiles.show_one" : "pageFiles.show")}
      </button>
    </div>}
    {failed && <p className="note-review-notice__message" role="alert">{t("pageFiles.failed")}</p>}
    {children}
    {grids && renderCards && <EditorCards grids={grids} renderCards={renderCards} />}
    {textFiles && <EditorCards grids={textFiles} renderCards={(path) => <TextFileState path={path} />} />}
    {queue && onEdit && <PageFilesDialog page={page} queue={queue} onChanged={refresh} beforeChange={beforeChange} onEdit={onEdit} onClose={() => setQueue(null)} />}
  </PageFilesContext.Provider>;
}

/** The places in the open editor where cards are drawn, and their Markdown. */
export interface MaterialGridStore extends MaterialGrids {
  subscribe(listener: () => void): () => void;
  snapshot(): ReadonlyMap<HTMLElement, string>;
}

export function createMaterialGridStore(): MaterialGridStore {
  let shown: ReadonlyMap<HTMLElement, string> = new Map();
  const listeners = new Set<() => void>();
  const set = (next: ReadonlyMap<HTMLElement, string>) => {
    shown = next;
    // The editor calls while it draws, which can be while React renders.
    queueMicrotask(() => listeners.forEach((listener) => listener()));
  };
  return {
    show: (container, markdown) => {
      if (shown.get(container) !== markdown) set(new Map(shown).set(container, markdown));
    },
    hide: (container) => set(new Map([...shown].filter(([one]) => one !== container))),
    subscribe: (listener) => {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    snapshot: () => shown,
  };
}

const keys = new WeakMap<HTMLElement, string>();
let nextKey = 0;
const keyOf = (container: HTMLElement) => {
  if (!keys.has(container)) keys.set(container, String(nextKey++));
  return keys.get(container)!;
};

function EditorCards({ grids, renderCards }: { grids: MaterialGridStore; renderCards: (markdown: string) => React.ReactNode }) {
  const shown = useSyncExternalStore(grids.subscribe, grids.snapshot);
  return <>{[...shown].map(([container, markdown]) => createPortal(renderCards(markdown), container, keyOf(container)))}</>;
}

class NothingThere extends Error {}

function PageFilesDialog({ page, queue, onChanged, beforeChange, onEdit, onClose }: {
  page: Page;
  queue: PageFile[];
  onChanged: () => Promise<unknown>;
  beforeChange?: () => Promise<boolean>;
  onEdit: (path: string) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const titleId = useId();
  const panelRef = useRef<HTMLDivElement>(null);
  const [index, setIndex] = useState(0);
  const [doing, setDoing] = useState<"fine" | "stop" | "use" | null>(null);
  const [failed, setFailed] = useState<"work" | "nothingThere" | null>(null);
  const [typed, setTyped] = useState("");
  const file = queue[index];
  const missing = file.state === "missing";
  const found = useQuery({
    queryKey: ["page-file-found", page.id, file.path],
    queryFn: () => findPageFile(page.id, file.path),
    enabled: missing,
    staleTime: 0,
    gcTime: 0,
    retry: false,
  });
  const place = found.data?.[0] ?? null;

  useEffect(() => {
    // Return focus to whatever opened the dialog once it closes.
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panelRef.current?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, []);

  const run = async (what: "fine" | "stop" | "use", work: () => Promise<unknown>) => {
    // The pressed button turns off, and keys must keep reaching the dialog.
    panelRef.current?.focus();
    setDoing(what);
    setFailed(null);
    try {
      await work();
      if (index + 1 >= queue.length) onClose();
      else {
        setIndex(index + 1);
        setTyped("");
      }
    } catch (error) {
      setFailed(error instanceof NothingThere ? "nothingThere" : "work");
    } finally {
      setDoing(null);
      void onChanged();
    }
  };
  const settle = (action: "fine" | "stop") => run(action, () => settlePageFile(page.id, file.path, action));
  const use = (path: string) => run("use", async () => {
    if (!isFullPath(path) || !(await findPageFile(page.id, file.path, path)).length) throw new NothingThere();
    if (beforeChange && !await beforeChange()) throw new Error("the person's own text is not saved yet");
    const latest = await getPage(page.id, "explicit");
    const content = latest && withNewPath(latest.content, file.path, path);
    if (!latest || !content) throw new Error("the page does not name the file");
    const saved = await updatePage({
      id: latest.id,
      content,
      expectedVersion: latest.version,
      callerId: "wenlan-app",
      operationId: globalThis.crypto.randomUUID(),
    });
    if (saved.outcome !== "saved") throw new Error("not saved");
    await queryClient.invalidateQueries({ queryKey: ["page", page.id] });
  });

  const cover = coverOf(page.content, file.path);
  const onCard = headingOf(page.content, file.path) !== null;
  const names = file.changed_files ?? [];
  const shownName = names.find(isShowable);
  return createPortal(
    <div
      className="basis-diff-backdrop"
      onClick={(event) => {
        // A click in a portal still bubbles through React to the page, which opens the editor.
        event.stopPropagation();
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="basis-diff-panel"
        onKeyDown={(event) => {
          event.stopPropagation();
          if (event.key === "Escape") {
            event.preventDefault();
            onClose();
            return;
          }
          if (event.key !== "Tab") return;
          const controls = Array.from(
            panelRef.current?.querySelectorAll<HTMLElement>("button:not(:disabled), input, video, audio") ?? [],
          );
          const first = controls[0];
          const last = controls[controls.length - 1];
          if (event.shiftKey && (document.activeElement === first || document.activeElement === panelRef.current)) {
            event.preventDefault();
            last?.focus();
          } else if (!event.shiftKey && document.activeElement === last) {
            event.preventDefault();
            first?.focus();
          }
        }}
      >
        <div className="page-files-dialog__head">
          <h2 id={titleId} className="basis-diff__title">{file.card}</h2>
          {queue.length > 1 && <span className="page-files-dialog__step">
            {t("pageFiles.step", { index: index + 1, total: queue.length })}
          </span>}
          <Button variant="ghost" size="sm" aria-label={t("pageFiles.close")} onClick={onClose}>×</Button>
        </div>
        {!missing && <div className="page-files-dialog__sides" key={file.path}>
          {cover && <figure>
            <MarkdownImage src={cover.src} embed={cover.embed} alt={t("pageFiles.before")} />
            <figcaption>{t("pageFiles.before")}</figcaption>
          </figure>}
          <figure>
            <PageFileMedia pageId={page.id} path={file.path} name={shownName} label={t("pageFiles.now")} />
            <figcaption>{t("pageFiles.now")}</figcaption>
          </figure>
        </div>}
        {!missing && !cover && isShowable(shownName ?? file.path) && <p className="basis-diff__status">{t("pageFiles.noBefore")}</p>}
        {!missing && <p className="page-files-dialog__path">
          {names.join(", ") || file.path}
        </p>}
        {missing && (found.isPending
          ? <p className="basis-diff__status" role="status">{t("pageFiles.looking")}</p>
          : place
            ? <>
                <p className="basis-diff__status" role="status">{t("pageFiles.foundHere")}</p>
                <p className="page-files-dialog__path">{place}</p>
              </>
            : <>
                <p className="basis-diff__status" role="status">{t("pageFiles.whereNow")}</p>
                <input
                  className="page-files-dialog__input"
                  aria-label={t("pageFiles.newPath")}
                  placeholder={file.path}
                  value={typed}
                  spellCheck={false}
                  onChange={(event) => setTyped(event.target.value)}
                />
              </>)}
        {failed && <p className="basis-diff__status" role="alert">
          {t(failed === "nothingThere" ? "pageFiles.nothingThere" : "pageFiles.failed")}
        </p>}
        <div className="basis-diff__actions">
          <Button variant="ghost" loading={doing === "stop"} disabled={doing !== null} onClick={() => void settle("stop")}>
            {t("pageFiles.stop")}
          </Button>
          {!missing && <Button variant="secondary" disabled={doing !== null} onClick={() => { onClose(); onEdit(file.path); }}>
            {t(onCard ? "pageFiles.edit" : "pageFiles.editText")}
          </Button>}
          {missing
            ? <Button
                variant="primary"
                loading={doing === "use"}
                disabled={doing !== null || !(place ?? typed.trim())}
                onClick={() => void use(place ?? typedPath(typed))}
              >{t("pageFiles.use")}</Button>
            : <Button variant="primary" loading={doing === "fine"} disabled={doing !== null} onClick={() => void settle("fine")}>
                {t("pageFiles.stillFine")}
              </Button>}
        </div>
      </div>
    </div>,
    document.body,
  );
}

export default PageFiles;
