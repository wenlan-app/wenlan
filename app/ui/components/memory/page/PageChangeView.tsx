// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, useContext, useId, useMemo, useState, type ReactNode } from "react";
import type { ParseKeys } from "i18next";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { MIN_FOLDED_UNCHANGED_BLOCKS, pageChangeSegments, spacingOnly, unusualRuns, type ChangedBlock } from "../../../lib/pageChangeBlocks";
import { remarkCallouts, remarkObsidianEmbeds } from "../../../lib/readingObsidian";
import { diffWords, type DiffSegment } from "../../../lib/wordDiff";
import { markdownComponents } from "../ContentRenderer";
import "./PageChangeView.css";

type Part =
  | { kind: "unchanged"; blocks: string[] }
  | { kind: "removed" | "added"; block: ChangedBlock }
  | { kind: "changed"; words: DiffSegment[] }
  | { kind: "spacing" };

/** Every token, whitespace included, compared exactly: each side keeps its own spacing and indentation. */
const exactWords = (before: string, after: string) =>
  diffWords(before, after, (text) => text.match(/\s+|\S+/g) ?? [], (token) => token);

/** Between two unchanged runs, one removed and one added block of the same kind
 * read as one word diff over the page's own text. Every other change keeps its
 * own blocks: nothing guesses which old block became which new one. */
function changeParts(before: string, after: string): Part[] {
  const parts: Part[] = [];
  let removed: ChangedBlock[] = [];
  let added: ChangedBlock[] = [];
  const flush = () => {
    const [was, now] = [removed[0], added[0]];
    if (removed.length === 1 && added.length === 1 && was.type === now.type) {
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

/** The page's own Markdown look for unchanged text, with nothing that loads or
 * runs: a diagram or any code shows as its text, and an image as its description. */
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

/** What the marks mean. A change over time reads as removed and added; two versions that stand
 * beside each other say instead which one has the words. */
type LabelKeys = Record<"removed" | "added" | "changed" | "removedWords" | "addedWords", ParseKeys>;
const CHANGE = { removed: "pageHistory.removed", added: "pageHistory.added", changed: "pageHistory.changed",
  removedWords: "pageHistory.removedWords", addedWords: "pageHistory.addedWords" } as const satisfies LabelKeys;
const BESIDE = { removed: "pageHistory.onlyOnPage", added: "pageHistory.onlyHere", changed: "pageHistory.differs",
  removedWords: "pageHistory.onlyOnPage", addedWords: "pageHistory.onlyHere" } as const satisfies LabelKeys;
const Labels = createContext<typeof CHANGE | typeof BESIDE>(CHANGE);

function ChangedPart({ kind, children }: { kind: "removed" | "added" | "changed"; children: ReactNode }) {
  const { t } = useTranslation();
  const labels = useContext(Labels);
  return <div className={`page-change__block page-change__block--${kind}`} data-page-change={kind}>
    <p className="page-change__label">{t(labels[kind])}</p>
    <div className="page-change__body">{children}</div>
  </div>;
}

/** A run of words marked removed or added, its mark spoken before it. */
function Marked({ kind, children }: { kind: DiffSegment["kind"]; children: ReactNode }) {
  const { t } = useTranslation();
  const labels = useContext(Labels);
  if (kind === "del") return <del><span className="sr-only">{t(labels.removedWords)} </span>{children}</del>;
  if (kind === "ins") return <ins><span className="sr-only">{t(labels.addedWords)} </span>{children}</ins>;
  return <span>{children}</span>;
}

/** Symbols for spacing; every other kind of space shares one. */
const BLANK_SYMBOLS: Record<string, string> = { " ": "\u00B7", "\t": "\u2192", "\n": "\u21B5" };

/** Whitespace drawn as symbols, since blank marks look alike; a line break can also
 * break the line, so the layout still reads. */
const symbols = (text: string, breaks: boolean) =>
  Array.from(text, (char) => (BLANK_SYMBOLS[char] ?? "\u237D") + (breaks && char === "\n" ? "\n" : "")).join("");

/** Spacing that alone was removed or added, drawn as symbols; its tabs and spaces are spoken by name and number, the rest as spacing. */
function Blank({ kind, text }: { kind: "del" | "ins"; text: string }) {
  const { t } = useTranslation();
  const labels = useContext(Labels);
  const Tag = kind;
  const spaces = text.split(" ").length - 1;
  const tabs = text.split("\t").length - 1;
  const spoken = [
    spaces && t("pageHistory.space", { count: spaces }),
    tabs && t("pageHistory.tab", { count: tabs }),
    /[^ \t]/.test(text) && t("pageHistory.spacing"),
  ].filter(Boolean).join(", ");
  return <Tag className="page-change__blank-mark">
    <span className="sr-only">{t(kind === "del" ? labels.removedWords : labels.addedWords)} {spoken}</span>
    <span className="page-change__blank" aria-hidden="true">{symbols(text, kind === "ins")}</span>
  </Tag>;
}

/** Marked text with no spacing hidden: a single plain space and a line break show as
 * themselves; two or more plain spaces, and any other invisible character, show as symbols,
 * the raw run kept for a screen reader. */
function Spaced({ text }: { text: string }) {
  return unusualRuns(text).map((run, i) => i % 2 === 0 ? run : <span key={i}>
    <span className="page-change__blank" aria-hidden="true">{symbols(run, false)}</span>
    <span className="sr-only">{run}</span>
  </span>);
}

/** A block that left or arrived whole, as its own text in one mark. */
function WholeBlock({ kind, source }: { kind: "removed" | "added"; source: string }) {
  return <div className="page-change__source page-change__words">
    <Marked kind={kind === "removed" ? "del" : "ins"}><Spaced text={source} /></Marked>
  </div>;
}

function Words({ words }: { words: DiffSegment[] }) {
  return <div className="page-change__source page-change__words">
    {words.map((word, i) => word.kind === "same" ? <span key={i}>{word.text}</span>
      : spacingOnly(word.text) ? <Blank key={i} kind={word.kind} text={word.text} />
      : <Marked key={i} kind={word.kind}><Spaced text={word.text} /></Marked>)}
  </div>;
}

/** One page change as the page reads: unchanged text formatted, and every block
 * that changed, left or arrived as the page's own text. `beside`: `before` is
 * the page as it is now and `after` another version that stands beside it. */
export function PageChangeView({ before, after, beside = false }: { before: string; after: string; beside?: boolean }) {
  const { t } = useTranslation();
  const parts = useMemo(() => changeParts(before, after), [before, after]);
  if (parts.every((part) => part.kind === "unchanged")) return <p className="page-change__none">{t("pageHistory.noTextChange")}</p>;
  return <Labels.Provider value={beside ? BESIDE : CHANGE}><div className="page-change">
    {parts.map((part, i) => {
      if (part.kind === "unchanged") return <UnchangedRun key={i} blocks={part.blocks} />;
      if (part.kind === "changed") return <ChangedPart key={i} kind="changed"><Words words={part.words} /></ChangedPart>;
      if (part.kind === "spacing") return <ChangedPart key={i} kind="changed"><p className="page-change__spacing">{t("pageHistory.onlySpacing")}</p></ChangedPart>;
      return <ChangedPart key={i} kind={part.kind}><WholeBlock kind={part.kind} source={part.block.source} /></ChangedPart>;
    })}
  </div></Labels.Provider>;
}

export default PageChangeView;
