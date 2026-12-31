// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, Fragment, useContext, useMemo, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { showPageFile, type PageFile, type PageFileState } from "../../../lib/tauri";
import { fileNames, mediaKind } from "../../../lib/materialCards";
import { videoSource } from "../../../lib/pageAttachments";
import { Button } from "../settings/primitives";
import "./MaterialCard.css";

export interface PageFilesValue {
  pageId: string;
  files: ReadonlyMap<string, PageFile>;
  /** Absent when the reader cannot settle anything here. */
  onOpen?: (files: PageFile[]) => void;
  onTrackAgain?: (files: PageFile[]) => void;
  /** Open another page at one of its cards. */
  onOpenCard?: (pageId: string, card: string) => void;
}

/** The originals of the page being read; null wherever a page is only previewed. */
export const PageFilesContext = createContext<PageFilesValue | null>(null);

export const needsALook = (file: PageFile) => file.state === "changed" || file.state === "missing";

/** Whether the original can be shown: a picture, a video or a sound. */
export const isShowable = (path: string) => mediaKind(path) !== null;

/** The original itself, or one file of a folder; nothing when it cannot be shown. */
export function PageFileMedia({ pageId, path, name, label, play, onPlay }: {
  pageId: string;
  path: string;
  name?: string;
  label: string;
  /** Start by itself, because the person just pressed its name. */
  play?: boolean;
  onPlay?: () => void;
}) {
  const [failed, setFailed] = useState(false);
  const kind = mediaKind(name ?? path);
  const source = useQuery({
    queryKey: ["page-file-shown", pageId, path, name ?? null],
    queryFn: () => showPageFile(pageId, path, name ?? null),
    enabled: kind !== null,
    retry: false,
  });
  if (!kind || !source.data || failed) return null;
  const url = convertFileSrc(source.data);
  const onError = () => setFailed(true);
  if (kind === "image") return <img src={url} alt={label} loading="lazy" decoding="async" onError={onError} />;
  return kind === "video"
    ? <video src={videoSource(url)} controls autoPlay={play} onPlay={onPlay} preload="metadata" aria-label={label} onError={onError} />
    : <audio src={url} controls autoPlay={play} onPlay={onPlay} preload="metadata" aria-label={label} onError={onError} />;
}

/** The state a card shows is the one of its originals that matters most. */
const ORDER = ["missing", "changed", "unreadable", "not_here", "stopped"] as const satisfies readonly PageFileState[];

/** The files of a card that names several, so a press on a name shows that one. */
const CardFilesContext = createContext<{ shown?: string; show: (path: string) => void } | null>(null);

const canShow = (file: PageFile) => (file.state === "ok" || file.state === "changed" || file.state === "stopped") && isShowable(file.path);

/** One file of a card, by its name; a button when pressing it shows or plays it. */
export function MaterialFile({ path, children }: { path: string; children?: React.ReactNode }) {
  const { t } = useTranslation();
  const file = useContext(PageFilesContext)?.files.get(path);
  const card = useContext(CardFilesContext);
  const state = file && file.state !== "ok" ? file.state : undefined;
  const title = state && t(`pageFiles.state.${state}`);
  const words = title ? <>{children}<span className="sr-only"> {title}</span></> : children;
  if (!card || !file || !canShow(file)) return <span className="material-card__file" data-state={state} title={title}>{words}</span>;
  return <button
    type="button"
    className="material-card__file"
    data-state={state}
    data-plays={mediaKind(path) === "image" ? undefined : ""}
    title={title}
    aria-pressed={card.shown === path}
    onClick={() => card.show(path)}
  >{words}</button>;
}

/** A press that does not also follow a link the file's name stands in. */
const only = (run: () => void) => (event: React.MouseEvent) => {
  event.preventDefault();
  event.stopPropagation();
  run();
};

/** What there is to say about a file the page's own text names, right after its name; nothing while it is fine. */
export function TextFileState({ path }: { path: string }) {
  const { t } = useTranslation();
  const page = useContext(PageFilesContext);
  const file = page?.files.get(path);
  if (!page || !file) return null;
  // What this page says itself already stands in its text.
  const dropped = file.said ? undefined : file.dropped;
  const elsewhere = dropped?.on && <span className="text-file-state" data-state="dropped">
    {t(dropped.reason ? "pageFiles.droppedIn" : "pageFiles.droppedInOnly", { page: dropped.on.title, reason: dropped.reason })}
    {dropped.picked && page.onOpenCard && <>{" "}<button type="button" onClick={only(() => page.onOpenCard?.(dropped.on!.page_id, dropped.picked!))}>{t("pageFiles.seePicked")}</button></>}
  </span>;
  if (file.state === "ok" || file.state === "not_here") return elsewhere || null;
  const press = needsALook(file)
    ? page.onOpen && { label: t(file.state === "missing" ? "pageFiles.find" : "pageFiles.look"), run: () => page.onOpen?.([file]) }
    : file.state === "stopped" && page.onTrackAgain && { label: t("pageFiles.trackAgain"), run: () => page.onTrackAgain?.([file]) };
  return <><span className="text-file-state" data-state={file.state}>
    {t(`pageFiles.state.${file.state}`)}
    {press && <>{" "}<button type="button" aria-label={`${press.label}: ${fileNames([path])[0]}`} onClick={only(press.run)}>{press.label}</button></>}
  </span>{elsewhere}</>;
}

