// SPDX-License-Identifier: AGPL-3.0-only
//
// A page's pictures inside its look (UX-LOOK-8). The look's frame cannot load
// anything, so the app reads each picture the page keeps in its pages folder
// and hands it in as a data: URL. A picture that cannot be read, is not an
// image, or is too big gets an empty url and the look shows its alt text.

import { convertFileSrc } from "@tauri-apps/api/core";
import { attachmentUrl, ATTACHMENTS_PREFIX } from "../../../../lib/pageAttachments";
import { namesFiles } from "../../../../lib/materialCards";
import { listPageFiles, resolvePageEmbed, showPageFile, type LookData } from "../../../../lib/tauri";

/** Largest picture handed to a look. */
export const LOOK_IMAGE_MAX_BYTES = 4 * 1024 * 1024;
/** Largest total of pictures one look gets. */
export const LOOK_IMAGES_MAX_BYTES = 12 * 1024 * 1024;

/** The only URLs a picture may carry into the frame. */
export const LOOK_IMAGE_URL = /^data:image\/[a-z0-9.+-]+;base64,[A-Za-z0-9+/=]*$/;

export interface LookImageReader {
  /** A URL the app's own webview can fetch for `src`, or null. */
  locate: (src: string, pageId: string) => Promise<string | null>;
  fetchBlob: (url: string) => Promise<Blob>;
}

const defaultReader: LookImageReader = {
  async locate(src, pageId) {
    if (src.startsWith(ATTACHMENTS_PREFIX)) {
      const direct = attachmentUrl(src);
      if (direct) return direct;
    }
    let name = src;
    try { name = decodeURIComponent(src); } catch { /* keep as written */ }
    const path = await resolvePageEmbed(name, pageId);
    return typeof path === "string" && path ? convertFileSrc(path) : null;
  },
  async fetchBlob(url) {
    const response = await fetch(url);
    if (!response.ok) throw new Error(`picture ${response.status}`);
    return response.blob();
  },
};

function blobToDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : "");
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

const urlSize = (url: string) => Math.floor(((url.length - url.indexOf(",") - 1) * 3) / 4);

/** What `work` gives, or `late` when it is not there by `until`. */
function inTime<T>(work: Promise<T>, until: number, late: T): Promise<T> {
  if (until === Infinity) return work;
  return Promise.race([work, new Promise<T>((resolve) => setTimeout(() => resolve(late), Math.max(0, until - Date.now())))]);
}

/** A data: URL for each picture in turn, empty when it cannot be shown or `room` is used up. */
async function pictureUrls(places: (() => Promise<string | null>)[], fetchBlob: LookImageReader["fetchBlob"], room: number, until = Infinity): Promise<string[]> {
  let total = 0;
  const urls: string[] = [];
  // One at a time, so the total cap holds and a page full of pictures does
  // not read them all at once.
  for (const place of places) {
    let url = "";
    try {
      const located = total < room && Date.now() < until ? await inTime(place(), until, null) : null;
      if (located) {
        const blob = await inTime(fetchBlob(located), until, null);
        if (blob?.type.startsWith("image/") && blob.size <= LOOK_IMAGE_MAX_BYTES && total + blob.size <= room) {
          const read = await blobToDataUrl(blob);
          if (LOOK_IMAGE_URL.test(read)) {
            url = read;
            total += blob.size;
          }
        }
      }
    } catch {
      url = "";
    }
    urls.push(url);
  }
  return urls;
}

/** `data` with each picture's `url` filled in, or empty when it cannot be. */
export async function withLookImages(data: LookData, reader: LookImageReader = defaultReader): Promise<LookData> {
  const images = data.page.images ?? [];
  if (images.length === 0) return data;
  const urls = await pictureUrls(images.map((image) => () => reader.locate(image.src, data.page.id)), reader.fetchBlob, LOOK_IMAGES_MAX_BYTES);
  return { ...data, page: { ...data.page, images: images.map((image, i) => ({ ...image, url: urls[i] })) } };
}

export interface LookFileReader {
  list: typeof listPageFiles;
  show: typeof showPageFile;
  fetchBlob: LookImageReader["fetchBlob"];
}

const defaultFileReader: LookFileReader = {
  list: (pageId) => listPageFiles(pageId),
  show: async (pageId, path) => {
    const place = await showPageFile(pageId, path);
    return place && convertFileSrc(place);
  },
  fetchBlob: defaultReader.fetchBlob,
};

/** Longest a look waits for the original files, so a slow disk never holds it up. */
export const LOOK_FILES_WAIT_MS = 3_000;

/** Whether a look asks for the files; the others need not wait for them. */
export const asksForFiles = (html: string) => /\bfiles\b/.test(html);

/**
 * `data` with the original files the page names (UX-LOOK-11). `wanted` is false
 * for a look that names sites: neither a file nor whether it is here may get there.
 */
export async function withLookFiles(data: LookData, wanted: boolean, reader: LookFileReader = defaultFileReader): Promise<LookData> {
  if (!wanted || !namesFiles(data.page.text)) return { ...data, page: { ...data.page, files: [] } };
  const until = Date.now() + LOOK_FILES_WAIT_MS;
  const files = await inTime(reader.list(data.page.id).catch(() => []), until, []);
  const used = (data.page.images ?? []).reduce((sum, image) => sum + (image.url ? urlSize(image.url) : 0), 0);
  const shown = files.filter((file) => file.kind === "image" && (file.state === "ok" || file.state === "changed"));
  const urls = await pictureUrls(shown.map((file) => () => reader.show(data.page.id, file.path)), reader.fetchBlob, LOOK_IMAGES_MAX_BYTES - used, until);
  return {
    ...data,
    page: {
      ...data.page,
      files: files.map((file) => ({
        name: file.card,
        path: file.path,
        kind: file.kind,
        state: file.state,
        said: file.said ?? "",
        url: urls[shown.indexOf(file)] ?? "",
      })),
    },
  };
}
