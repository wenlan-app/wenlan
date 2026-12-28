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
import { MarkdownEditor } from "../editor/MarkdownEditor";
import { writerAgentName } from "../sharing/teamPeople";
import "../pages/pageDraftEditor.css";
import "./aboutYou.css";

export const ABOUT_YOU_KEY = ["about-you"] as const;
const SAVE_PAUSE_MS = 700;
/** A line said in a chat shows on the open page without a reload. */
const LOOK_AGAIN_MS = 5_000;

function reasonOf(error: unknown): string {
  return error instanceof Error ? error.message : typeof error === "string" ? error : "";
}

/** What an AI tool or Wenlan did last, in one line. The person's own typing needs none. */
function changeLine(t: TFunction, change: AboutYouChange): string | null {
  if (!change.by) return null;
  const who = change.by === "wenlan" ? "Wenlan" : writerAgentName(t, change.by) ?? t("aboutYou.someTool");
  const added = change.added ?? [];
  const removed = change.removed ?? [];
  if (!added.length && !removed.length) return null;
  const did = added.length && removed.length ? "changed" : added.length ? "added" : "removed";
  // Several lines stand on the page already; repeating them all says less.
  const lines = Math.max(added.length, removed.length);
  if (lines > 1) return t(`aboutYou.${did}Lines`, { who, lines });
  return t(`aboutYou.${did}`, { who, added: added[0], removed: removed[0] });
}

export function AboutYouView({ onTitle }: { readonly onTitle?: (title: string) => void }) {
  const { t } = useTranslation();
  const title = t("aboutYou.title");
  useEffect(() => { onTitle?.(title); }, [title]); // eslint-disable-line react-hooks/exhaustive-deps
  const page = useQuery({ queryKey: ABOUT_YOU_KEY, queryFn: getAboutYou, refetchInterval: LOOK_AGAIN_MS });
  return <section className="page-draft-editor about-you" aria-labelledby="about-you-title">
    <div className="page-draft-editor-axis">
      <h1 className="page-draft-title" id="about-you-title">{title}</h1>
      <p className="about-you-only"><LockSimple aria-hidden="true" size={16} />{t("aboutYou.only")}</p>
      {page.data ? <Facts page={page.data} />
        : page.isError ? <div className="page-draft-notice page-draft-notice-error" role="alert"><span>{t("aboutYou.loadFailed", { reason: reasonOf(page.error) })}</span><button type="button" onClick={() => void page.refetch()}>{t("aboutYou.retry")}</button></div>
          : <p className="about-you-note" role="status">{t("aboutYou.loading")}</p>}
    </div>
  </section>;
}

function Facts({ page }: { readonly page: AboutYou }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  // The editor owns its text. It starts over only when the page changed
  // somewhere else and nothing typed here would be lost.
  const [shown, setShown] = useState({ text: page.text, revision: 0 });
  const [problem, setProblem] = useState<{ readonly kind: "save" | "undo"; readonly reason: string } | { readonly kind: "clash" } | null>(null);
  const typed = useRef(page.text);
  /** The text and version the page had when this editor last agreed with it. */
  const agreed = useRef({ text: page.text, version: page.version });
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const saving = useRef<Promise<void> | null>(null);
  const composing = useRef(false);

  const take = useCallback((next: AboutYou) => {
    agreed.current = { text: next.text, version: next.version };
    if (next.text !== typed.current) {
      typed.current = next.text;
      setShown((before) => ({ text: next.text, revision: before.revision + 1 }));
    }
  }, []);

  const save = useCallback(async () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    while (saving.current) await saving.current;
    const text = typed.current;
    if (text === agreed.current.text || composing.current) return;
    const run = (async () => {
      try {
        const { page: next } = await saveAboutYou(text, agreed.current.version);
        client.setQueryData(ABOUT_YOU_KEY, next);
        setProblem(null);
        // A line an AI tool added meanwhile is in the answer. Blank lines at
        // the ends are tidied on disk only, never under the cursor.
        if (typed.current === text && next.text.trim() !== text.trim()) take(next);
        else agreed.current = { text, version: next.version };
      } catch (error) {
        const now = await getAboutYou().catch(() => null);
        setProblem(now && now.version !== agreed.current.version ? { kind: "clash" } : { kind: "save", reason: reasonOf(error) });
      }
    })();
    saving.current = run;
    await run;
    saving.current = null;
    if (typed.current !== text) timer.current = setTimeout(() => void save(), SAVE_PAUSE_MS);
  }, [client, take]);

  const type = useCallback((text: string) => {
    typed.current = text;
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => void save(), SAVE_PAUSE_MS);
  }, [save]);

  // Leaving the page or the window saves what was typed last.
  useEffect(() => {
    const leave = () => { void save(); };
    window.addEventListener("pagehide", leave);
    return () => { window.removeEventListener("pagehide", leave); leave(); };
  }, [save]);

  // The page changed in a chat: show it, unless something typed here waits.
  useEffect(() => {
    if (page.version !== agreed.current.version && typed.current === agreed.current.text && !saving.current) take(page);
  }, [page, take]);

  const settle = async (mine: boolean) => {
    try {
      const now = await getAboutYou();
      client.setQueryData(ABOUT_YOU_KEY, now);
      setProblem(null);
      if (mine) {
        agreed.current = { text: now.text, version: now.version };
        await save();
      } else take(now);
    } catch (error) { setProblem({ kind: "save", reason: reasonOf(error) }); }
  };
  const undo = async (id: string) => {
    await save();
    try {
      const { page: next } = await undoAboutYou(id);
      client.setQueryData(ABOUT_YOU_KEY, next);
      setProblem(null);
      take(next);
    } catch (error) { setProblem({ kind: "undo", reason: reasonOf(error) }); }
  };

  const change = page.last_change;
  const line = change ? changeLine(t, change) : null;
  return <>
    {problem && <div className="page-draft-notices"><div className="page-draft-notice page-draft-notice-error" role="alert">
      {problem.kind === "clash" ? <>
        <span>{t("aboutYou.clash")}</span>
        <button type="button" onClick={() => void settle(true)}>{t("aboutYou.keepMine")}</button>
        <button type="button" onClick={() => void settle(false)}>{t("aboutYou.useTheirs")}</button>
      </> : <>
        <span>{t(problem.kind === "undo" ? "aboutYou.undoFailed" : "aboutYou.saveFailed", { reason: problem.reason })}</span>
        {problem.kind === "save" && <button type="button" onClick={() => void save()}>{t("aboutYou.retry")}</button>}
      </>}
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
        onSave={(text) => { typed.current = text; void save(); }}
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
