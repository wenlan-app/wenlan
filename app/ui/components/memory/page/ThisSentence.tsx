// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { flagPageSentence, recheckPageSentence, type PageSentence } from "../../../lib/tauri";
import { leadingWeakReason } from "../editor/sentenceAuthorship";
import { SaidLines } from "./SaidLines";
import { sharedWriter, useShares } from "../sharing/sharing";
import { aiToolName } from "./format";
import "./thisSentence.css";

interface ThisSentenceProps {
  readonly pageId: string;
  /** The sentence the cursor is in; nothing shows without one. */
  readonly sentence: PageSentence | null;
  /** Put the cursor on the sentence so the person can fix it themselves. */
  readonly onFixMyself: (text: string) => void;
  readonly disabled: boolean;
}

/** Who wrote it, in the person's words (UX-WHO-1). */
export function sentenceWhoKey(sentence: PageSentence) {
  if (sentence.author === "original") return "thisSentence.who.original" as const;
  if (sentence.protected) return sentence.accepted ? "thisSentence.who.accepted" as const : "thisSentence.who.you" as const;
  if (sentence.author === "ai") return "thisSentence.who.ai" as const;
  return "thisSentence.who.unknown" as const;
}

/** Who wrote it, naming the AI tool where its name was kept ("Written by
 * Claude Code") and another member of a shared Space by name. */
export function sentenceWriterLabel(t: TFunction, sentence: PageSentence, sharedName: string | null): string {
  if (sharedName) return t("thisSentence.who.shared", { name: sharedName });
  const key = sentenceWhoKey(sentence);
  if (key === "thisSentence.who.ai") {
    const tool = aiToolName(t, sentence.writer_tool);
    if (tool) return t("thisSentence.who.tool", { tool });
  }
  return t(key);
}

/** The sentence as the page shows it, not as it is stored: no list, quote,
 * heading or task marker in front, no emphasis or code marks, and links read
 * as their text. Citation markers stay, as on the page. */