interface CardShown { cover: boolean; paths: string[]; dropped: boolean }

/** A card; another page's, or one for other files, starts without what was pressed on this one. */
export function MaterialCard({ card, children }: { card: CardShown; children?: React.ReactNode }) {
  const pageId = useContext(PageFilesContext)?.pageId;
  return <Card key={JSON.stringify([pageId, card.paths])} card={card}>{children}</Card>;
}

function Card({ card, children }: { card: CardShown; children?: React.ReactNode }) {
  const { t } = useTranslation();
  const page = useContext(PageFilesContext);
  const files = card.paths.flatMap((path) => page?.files.get(path) ?? []);
  const state = ORDER.find((one) => files.some((file) => file.state === one));
  const [picked, setPicked] = useState<{ path: string; press: number; play: boolean } | null>(null);
  const pickedFile = files.find((file) => file.path === picked?.path && canShow(file));
  const there = pickedFile ?? (card.cover ? undefined : files.find(canShow));
  const shown = there?.path;
  const cardFiles = useMemo(() => (card.paths.length > 1 ? {
    shown,
    // A second press brings the card's own picture back.
    show: (path: string) => setPicked((now) => (now?.path === path && card.cover ? null : { path, press: (now?.press ?? 0) + 1, play: true })),
  } : null), [card.paths.length, card.cover, shown]);
  const notChecked = files.reduce((sum, file) => sum + (file.not_checked ?? 0), 0);
  const toSettle = files.filter(needsALook);
  const alsoIn = [...new Map(files.flatMap((file) => file.also_in ?? []).map((use) => [use.page_id, use])).values()];
  // Its own "Dropped" line is among the children; this is what another page says.
  const dropped = card.dropped ? undefined : files.find((file) => file.dropped?.on)?.dropped;
  return <div className="material-card" data-state={state} data-dropped={card.dropped ? "here" : dropped && "elsewhere"}>
    {page && there && <div className="material-card__cover material-card__cover--file">
      <PageFileMedia
        // Each press starts it anew: one that is already there does not start by itself.
        key={pickedFile ? `${there.path} ${picked?.press}` : there.path}
        pageId={page.pageId}
        path={there.path}
        label={cardFiles ? fileNames(card.paths)[card.paths.indexOf(there.path)] : there.card}
        play={Boolean(pickedFile && picked?.play)}
        onPlay={() => setPicked((now) => (now?.play ? { ...now, play: false } : now))}
      />
    </div>}
    <CardFilesContext.Provider value={cardFiles}>{children}</CardFilesContext.Provider>
    {alsoIn.length > 0 && <p className="material-card__also">
      {t("pageFiles.alsoIn")}{" "}
      {alsoIn.map((use, index) => <Fragment key={use.page_id}>
        {index > 0 && t("pageFiles.alsoInNext")}
        {page?.onOpenCard
          ? <button type="button" onClick={() => page.onOpenCard?.(use.page_id, use.card)}>{use.title}</button>
          : use.title}
      </Fragment>)}
    </p>}
    {dropped && <div className="material-card__state material-card__state--dropped">
      <span className="material-card__state-text">
        {dropped.reason ? t("pageFiles.dropped", { reason: dropped.reason }) : t("pageFiles.droppedOnly")}
      </span>
      {dropped.on && dropped.picked && page?.onOpenCard && <Button
        size="sm"
        variant="primary"
        onClick={() => page.onOpenCard?.(dropped.on!.page_id, dropped.picked!)}
      >{t("pageFiles.seePicked")}</Button>}
    </div>}
    {state && <div className="material-card__state">
      <span className="material-card__state-text">{t(`pageFiles.state.${state}`)}</span>
      {toSettle.length > 0 && page?.onOpen && <Button size="sm" variant="primary" onClick={() => page.onOpen?.(toSettle)}>
        {t(state === "missing" ? "pageFiles.find" : "pageFiles.look")}
      </Button>}
      {state === "stopped" && page?.onTrackAgain && <Button
        size="sm"
        variant="ghost"
        onClick={() => page.onTrackAgain?.(files.filter((file) => file.state === "stopped"))}
      >{t("pageFiles.trackAgain")}</Button>}
    </div>}
    {notChecked > 0 && <p className="material-card__limit">{t("pageFiles.notChecked", { count: notChecked })}</p>}
  </div>;
}
