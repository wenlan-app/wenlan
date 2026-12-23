// SPDX-License-Identifier: AGPL-3.0-only
import { useId, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { MIN_FOLDED_UNCHANGED_BLOCKS, pageChangeSegments, type ChangedBlock } from "../../../lib/pageChangeBlocks";
import { remarkCallouts, remarkObsidianEmbeds } from "../../../lib/readingObsidian";
import { diffWords, type DiffSegment } from "../../../lib/wordDiff";
import { markdownComponents } from "../ContentRenderer";
import "./PageChangeView.css";

type Part =
  | { kind: "unchanged"; blocks: string[] }
  | { kind: "removed" | "added"; block: ChangedBlock }
  | { kind: "changed"; words: DiffSegment[] }
  | { kind: "spacing" };

/** Prose kinds whose one-for-one edit reads best as the words that changed. */
const PROSE = new Set(["paragraph", "heading", "list"]);

/** Every token, whitespace included, compared exactly: each side keeps its own spacing and indentation. */
const exactWords = (before: string, after: string) =>
  diffWords(before, after, (text) => text.match(/\s+|\S+/g) ?? [], (token) => token);

/** Between two unchanged runs, one removed and one added block read as one
 * word diff over the page's own text when either can't show formatted, or when
 * both are the same kind of prose. Every other change keeps its own blocks:
 * nothing guesses which old block became which new one. */
function changeParts(before: string, after: string): Part[] {
  const parts: Part[] = [];
  let removed: ChangedBlock[] = [];
  let added: ChangedBlock[] = [];
  const flush = () => {
    const [was, now] = [removed[0], added[0]];
    if (removed.length === 1 && added.length === 1
      && (was.display === "fallback" || now.display === "fallback" || (was.type === now.type && PROSE.has(was.type)))) {
      parts.push({ kind: "changed", words: exactWords(was.source, now.source) });
      removed = [];
      added = [];
      return;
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
    } else if (segment.kind === "spacing") parts.push(segment);
    else if (segment.kind === "removed") removed.push(segment.block);
    else added.push(segment.block);
  }
  flush();
  return parts;
}

/** The page's own Markdown look, with nothing that loads or runs: a diagram or
 * any code shows as its text, and an image as its description. */
const SAFE_COMPONENTS = {
  ...markdownComponents,
  pre: ({ children }: { children?: ReactNode }) => <pre>{children}</pre>,
  img: ({ alt }: { alt?: string }) => <span>{alt}</span>,
};

function Formatted({ source }: { source: string }) {
  return <div className="content-renderer">
    <ReactMarkdown remarkPlugins={[remarkGfm, remarkCallouts, remarkObsidianEmbeds]} components={SAFE_COMPONENTS}>{source}</ReactMarkdown>
  </div>;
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

/** A run of words marked removed or added, its mark spoken before it. */
function Marked({ kind, children }: { kind: DiffSegment["kind"]; children: ReactNode }) {
  const { t } = useTranslation();
  if (kind === "del") return <del><span className="sr-only">{t("pageHistory.removedWords")} </span>{children}</del>;
  if (kind === "ins") return <ins><span className="sr-only">{t("pageHistory.addedWords")} </span>{children}</ins>;
  return <span>{children}</span>;
}

/** Symbols for spacing; every other kind of space shares one. */
const BLANK_SYMBOLS: Record<string, string> = { " ": "\u00B7", "\t": "\u2192", "\n": "\u21B5" };

/** Spacing that alone was removed or added, drawn as symbols, since blank marks look alike.
 * An added line break also breaks the line, so the new layout still reads. */
function Blank({ kind, text }: { kind: "del" | "ins"; text: string }) {
  const { t } = useTranslation();
  const shown = Array.from(text, (char) => (BLANK_SYMBOLS[char] ?? "\u237D") + (kind === "ins" && char === "\n" ? "\n" : "")).join("");
  const Tag = kind;
  return <Tag>
    <span className="sr-only">{t(kind === "del" ? "pageHistory.removedWords" : "pageHistory.addedWords")} {t("pageHistory.spacing")}</span>
    <span className="page-change__blank" aria-hidden="true">{shown}</span>
  </Tag>;
}

function Words({ words }: { words: DiffSegment[] }) {
  return <div className="page-change__source page-change__words">
    {words.map((word, i) => word.kind !== "same" && !/\S/.test(word.text)
      ? <Blank key={i} kind={word.kind} text={word.text} />
      : <Marked key={i} kind={word.kind}>{word.text}</Marked>)}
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
      if (part.kind === "spacing") return <ChangedPart key={i} kind="changed"><p className="page-change__spacing">{t("pageHistory.onlySpacing")}</p></ChangedPart>;
      return <ChangedPart key={i} kind={part.kind}>
        {part.block.display === "rendered"
          ? <Formatted source={part.block.source} />
          : <div className="page-change__source">{part.block.source}</div>}
      </ChangedPart>;
    })}
  </div>;
}

export default PageChangeView;
