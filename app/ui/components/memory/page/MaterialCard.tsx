// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, useContext, useState } from "react";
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

export function MaterialCard({ card, children }: { card: { cover: boolean; paths: string[] }; children?: React.ReactNode }) {
  const { t } = useTranslation();
  const page = useContext(PageFilesContext);
  const files = card.paths.flatMap((path) => page?.files.get(path) ?? []);
  const state = ORDER.find((one) => files.some((file) => file.state === one));
  const there = files.find((file) => (file.state === "ok" || file.state === "changed" || file.state === "stopped") && isShowable(file.path));
  const notChecked = files.reduce((sum, file) => sum + (file.not_checked ?? 0), 0);
  const toSettle = files.filter(needsALook);
  return <div className="material-card" data-state={state}>
    {!card.cover && page && there && <div className="material-card__cover">
      <PageFileMedia pageId={page.pageId} path={there.path} label={there.card} />
    </div>}
    {children}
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
