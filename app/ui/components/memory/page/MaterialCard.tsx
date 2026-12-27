// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, Fragment, useContext, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { showPageFile, type PageFile, type PageFileState } from "../../../lib/tauri";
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

const mediaKind = (name: string): "image" | "video" | "audio" | null => {
  const extension = name.split(".").pop()?.toLowerCase() ?? "";
  if (["png", "jpg", "jpeg", "gif", "webp", "avif", "heic"].includes(extension)) return "image";
  if (["mp4", "m4v", "mov", "webm"].includes(extension)) return "video";
  if (["mp3", "m4a", "wav", "flac", "ogg", "aac"].includes(extension)) return "audio";
  return null;
};

/** Whether the original can be shown: a picture, a video or a sound. */
export const isShowable = (path: string) => mediaKind(path) !== null;

/** The original itself, or one file of a folder; nothing when it cannot be shown. */
export function PageFileMedia({ pageId, path, name, label }: { pageId: string; path: string; name?: string; label: string }) {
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
    ? <video src={videoSource(url)} controls preload="metadata" aria-label={label} onError={onError} />
    : <audio src={url} controls preload="metadata" aria-label={label} onError={onError} />;
}

/** The state a card shows is the one of its originals that matters most. */
const ORDER = ["missing", "changed", "unreadable", "not_here", "stopped"] as const satisfies readonly PageFileState[];

export function MaterialCard({ card, children }: { card: { cover: boolean; paths: string[]; dropped: boolean }; children?: React.ReactNode }) {
  const { t } = useTranslation();
  const page = useContext(PageFilesContext);
  const files = card.paths.flatMap((path) => page?.files.get(path) ?? []);
  const state = ORDER.find((one) => files.some((file) => file.state === one));
  const there = files.find((file) => (file.state === "ok" || file.state === "changed" || file.state === "stopped") && isShowable(file.path));
  const toSettle = files.filter(needsALook);
  const alsoIn = [...new Map(files.flatMap((file) => file.also_in ?? []).map((use) => [use.page_id, use])).values()];
  // Its own "Dropped" line is among the children; this is what another page says.
  const dropped = card.dropped ? undefined : files.find((file) => file.dropped?.on)?.dropped;
  return <div className="material-card" data-state={state} data-dropped={card.dropped ? "here" : dropped && "elsewhere"}>
    {!card.cover && page && there && <div className="material-card__cover">
      <PageFileMedia pageId={page.pageId} path={there.path} label={there.card} />
    </div>}
    {children}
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
  </div>;
}