export function sentenceDisplayText(text: string): string {
  return text
    .replace(/^\s{0,3}(?:>\s*)*(?:#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s+)?|\d+[.)]\s+(?:\[[ xX]\]\s+)?)?/, "")
    .replace(/\[\[([^\]|#]+)(?:#[^\]|]+)?(?:\|([^\]]+))?\]\]/g, (_all, target: string, alias?: string) => (alias ?? target).trim())
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/(\*\*|__|~~)(.+?)\1/g, "$2")
    .replace(/(^|[^*\w])[*_]([^*_\s][^*_]*?)[*_](?![*\w])/g, "$1$2")
    .replace(/`([^`]+)`/g, "$1")
    .trim();
}

function evidenceKey(sentence: PageSentence) {
  switch (sentence.evidence) {
    case "verified": return "thisSentence.evidence.verified" as const;
    case "unverified": return "thisSentence.evidence.unverified" as const;
    case "unevaluated": return "thisSentence.evidence.unevaluated" as const;
    default: return "thisSentence.evidence.none" as const;
  }
}

/**
 * Info's "this sentence": who said it, what backs it, and 「不對」 (fix it
 * yourself, or ask the AI, whose fix is still a proposal). The AI works from
 * the sentence's sources and from what the person says is wrong, so without a
 * source it can read, the person has to say it. A sentence that can't be
 * backed up can be rechecked alone (docs/ux/spec.md, UX-WHO-1,
 * UX-WHO-3, UX-WHO-4).
 */
export function ThisSentence({ pageId, sentence, onFixMyself, disabled }: ThisSentenceProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [choosing, setChoosing] = useState(false);
  const [note, setNote] = useState("");
  const [noFixCame, setNoFixCame] = useState(false);
  const noteId = useId();
  const shares = useShares();
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["page-sentences", pageId] });
  const flag = useMutation({
    mutationFn: ({ hash, why }: { hash: string; why: string }) => flagPageSentence(pageId, hash, true, why || undefined),
    onMutate: () => setNoFixCame(false),
    onSuccess: () => { setChoosing(false); void refresh(); },
  });
  const recheck = useMutation({
    mutationFn: (hash: string) => recheckPageSentence(pageId, hash),
    onSuccess: () => void refresh(),
  });
  const askedAi = !!sentence && flag.isSuccess && flag.variables.hash === sentence.hash;
  const aiQueued = askedAi && flag.data?.ai_fix_queued === true;
  const proposalCount = sentence?.proposals?.length ?? 0;
  // The AI's fix arrives a few seconds after the flag, off the request; look
  // again for a while until it shows up.
  useEffect(() => {
    if (!aiQueued) return;
    if (proposalCount > 0) {
      // It came: the page's own answer tells the rest, also after a "No".
      flag.reset();
      return;
    }
    let tries = 0;
    const timer = window.setInterval(() => {
      tries += 1;
      void refresh();
      if (tries >= 15) {
        window.clearInterval(timer);
        setNoFixCame(true);
      }
    }, 4000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [aiQueued, proposalCount, pageId]);
  if (!sentence) return null;
  const said = askedAi || sentence.flagged;
  const waiting = aiQueued && proposalCount === 0 && !noFixCame;
  // Sources the AI can read now; the daemon asks it nothing without one or a note.
  const hasSource = (sentence.citations ?? []).some((citation) => citation.locator && citation.current_version != null);
  // An imported text is the person's to change; the AI only adds a note to it (UX-ART-3).
  const askable = sentence.author !== "original";
  const evidence = evidenceKey(sentence);
  const weak = leadingWeakReason(sentence.weak ?? []);
  const unread = sentence.evidence === "unevaluated";
  const canRecheck = unread || (weak && weak !== "no_citation");
  // Another member's sentence names them, not "Yours".
  const sharedName = sharedWriter(sentence.shared_by, shares.data, t);
  // The memories it cites; the daemon finds which lines of their
  // conversation said the same thing (UX-WHO-6).
  const memories = (sentence.citations ?? [])
    .filter((citation) => citation.source_kind === "memory")
    .map((citation) => citation.locator);
  return (
    <section className="this-sentence" aria-labelledby="this-sentence-title" data-testid="this-sentence">
      <h3 id="this-sentence-title" className="this-sentence-title">{t("thisSentence.title")}</h3>
      <p className="this-sentence-text">{sentenceDisplayText(sentence.text)}</p>
      <p className="this-sentence-line">
        <span className={`this-sentence-who this-sentence-who--${sharedName ? "shared" : sentence.protected ? "you" : sentence.author}`}>
          {sentenceWriterLabel(t, sentence, sharedName)}
        </span>
        {/* Where an original comes from stands at the top of its page. */}
        {sentence.author === "original" && evidence === "thisSentence.evidence.none" ? null : (
          <>
            <span aria-hidden="true">·</span>
            <span>{t(evidence)}</span>
          </>
        )}
      </p>
      {/* "No source" is already said on the line above. */}
      {weak && weak !== "no_citation" ? (
        <p className="this-sentence-line this-sentence-weak">
          {t("thisSentence.weak", { reason: t(`weakReason.${weak}`) })}
        </p>
      ) : null}
      {memories.length > 0 ? <SaidLines sourceIds={memories} /> : null}
      {recheck.isSuccess && recheck.variables === sentence.hash && !weak && sentence.evidence === "verified" ? (
        <p className="this-sentence-line" role="status">{t("thisSentence.recheckedOk")}</p>
      ) : null}
      {recheck.isSuccess && recheck.variables === sentence.hash && unread ? (
        <p className="this-sentence-line" role="status">{t("thisSentence.recheckLater")}</p>
      ) : null}
      {recheck.isError ? (
        <p className="this-sentence-error" role="alert">
          {t(String(recheck.error).includes("source_requires_review") ? "thisSentence.recheckNoSource" : "thisSentence.recheckFailed")}
        </p>
      ) : null}
      {said ? (
        <p className="this-sentence-line" role="status">
          {proposalCount > 0
            ? t("thisSentence.proposalReady")
            : waiting
              ? t("thisSentence.aiLooking")
              : aiQueued
                ? t("thisSentence.noFixCame")
                : askedAi
                  ? t("thisSentence.noModel")
                  : t("thisSentence.flagged")}
        </p>
      ) : null}
      {waiting || (said && proposalCount > 0) ? null : choosing ? (
        <div className="this-sentence-actions" role="group" aria-label={t("thisSentence.notRight")}>
          {askable ? <>
            <label htmlFor={noteId} className="this-sentence-hint">
              {t(hasSource ? "thisSentence.noteOptional" : "thisSentence.noteNeeded")}
            </label>
            <textarea
              id={noteId}
              className="this-sentence-note"
              rows={2}
              maxLength={1000}
              value={note}
              disabled={disabled || flag.isPending}
              onChange={(event) => setNote(event.target.value)}
            />
          </> : null}
          <button
            type="button"
            className="this-sentence-button"
            disabled={disabled}
            onClick={() => { setChoosing(false); onFixMyself(sentence.text); }}
          >
            {t("thisSentence.fixMyself")}
          </button>
          {askable ? (
            <button
              type="button"
              className="this-sentence-button"
              disabled={disabled || flag.isPending || (!hasSource && !note.trim())}
              onClick={() => flag.mutate({ hash: sentence.hash, why: note.trim() })}
            >
              {t("thisSentence.askAi")}
            </button>
          ) : null}
          <button type="button" className="memory-detail-text-button" onClick={() => setChoosing(false)}>
            {t("thisSentence.cancel")}
          </button>
        </div>
      ) : (
        <div className="this-sentence-actions">
          {canRecheck ? (
            <button
              type="button"
              className="this-sentence-button"
              disabled={disabled || recheck.isPending}
              onClick={() => recheck.mutate(sentence.hash)}
            >
              {recheck.isPending ? t("thisSentence.rechecking") : t("thisSentence.recheck")}
            </button>
          ) : null}
          <button type="button" className="this-sentence-button" disabled={disabled} onClick={() => setChoosing(true)}>
            {t("thisSentence.notRight")}
          </button>
          {canRecheck || !askable ? null : <span className="this-sentence-hint">{t("thisSentence.notRightHint")}</span>}
        </div>
      )}
      {flag.isError ? <p className="this-sentence-error" role="alert">{t("thisSentence.flagFailed")}</p> : null}
    </section>
  );
}
