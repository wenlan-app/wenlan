// SPDX-License-Identifier: AGPL-3.0-only
import { convertFileSrc } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { attachBytesToPage, attachImageUrlToPage, pageAttachmentsDir, resolvePageEmbed, type AttachedFile } from "./tauri";

/**
 * Images, videos and sounds placed in pages live in the pages folder's
 * `_attachments/` and are linked as `![alt](_attachments/name.png)`, the
 * vault-root link Obsidian also reads. This module turns that link into a URL
 * the webview can load and uploads pasted or dropped files.
 */
export const ATTACHMENTS_PREFIX = "_attachments/";

const IMAGE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "heic"]);
const VIDEO_EXTENSIONS = new Set(["mp4", "m4v", "mov", "webm"]);
const AUDIO_EXTENSIONS = new Set(["mp3", "m4a", "wav", "flac", "ogg", "aac"]);

export type AttachmentKind = "image" | "video" | "audio";

let attachmentsDir: string | null = null;
let pending: Promise<string | null> | null = null;
const listeners = new Set<() => void>();

/** Ask once for the attachments folder; later calls share the answer. */
export function primeAttachmentsDir(): Promise<string | null> {
  if (attachmentsDir !== null) return Promise.resolve(attachmentsDir);
  pending ??= Promise.resolve()
    .then(() => pageAttachmentsDir())
    .then((dir) => {
      if (typeof dir !== "string" || !dir) throw new Error("no attachments folder");
      attachmentsDir = dir;
      listeners.forEach((listener) => listener());
      return dir;
    })
    .catch(() => {
      pending = null;
      return null;
    });
  return pending;
}

/** The attachments folder once known, or null. */
export function knownAttachmentsDir(): string | null {
  return attachmentsDir;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  void primeAttachmentsDir();
  return () => listeners.delete(listener);
}

/** Call `listener` when the attachments folder becomes known; does not ask for it. */
export function subscribeAttachmentsDir(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The attachments folder, re-rendering when it becomes known. */
export function useAttachmentsDir(): string | null {
  return useSyncExternalStore(subscribe, knownAttachmentsDir, knownAttachmentsDir);
}

/** For tests: forget the cached folder. */
export function resetAttachmentsDirForTest(dir: string | null = null): void {
  attachmentsDir = dir;
  pending = null;
  listeners.forEach((listener) => listener());
}

function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}

/** The file name an `_attachments/` link points at, or null for any other link. */
export function attachmentName(src: string | undefined | null): string | null {
  if (!src) return null;
  let link = src.trim();
  if (link.startsWith("<") && link.endsWith(">")) link = link.slice(1, -1);
  if (!link.startsWith(ATTACHMENTS_PREFIX)) return null;
  let name = link.slice(ATTACHMENTS_PREFIX.length);
  try {
    name = decodeURIComponent(name);
  } catch {
    return null;
  }
  if (!name || name.startsWith(".") || /[/\\]/.test(name)) return null;
  return name;
}

export function attachmentKind(name: string): AttachmentKind | null {
  const extension = extensionOf(name);
  if (IMAGE_EXTENSIONS.has(extension)) return "image";
  if (VIDEO_EXTENSIONS.has(extension)) return "video";
  if (AUDIO_EXTENSIONS.has(extension)) return "audio";
  return null;
}

/** The name shown with a sound, which looks like any other: its own words, or its file name without what Wenlan added. */
export function soundName(alt: string, file: string): string {
  const base = file.split("/").pop() ?? file;
  if (alt && alt !== base) return alt;
  return base.replace(/\.[^.]*$/, "").replace(/-(?=\d*[a-f])[0-9a-f]{10}$/, "").replace(/[-_]+/g, " ").trim() || base;
}

/** The webview URL for an `_attachments/` link, or null when it is not one. */
export function attachmentUrl(src: string | undefined | null, dir = attachmentsDir): string | null {
  const name = attachmentName(src);
  if (!name || !dir || !attachmentKind(name)) return null;
  const separator = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  const base = dir.endsWith(separator) ? dir : `${dir}${separator}`;
  return convertFileSrc(`${base}${name}`);
}

/** A video URL that starts at its first frame, so WebKit paints a still before play. */
export function videoSource(url: string): string {
  return url.includes("#") ? url : `${url}#t=0.1`;
}

/** Whether a dropped or pasted file is one a page can show. */
export function isAttachableFile(file: File): boolean {
  return attachmentKind(uploadName(file)) !== null;
}

function mimeExtension(type: string): string {
  switch (type) {
    case "image/jpeg": return "jpg";
    case "image/svg+xml": return "svg";
    case "video/quicktime": return "mov";
    case "audio/mpeg": return "mp3";
    case "audio/mp4":
    case "audio/x-m4a": return "m4a";
    case "audio/x-wav":
    case "audio/wave": return "wav";
    case "audio/x-flac": return "flac";
    default: return type.split("/")[1] ?? "";
  }
}

