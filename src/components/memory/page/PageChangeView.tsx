// SPDX-License-Identifier: AGPL-3.0-only
import { useId, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { MIN_FOLDED_UNCHANGED_BLOCKS, pageChangeSegments, type ChangedBlock } from "../../../lib/pageChangeBlocks";
import { diffWords, type DiffSegment } from "../../../lib/wordDiff";
import ContentRenderer from "../ContentRenderer";
import "./PageChangeView.css";

type Part =
  | { kind: "unchanged"; blocks: string[] }
  | { kind: "removed" | "added"; block: ChangedBlock }
  | { kind: "changed"; words: DiffSegment[] };

/** Between two unchanged runs, one removed and one added block where either
 * can't show formatted read as one word diff. Every other change keeps its
 * own blocks: nothing guesses which old block became which new one. */
function changeParts(before: string, after: string): Part[] {
  const parts: Part[] = [];
  let removed: ChangedBlock[] = [];
  let added: ChangedBlock[] = [];
  const flush = () => {
    if (removed.length === 1 && added.length === 1
      && (removed[0].display === "fallback" || added[0].display === "fallback")) {
      const words = diffWords(removed[0].source, added[0].source);
      // A change only to spacing leaves no marked words: show both sides as written.
      if (words.some((word) => word.kind !== "same")) {
        parts.push({ kind: "changed", words });
        removed = [];
        added = [];
        return;
      }
    }
    for (const block of removed) parts.push({ kind: "removed", block });
    for (const block of added) parts.push({ kind: "added", block });
    removed = [];
    added = [];
  };
  for (const segment of pageChangeSegments(before, after)) {
    if (segment.kind === "unchanged") {
      flush();
      parts.push({ kind: "unchanged", blocks: segment.blocks });
    } else if (segment.kind === "removed") removed.push(segment.block);
    else added.push(segment.block);
  }
  flush();
  return parts;
}

function Formatted({ source }: { source: string }) {
  return <ContentRenderer content={source} variant="detail" preserveMarkdown allowImages={false} />;
}

function UnchangedRun({ blocks }: { blocks: string[] }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const id = useId();
  const shown = <div id={id} className="page-change__unchanged">{blocks.map((source, i) => <Formatted key={i} source={source} />)}</div>;
  if (blocks.length < MIN_FOLDED_UNCHANGED_BLOCKS) return shown;
  return <div>
    <button type="button" className="page-change__fold" aria-expanded={open} aria-controls={open ? id : undefined}
      onClick={() => setOpen((value) => !value)}>
      {open ? t("pageHistory.hideUnchanged") : t("pageHistory.showUnchanged", { count: blocks.length })}
    </button>
    {open && shown}
  </div>;
}

function ChangedPart({ kind, children }: { kind: "removed" | "added" | "changed"; children: ReactNode }) {
  const { t } = useTranslation();
  return <div className={`page-change__block page-change__block--${kind}`} data-page-change={kind}>
    <p className="page-change__label">{t(`pageHistory.${kind}`)}</p>
    <div className="page-change__body">{children}</div>
  </div>;
}

function Words({ words }: { words: DiffSegment[] }) {
  const { t } = useTranslation();
  return <div className="page-change__source">
    {words.map((word, i) => word.kind === "del"
      ? <del key={i}><span className="sr-only">{t("pageHistory.removedWords")} </span>{word.text}</del>
      : word.kind === "ins"
        ? <ins key={i}><span className="sr-only">{t("pageHistory.addedWords")} </span>{word.text}</ins>
        : <span key={i}>{word.text}</span>)}
  </div>;
}

/** One page change as the page reads: unchanged text, then each block that
 * left or arrived, formatted where that is safe and as written otherwise. */
export function PageChangeView({ before, after }: { before: string; after: string }) {
  const { t } = useTranslation();
  const parts = useMemo(() => changeParts(before, after), [before, after]);
  if (parts.every((part) => part.kind === "unchanged")) return <p className="page-change__none">{t("pageHistory.noTextChange")}</p>;
  return <div className="page-change">
    {parts.map((part, i) => {
      if (part.kind === "unchanged") return <UnchangedRun key={i} blocks={part.blocks} />;
      if (part.kind === "changed") return <ChangedPart key={i} kind="changed"><Words words={part.words} /></ChangedPart>;
      return <ChangedPart key={i} kind={part.kind}>
        {part.block.display === "rendered"
          ? <Formatted source={part.block.source} />
          : <div className="page-change__source">{part.block.source}</div>}
      </ChangedPart>;
    })}
  </div>;
}

export default PageChangeView;
