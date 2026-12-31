// SPDX-License-Identifier: AGPL-3.0-only
// "About you" (UX-YOU-4): the person's page of facts about themself. It looks
// and types like any page, and saves as they type. It is not a page of the
// library, so none of a page's sharing, moving or history is here.
import { useCallback, useEffect, useRef, useState } from "react";
import { LockSimple } from "@phosphor-icons/react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { getAboutYou, saveAboutYou, undoAboutYou, type AboutYou, type AboutYouChange } from "../../../lib/tauri";
import { useSaveBeforeLeaving } from "../../../lib/useSaveBeforeLeaving";
import { MarkdownEditor } from "../editor/MarkdownEditor";
import { writerAgentName } from "../sharing/teamPeople";
import "../pages/pageDraftEditor.css";
import "./aboutYou.css";

export const ABOUT_YOU_KEY = ["about-you"] as const;
const SAVE_PAUSE_MS = 700;
/** A line said in a chat shows on the open page without a reload. */
const LOOK_AGAIN_MS = 5_000;

/** Why Wenlan refused, in the words it answers with (`refusal` in wenlan-types). */
export const REFUSALS = {
  tooLong: "That is too long for this page.",
  notAPage: "USER.md in Wenlan's folder is a link, a folder or too long to be this page.",
  notText: "USER.md in Wenlan's folder is not plain text.",
  recordBroken: "about-you.json in Wenlan's folder cannot be read.",
  changedAgain: "That line changed again since.",
  nothingToUndo: "There is nothing to undo on this page.",
} as const;

const REFUSALS_SAID = Object.values(REFUSALS);

/** The reason in the person's language, and nothing for one they can't act on. */
function reasonOf(t: TFunction, error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error);
  const known = (Object.keys(REFUSALS) as (keyof typeof REFUSALS)[]).find((name) => raw.includes(REFUSALS[name]));
  return known ? t(`aboutYou.${known}`) : "";
}

/** As it is written to the file: no spaces left at the ends of lines. */
const tidy = (text: string) => text.split("\n").map((line) => line.trimEnd()).join("\n").replace(/^\n+|\n+$/g, "");

/** What was typed and is not saved yet, with the page it was typed on. Kept
    outside the view, so leaving it while a save fails loses nothing. */
let unsaved: { readonly text: string; readonly base: string } | null = null;
/** A save that got no clear answer. It may have been written, so it is sent
    again as it was before anything typed since. */
let unanswered: { readonly text: string; readonly base: string; readonly id: string } | null = null;
/** One save at a time, whichever view asked. */
let sending: Promise<AboutYou> | null = null;
export function forgetUnsavedAboutYou() { unsaved = null; unanswered = null; sending = null; }

window.addEventListener("beforeunload", (event) => { if (unsaved) event.preventDefault(); });

/** Save what is typed. Answers with the page as it then is. */
function send(waiting: NonNullable<typeof unsaved>): Promise<AboutYou> {
  const once = async (): Promise<AboutYou> => {
    const save = unanswered ??= { ...(unsaved ?? waiting), id: `${Date.now()}-${Math.random()}` };
    try {
      const { page } = await saveAboutYou(save.text, save.base, save.id);
      unanswered = null;
      if (unsaved) unsaved = unsaved.text === save.text ? null : { text: unsaved.text, base: save.text };
      return page;
    } catch (error) {
      // Refused, so it was not written and needn't be sent again as it was.
      if (!REFUSALS_SAID.some((said) => String(error).includes(said))) throw error;
      unanswered = null;
      // What was typed since may be fine.
      if (unsaved && unsaved.text !== save.text) return once();
      throw error;
    }
  };
  sending ??= (async () => {
    const again = unanswered !== null;
    const page = await once();
    return again && unsaved ? once() : page;
  })().finally(() => { sending = null; });
  return sending;
}

/** What an AI tool or Wenlan did last, in one line. The person's own typing needs none. */
function changeLine(t: TFunction, change: AboutYouChange): string | null {
  if (!change.by) return null;
  const who = change.by === "wenlan" ? "Wenlan" : change.by === "unknown" ? t("aboutYou.terminal") : writerAgentName(t, change.by) ?? t("aboutYou.someTool");
  const added = change.added ?? [];
  const removed = change.removed ?? [];
  if (!added.length && !removed.length) return null;
  const did = added.length && removed.length ? "changed" : added.length ? "added" : "removed";
  // Several lines stand on the page already; repeating them all says less.
  const lines = Math.max(added.length, removed.length);
  if (lines > 1) return t(`aboutYou.${did}Lines`, { who, lines });
  return t(`aboutYou.${did}`, { who, added: added[0], removed: removed[0] });
}

/** The same page in two places: a row under Pages, and Settings, which has its own title. */
export function AboutYouView({ onTitle, inSettings = false }: { readonly onTitle?: (title: string) => void; readonly inSettings?: boolean }) {
  const { t } = useTranslation();
  const title = t("aboutYou.title");
  useEffect(() => { onTitle?.(title); }, [title]); // eslint-disable-line react-hooks/exhaustive-deps
  const page = useQuery({ queryKey: ABOUT_YOU_KEY, queryFn: getAboutYou, refetchInterval: LOOK_AGAIN_MS });
  return <section className={`page-draft-editor about-you${inSettings ? " about-you--settings" : ""}`} aria-label={title}>
    <div className="page-draft-editor-axis">
      {!inSettings && <h1 className="page-draft-title">{title}</h1>}
      <p className="about-you-only"><LockSimple aria-hidden="true" size={16} />{t("aboutYou.only")}</p>
      {page.data ? <Facts page={page.data} />
        : page.isError ? <div className="page-draft-notice page-draft-notice-error" role="alert"><span>{t("aboutYou.loadFailed", { reason: reasonOf(t, page.error) }).trim()}</span><button type="button" onClick={() => void page.refetch()}>{t("aboutYou.retry")}</button></div>
          : <p className="about-you-note" role="status">{t("aboutYou.loading")}</p>}
    </div>
  </section>;
}

