// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { deleteFileChunks, fetchWebpage, ingestWebpage } from "../../../lib/tauri";
import { SHARE_PREVIEW_APPS, sharePreview as readSharePreview, sharePreviewTitle } from "./sharePreview";
import { getSourceAppFromUrl, sourceAppName, sourceHandleFromUrl, sourceLinkKind, type SourceApp } from "./sourcePresentation";

/** Sites that show the daemon a login screen, never the page. */
const SIGN_IN_APPS: ReadonlySet<SourceApp> = new Set(["gmail", "slack", "x", "threads", "instagram", "xiaohongshu"]);

export interface SavedLink {
  title: string;
  /** The page's text as saved, or "" when only the link was. */
  content: string;
  /** Why only the link was saved. */
  linkOnly?: "signIn" | "unreadable";
  /** False when the link was saved before: that copy is left as it is. */
  created: boolean;
}

/** Site and path, so two unreadable pages of one site are told apart. */
export function linkName(url: string): string {
  try {
    const parsed = new URL(url);
    return `${parsed.hostname.replace(/^www\./, "")}${parsed.pathname.replace(/\/+$/, "")}`.slice(0, 80);
  } catch {
    return url;
  }
}

/** Save a link with its page's title and text, read by the daemon. Sites that
 *  need a sign-in show it a login screen, so only their link and a name are
 *  kept; so is a page that could not be read. */
export async function saveLink(url: string, { label, space, t, language }: {
  label?: string;
  /** Left out, the link goes to the default Space. */
  space?: string | null;
  t: TFunction;
  language?: string;
}): Promise<SavedLink> {
  const app = getSourceAppFromUrl(url);
  const sharePreview = app !== null && SHARE_PREVIEW_APPS.has(app);
  let signIn = app !== null && SIGN_IN_APPS.has(app);
  let title = "";
  let content = "";
  if (!signIn || sharePreview) {
    try {
      const fetched = await fetchWebpage(url);
      if (sharePreview && app) {
        // Only what the site gives link previews; the rest is its sign-in wall.
        const preview = readSharePreview(app, fetched);
        if (preview) {
          const short = sharePreviewTitle(preview.text);
          title = preview.who ? t("sourcePaste.previewTitle", { who: preview.who, text: short }) : short;
          content = preview.who ? t("sourcePaste.previewTitle", { who: preview.who, text: preview.text }) : preview.text;
        }
      } else if (fetched.sign_in) {
        signIn = true;
      } else if (app === "youtube") {
        // YouTube can give a video another video's description, so only its
        // name and channel are kept.
        const name = fetched.title.trim().replace(/\s+-\s+YouTube$/, "");
        const author = fetched.author?.trim();
        if (name && name !== "YouTube") {
          title = author && !name.toLowerCase().includes(author.toLowerCase())
            ? t("sourcePaste.videoByTitle", { title: name, author })
            : name;
          content = title;
        }
      } else {
        title = fetched.title.trim();
        content = fetched.content.trim();
      }
    } catch {
      // Saved as a link below.
    }
  }
  const handle = sourceHandleFromUrl(url);
  const kind = sourceLinkKind(url);
  const appName = app ? sourceAppName(app, language) : "";
  const fallbackTitle = app
    ? handle
      ? t("sourcePaste.accountTitle", { app: appName, handle })
      : t(kind ? `sourcePaste.${kind}Title` : "sourcePaste.linkTitle", { app: appName })
    : linkName(url);
  const savedTitle = title || label || fallbackTitle;
  let created = true;
  try {
    await ingestWebpage({ url, title: savedTitle, content: content || url, create_only: true, ...(space === undefined ? {} : { space }) });
  } catch (error) {
    // Saved before: that copy is the source, and stays when the link goes.
    if ((error instanceof Error ? error.message : error) !== "WEBPAGE_ALREADY_EXISTS") throw error;
    created = false;
  }
  return { title: savedTitle, content, linkOnly: content ? undefined : signIn ? "signIn" : "unreadable", created };
}

export function forgetLink(url: string): Promise<void> {
  return deleteFileChunks("webpage", url);
}