/** A name with an extension the daemon accepts, for pasted files named "image.png" or nothing. */
export function uploadName(file: File): string {
  if (file.name && attachmentKind(file.name)) return file.name;
  const stem = file.type.startsWith("video/") ? "video" : file.type.startsWith("audio/") ? "sound" : "pasted-image";
  return `${stem}.${mimeExtension(file.type)}`;
}

/** Copy one pasted or dropped file into the pages folder. */
export async function uploadAttachment(file: File): Promise<AttachedFile> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  return attachBytesToPage(uploadName(file), bytes);
}

/** Download an image a paste names only by its web address into the pages folder. */
export function uploadImageUrl(url: string): Promise<AttachedFile> {
  return attachImageUrlToPage(url);
}

/** An Obsidian embed, `![[name]]` or `![[name|300]]`, that shows an image, video or sound. */
export interface MediaEmbed {
  /** The file as written, without `|size` or `#anchor`; may carry a folder. */
  readonly name: string;
  readonly kind: AttachmentKind;
  /** `|300` or `|300x200` sets the width in pixels. */
  readonly width?: number;
  /** Any other `|text` is the image's alt text. */
  readonly alt: string;
}

/** Reads the inside of `![[...]]`; null when it is not an image, video or sound. */
export function parseMediaEmbed(inner: string): MediaEmbed | null {
  const [target, ...rest] = inner.split("|");
  const name = target.split("#")[0].trim();
  if (!name || name.startsWith(".")) return null;
  const kind = attachmentKind(name.split("/").pop() ?? name);
  if (!kind) return null;
  const option = rest.join("|").trim();
  const size = /^(\d{1,4})(?:x\d{1,4})?$/.exec(option);
  return {
    name,
    kind,
    ...(size ? { width: Number(size[1]) } : {}),
    alt: size || !option ? (name.split("/").pop() ?? name) : option,
  };
}

/** `![[...]]` in running text. */
export const MEDIA_EMBED = /!\[\[([^\]\n]+)\]\]/g;

const embedPaths = new Map<string, string | null>();
const embedLookups = new Set<string>();
// Found before this opening of the page. The file may have moved since, so it
// is looked for once more; the known place is used until the answer comes.
const embedsToCheck = new Set<string>();
let embedAnswers = 0;
const embedKey = (embed: MediaEmbed, pageId?: string | null) => `${pageId ?? ""}\u0000${embed.name}`;

/**
 * The webview URL for an embed on page `pageId`. The daemon finds the file
 * anywhere in the pages folder the way Obsidian does; until it answers, when
 * it finds nothing, or with no page, a bare name falls back to
 * `_attachments/<name>`. Listeners of {@link subscribeAttachmentsDir} hear
 * when an answer arrives.
 */
export function mediaEmbedUrl(embed: MediaEmbed, pageId?: string | null): string | null {
  const key = embedKey(embed, pageId);
  const resolved = embedPaths.get(key);
  if ((resolved === undefined || embedsToCheck.has(key)) && !embedLookups.has(key)) {
    embedLookups.add(key);
    embedsToCheck.delete(key);
    void resolvePageEmbed(embed.name, pageId)
      .then((path) => { embedPaths.set(key, typeof path === "string" && path ? path : null); })
      .catch(() => { if (!resolved) embedPaths.set(key, null); })
      .finally(() => {
        embedLookups.delete(key);
        embedAnswers += 1;
        listeners.forEach((listener) => listener());
      });
  }
  if (resolved) return convertFileSrc(resolved);
  if (embed.name.includes("/")) return null;
  return attachmentUrl(`${ATTACHMENTS_PREFIX}${encodeURIComponent(embed.name)}`);
}

/** The daemon looked for this embed and it is in no folder. */
export function mediaEmbedIsMissing(embed: MediaEmbed, pageId?: string | null): boolean {
  return embedPaths.get(embedKey(embed, pageId)) === null;
}

/** This page's embeds, or only `embed`, are looked for again: call it where the
 *  page opens. Other open pages keep their answers. */
export function lookAgainForEmbeds(pageId?: string | null, embed?: MediaEmbed | null): void {
  const page = `${pageId ?? ""}\u0000`;
  for (const [key, path] of embedPaths) {
    if (embed ? key !== embedKey(embed, pageId) : !key.startsWith(page)) continue;
    if (path === null) embedPaths.delete(key);
    else embedsToCheck.add(key);
  }
}

/** Re-renders when the daemon answers where an embed is. */
export function useEmbedAnswers(): void {
  useSyncExternalStore(subscribe, () => embedAnswers, () => embedAnswers);
}

/** For tests: forget resolved embeds. */
export function resetMediaEmbedsForTest(): void {
  embedPaths.clear();
  embedLookups.clear();
  embedsToCheck.clear();
}
