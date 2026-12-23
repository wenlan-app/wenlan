// SPDX-License-Identifier: AGPL-3.0-only
import { useId, useMemo, useState, type ElementType, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Nodes } from "mdast";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";
import { MIN_FOLDED_UNCHANGED_BLOCKS, pageChangeSegments, type ChangedBlock } from "../../../lib/pageChangeBlocks";
import { remarkCallouts, remarkObsidianEmbeds } from "../../../lib/readingObsidian";
import { diffTokens, diffWords, MAX_DIFF_CELLS, type DiffSegment, type TokenEdit } from "../../../lib/wordDiff";
import { markdownComponents } from "../ContentRenderer";
import "./PageChangeView.css";

/** A word of formatted prose: its text and the inline styles around it, outermost first. */
interface StyledWord {
  text: string;
  styles: string[];
}

type Part =
  | { kind: "unchanged"; blocks: string[] }
  | { kind: "removed" | "added"; block: ChangedBlock }
  | { kind: "changed"; words: DiffSegment[] }
  | { kind: "changedProse"; tag: string; words: TokenEdit<StyledWord>[] };

/** Prose kinds whose one-for-one edit reads best as the words that changed. */
const PROSE = new Set(["paragraph", "heading", "list"]);

/** Every token, whitespace included, compared exactly: each side keeps its own spacing and indentation. */
const exactWords = (before: string, after: string) =>
  diffWords(before, after, (text) => text.match(/\s+|\S+/g) ?? [], (token) => token);

const parser = unified().use(remarkParse).use(remarkGfm);

/** A paragraph or heading as its styled words with the tag it shows in, or null for anything else. */
function proseWords(source: string): { tag: string; words: StyledWord[] } | null {
  const [node, ...rest] = parser.parse(source).children;
  if (!node || rest.length || (node.type !== "paragraph" && node.type !== "heading")) return null;
  const words: StyledWord[] = [];
  const walk = (child: Nodes, styles: string[]) => {
    if (child.type === "text") {
      for (const token of child.value.match(/\s+|\S+/g) ?? []) words.push({ text: token, styles });
    } else if (child.type === "inlineCode") words.push({ text: child.value, styles: [...styles, "code"] });
    else if (child.type === "break") words.push({ text: "\n", styles: [...styles, "br"] });
    else if ("children" in child) for (const inner of child.children) walk(inner, child.type === "paragraph" || child.type === "heading" ? styles : [...styles, child.type]);
  };
  walk(node, []);
  return { tag: node.type === "heading" ? `h${node.depth}` : "p", words };
}

/** Formatted text shows spacing the same however much there is, so only a block written on one
 * line with single plain spaces, and no backslash at its end, can show formatted without hiding a
 * change. Decided on the page's own text: Markdown drops some spacing when it reads it. */
const plainSource = (source: string) => !/[^\S ]| {2}|\\$/.test(source);

/** A same-kind paragraph or heading pair as formatted words, or null when its tag changed,
 * it is too long, either side's own text is not plain, or its words are the same. */
function formattedChange(was: ChangedBlock, now: ChangedBlock): Part | null {
  if (was.display !== "rendered" || now.display !== "rendered" || !plainSource(was.source) || !plainSource(now.source)) return null;
  const [a, b] = [proseWords(was.source), proseWords(now.source)];
  if (!a || !b || a.tag !== b.tag || a.words.length * b.words.length > MAX_DIFF_CELLS) return null;
  const words = diffTokens(a.words, b.words, (word) => `${word.styles.join(",")}\u0000${/\S/.test(word.text) ? word.text : " "}`);
  return words.some((word) => word.kind !== "same") ? { kind: "changedProse", tag: a.tag, words } : null;
}

/** Between two unchanged runs, one removed and one added block read as one
 * word diff when either can't show formatted, or when both are the same kind
 * of prose; a paragraph or heading pair keeps its formatting. Every other change keeps its own blocks: nothing guesses which old
 * block became which new one. */
function changeParts(before: string, after: string): Part[] {
  const parts: Part[] = [];
  let removed: ChangedBlock[] = [];
  let added: ChangedBlock[] = [];
  const flush = () => {
    const [was, now] = [removed[0], added[0]];
    if (removed.length === 1 && added.length === 1
      && (was.display === "fallback" || now.display === "fallback" || (was.type === now.type && PROSE.has(was.type)))) {
      parts.push(formattedChange(was, now) ?? { kind: "changed", words: exactWords(was.source, now.source) });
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
    } else if (segment.kind === "removed") removed.push(segment.block);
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

const BLANK_SYMBOLS: Record<string, string> = { " ": "\u00B7", "\t": "\u2192", "\n": "\u21B5" };

/** Spacing that alone was removed or added, drawn as symbols and named, since blank marks look alike.
 * An added line break also breaks the line, so the new layout still reads. */
function Blank({ kind, text }: { kind: "del" | "ins"; text: string }) {
  const { t } = useTranslation();
  const count = (match: (char: string) => boolean) => Array.from(text).filter(match).length;
  const named = [
    ["pageHistory.blankSpaces", count((char) => char === " ")],
    ["pageHistory.blankTabs", count((char) => char === "\t")],
    ["pageHistory.blankLineBreaks", count((char) => char === "\n")],
    ["pageHistory.blankOtherSpaces", count((char) => !(char in BLANK_SYMBOLS))],
  ] as const;
  const shown = Array.from(text, (char) => (BLANK_SYMBOLS[char] ?? "\u237D") + (kind === "ins" && char === "\n" ? "\n" : "")).join("");
  const Tag = kind;
  return <Tag>
    <span className="sr-only">{t(kind === "del" ? "pageHistory.removedWords" : "pageHistory.addedWords")} {named.filter(([, n]) => n > 0).map(([key, n]) => t(key, { count: n })).join(", ")}</span>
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

const STYLE_TAGS: Record<string, ElementType> = { strong: "strong", emphasis: "em", delete: "s", code: "code" };

function StyledText({ word }: { word: StyledWord }) {
  if (word.styles.includes("br")) return <br />;
  return word.styles.reduceRight<ReactNode>((inner, style) => {
    const Tag = STYLE_TAGS[style] ?? "span";
    return <Tag>{inner}</Tag>;
  }, word.text);
}

/** A paragraph or heading in its page look, the words that changed marked inside it. */
function ProseWords({ tag, words }: { tag: string; words: TokenEdit<StyledWord>[] }) {
  const runs: { kind: DiffSegment["kind"]; words: StyledWord[] }[] = [];
  for (const { kind, token } of words) {
    const last = runs[runs.length - 1];
    if (last?.kind === kind) last.words.push(token);
    else runs.push({ kind, words: [token] });
  }
  const Block = (SAFE_COMPONENTS as Record<string, ElementType>)[tag] ?? tag;
  return <div className="content-renderer page-change__words">
    <Block>{runs.map((run, i) => <Marked key={i} kind={run.kind}>
      {run.words.map((word, j) => <StyledText key={j} word={word} />)}
    </Marked>)}</Block>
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
      if (part.kind === "changedProse") return <ChangedPart key={i} kind="changed"><ProseWords tag={part.tag} words={part.words} /></ChangedPart>;
      return <ChangedPart key={i} kind={part.kind}>
        {part.block.display === "rendered"
          ? <Formatted source={part.block.source} />
          : <div className="page-change__source">{part.block.source}</div>}
      </ChangedPart>;
    })}
  </div>;
}

export default PageChangeView;