function Facts({ page }: { readonly page: AboutYou }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  // The editor owns its text. It starts over only when the page changed
  // somewhere else and nothing typed here would be lost.
  const [shown, setShown] = useState(() => ({ text: unsaved?.text ?? page.text, revision: 0 }));
  const [problem, setProblem] = useState<{ readonly kind: "save" | "undo"; readonly reason: string } | null>(null);
  const typed = useRef(shown.text);
  /** The page as this editor last had it, and the version it was; the version
      is empty while the page holds something not shown here yet. */
  const had = useRef({ text: unsaved?.base ?? page.text, version: unsaved ? "" : page.version });
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const composing = useRef(false);

  /** Show the page as it is now, or wait until what is typed here is saved. */
  const take = useCallback((next: AboutYou) => {
    if (unsaved || sending) {
      had.current.version = "";
      return;
    }
    const text = typed.current;
    const same = tidy(next.text) === tidy(text);
    // Blank lines and spaces are tidied in the file, never under the cursor.
    had.current = { text: same ? text : next.text, version: next.version };
    if (same) return;
    typed.current = next.text;
    setShown((before) => ({ text: next.text, revision: before.revision + 1 }));
  }, []);

  const save = useCallback(async (leaving = false) => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    // Half a word waits for its end, unless the tab may be gone by then.
    if (composing.current && !leaving) return;
    if (!unsaved) {
      setProblem((before) => before?.kind === "save" ? null : before);
      const now = client.getQueryData<AboutYou>(ABOUT_YOU_KEY);
      if (now && now.version !== had.current.version) take(now);
      return;
    }
    // Goes on after the page is left, until it is saved.
    const wait = (ms: number) => { timer.current ??= setTimeout(() => void save(), ms); };
    try {
      const next = await send(unsaved);
      // An older read still on its way must not replace what was just saved.
      await client.cancelQueries({ queryKey: ABOUT_YOU_KEY });
      client.setQueryData(ABOUT_YOU_KEY, next);
      setProblem(null);
      const left = unsaved as typeof unsaved;
      had.current.text = left?.base ?? typed.current;
      take(next);
      if (left && document.visibilityState === "hidden") await save(true);
      else if (left) wait(SAVE_PAUSE_MS);
    } catch (error) {
      const reason = reasonOf(t, error);
      setProblem({ kind: "save", reason: reason || t("aboutYou.notWritten") });
      if (!reason) wait(LOOK_AGAIN_MS);
    }
  }, [client, take, t]);

  const type = useCallback((text: string) => {
    typed.current = text;
    const base = unsaved?.base ?? had.current.text;
    unsaved = text === base && !unanswered ? null : { text, base };
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => void save(), SAVE_PAUSE_MS);
  }, [save]);

  // What an earlier visit could not save is tried again; leaving the page, the
  // tab or the window saves what was typed last.
  const saveNow = useRef(save);
  saveNow.current = save;
  useEffect(() => {
    void saveNow.current();
    return () => { composing.current = false; void saveNow.current(); };
  }, []);
  useSaveBeforeLeaving(useCallback(() => unsaved !== null, []), useCallback(() => saveNow.current(true), []));

  // The page changed in a chat: show it, unless something typed here waits.
  useEffect(() => {
    if (page.version !== had.current.version) take(page);
  }, [page, take]);

  const undo = async (id: string) => {
    await save();
    // Typed on while an earlier save was on its way.
    if (unsaved) await save();
    // Not saved, so not safe to replace: the notice above says why.
    if (unsaved) return;
    try {
      const { page: next } = await undoAboutYou(id);
      await client.cancelQueries({ queryKey: ABOUT_YOU_KEY });
      client.setQueryData(ABOUT_YOU_KEY, next);
      setProblem(null);
      take(next);
    } catch (error) { setProblem({ kind: "undo", reason: reasonOf(t, error) }); }
  };

  const change = page.last_change;
  const line = change ? changeLine(t, change) : null;
  return <>
    {problem && <div className="page-draft-notices"><div className="page-draft-notice page-draft-notice-error" role="alert">
      <span>{t(problem.kind === "undo" ? "aboutYou.undoFailed" : "aboutYou.saveFailed", { reason: problem.reason }).trim()}</span>
      {problem.kind === "save" && <button type="button" onClick={() => void save()}>{t("aboutYou.retry")}</button>}
    </div></div>}
    <div className="page-draft-content about-you-text" onBlur={() => void save()}>
      <MarkdownEditor
        ariaLabel={t("aboutYou.text")}
        disabled={false}
        initialDocument={shown.text}
        minHeight={120}
        onCancel={() => {}}
        onDocumentChange={type}
        onFallback={() => {}}
        onSave={(text) => { type(text); void save(); }}
        onStatusChange={(status) => {
          const ended = composing.current && !status.compositionActive;
          composing.current = status.compositionActive;
          if (ended) type(typed.current);
        }}
        placeholder={t("aboutYou.empty")}
        seamless
        sessionId={`about-you:${shown.revision}`}
      />
    </div>
    {line && change && <p className="about-you-note" role="status">{line} <button type="button" onClick={() => void undo(change.id)}>{t("aboutYou.undo")}</button></p>}
    <p className="about-you-note">{t("aboutYou.how")}</p>
  </>;
}
