// SPDX-License-Identifier: AGPL-3.0-only
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { recheckPageSentence, type PageSentence } from "../../../lib/tauri";
import { leadingWeakReason } from "../editor/sentenceAuthorship";
import { SaidLines } from "./SaidLines";
import { sharedWriter, useShares } from "../sharing/sharing";
import { aiToolName } from "./format";
import "./thisSentence.css";

interface ThisSentenceProps {
  readonly pageId: string;
  /** The sentence the cursor is in; nothing shows without one. */
  readonly sentence: PageSentence | null;
  readonly disabled: boolean;
}

/** Written, edited or accepted by the person. A sentence can be protected
 * without being theirs: on a page from before writers were kept, every line
 * is protected once they edit one (UX-WHO-1). */
export function isYours(sentence: PageSentence): boolean {
  return sentence.author === "person" || (sentence.protected && sentence.accepted === true);
}

/** Who wrote it, in the person's words (UX-WHO-1). */
export function sentenceWhoKey(sentence: PageSentence) {
  if (sentence.author === "original") return "thisSentence.who.original" as const;
  if (isYours(sentence)) return sentence.accepted ? "thisSentence.who.accepted" as const : "thisSentence.who.you" as const;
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
 * Info's "this sentence": who said it and what backs it. A sentence that
 * can't be backed up can be rechecked alone (docs/ux/spec.md, UX-WHO-1,
 * UX-WHO-4). Fixing it has one way: select it and press Fix now (UX-WHO-18).
 */
export function ThisSentence({ pageId, sentence, disabled }: ThisSentenceProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const shares = useShares();
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["page-sentences", pageId] });
  const recheck = useMutation({
    mutationFn: (hash: string) => recheckPageSentence(pageId, hash),
    onSuccess: () => void refresh(),
  });
  if (!sentence || sentence.author === "original") return null;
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
        <span className={`this-sentence-who this-sentence-who--${sharedName ? "shared" : isYours(sentence) ? "you" : sentence.author}`}>
          {sentenceWriterLabel(t, sentence, sharedName)}
        </span>
        <span aria-hidden="true">·</span>
        <span>{t(evidenceKey(sentence))}</span>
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
      {canRecheck ? (
        <div className="this-sentence-actions">
          <button
            type="button"
            className="this-sentence-button"
            disabled={disabled || recheck.isPending}
            onClick={() => recheck.mutate(sentence.hash)}
          >
            {recheck.isPending ? t("thisSentence.rechecking") : t("thisSentence.recheck")}
          </button>
        </div>
      ) : null}
    </section>
  );
}
