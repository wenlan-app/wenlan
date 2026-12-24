// SPDX-License-Identifier: AGPL-3.0-only
import { ensureSyntaxTree } from "@codemirror/language";
import { type ChangeSpec, EditorSelection, type EditorState, type Line, type TransactionSpec } from "@codemirror/state";
import { findFrontmatterEnd } from "./steadyMarks";

/**
 * Bold, italic and strikethrough on whatever text is selected: part of a word,
 * text that is half bold already, or several lines. Each line gets marks of
 * its own, they never cross another format's, and a change that Markdown would
 * not read back as asked is not made.
 */
export type InlineFormat = "bold" | "italic" | "strikethrough";

const NODES: Record<InlineFormat, string> = { bold: "StrongEmphasis", italic: "Emphasis", strikethrough: "Strikethrough" };
const MARKS: Record<InlineFormat, string> = { bold: "**", italic: "*", strikethrough: "~~" };
const PUNCTUATION = /[\p{P}\p{S}]/u;
const WIKI_LINK = /!?\[\[[^\]\n]+\]\]/g;
/** What stands before a line's own text: quote, callout, footnote, heading and list marks. */
const LINE_MARKS = /^((?:[ \t]*>[ \t]?)*)([ \t]*(?:\[![\w-]+\][+-]?[ \t]*|\[\^[^\]\s]+\]:[ \t]*)?)((?:#{1,6}|[-+*]|\d{1,9}[.)])(?:[ \t]+|$)(?:\[[ xX]\](?:[ \t]+|$))?)?/;

interface Span { readonly from: number; readonly to: number }

/** Something inline with marks around its text; `whole` when formats go around it, never into it. */
export interface InlineNode extends Span {
  readonly name: string;
  readonly openTo: number;
  readonly closeFrom: number;
  readonly whole: boolean;
}

/** Where a line's own text starts, or null on a line that holds code, page properties or only marks. */
export function lineTextStart(state: EditorState, line: Line): number | null {
  const tree = ensureSyntaxTree(state, line.to, 100);
  if (!tree || line.from <= findFrontmatterEnd(state)) return null;
  const [marks, quote, , own = ""] = LINE_MARKS.exec(line.text)!;
  const nameAt = (at: number) => tree.resolveInner(line.from + at, 1);
  for (let node = nameAt(marks.length); node.parent; node = node.parent) {
    if (/^(FencedCode|CodeBlock|HTMLBlock|CommentBlock|LinkReference|HorizontalRule|TableDelimiter)$/.test(node.name)) return null;
  }
  const first = nameAt(Math.max(0, line.text.search(/[^\s>]/)));
  if (first.name === "HeaderMark" && first.parent?.name.startsWith("Setext")) return null;
  if (quote && nameAt(quote.search(/\S/)).name !== "QuoteMark") return line.from;
  // In a table's cell "# " is only text.
  const isMark = own && /^(HeaderMark|ListMark)$/.test(nameAt(marks.length - own.length).name);
  if (!quote && own && !isMark) return line.from;
  // A quote or a list right inside a list item: such a line is left alone.
  if (isMark && /^(HeaderMark|ListMark|QuoteMark)$/.test(nameAt(marks.length).name)) return null;
  return line.from + marks.length - (isMark ? 0 : own.length);
}

/** The inline elements on a line, outer ones first. */
export function inlineNodes(state: EditorState, line: Line): InlineNode[] {
  const found: InlineNode[] = [];
  ensureSyntaxTree(state, line.to, 100)?.iterate({
    from: line.from,
    to: line.to,
    enter({ name, from, to, node }) {
      if (from >= line.to || to <= line.from) return undefined;
      if (/^(StrongEmphasis|Emphasis|Strikethrough|Link)$/.test(name)) {
        const marks = node.getChildren(name === "Link" ? "LinkMark" : name === "Strikethrough" ? "StrikethroughMark" : "EmphasisMark");
        const close = name === "Link" ? marks[1] : marks[marks.length - 1];
        if (marks.length < 2) return undefined;
        found.push({ name, from, to, openTo: marks[0].to, closeFrom: close.from, whole: false });
      } else if (/^(InlineCode|Image|Autolink|URL|HTMLTag|Escape|Entity)$/.test(name)) {
        found.push({ name, from, to, openTo: from, closeFrom: to, whole: true });
        return false;
      }
      return undefined;
    },
  });
  for (const match of line.text.matchAll(WIKI_LINK)) {
    const from = line.from + match.index;
    const to = from + match[0].length;
    if (found.some((node) => node.name === "InlineCode" && node.from < to && from < node.to)) continue;
    // Markdown reads `[Page]` inside `[[Page]]` as a link of its own.
    for (let i = found.length - 1; i >= 0; i--) if (found[i].from >= from && found[i].to <= to) found.splice(i, 1);
    found.push({ name: "WikiLink", from, to, openTo: from, closeFrom: to, whole: true });
  }
  return found.sort((a, b) => a.from - b.from || b.to - a.to);
}

/** The selected text of each line, without the marks before it and the spaces around it. */
export function selectedText(state: EditorState): Array<Span & { line: Line; nodes: InlineNode[] }> {
  const { ranges } = state.selection;
  // Read once to the end: asking line by line costs a long page dearly.
  if (!ensureSyntaxTree(state, state.doc.lineAt(ranges[ranges.length - 1].to).to, 1000)) return [];
  return ranges.flatMap((range) => {
    const parts: Array<Span & { line: Line; nodes: InlineNode[] }> = [];
    const last = state.doc.lineAt(range.to).number;
    for (let number = state.doc.lineAt(range.from).number; number <= last; number++) {
      const line = state.doc.line(number);
      const start = lineTextStart(state, line);
      if (start === null) continue;
      let span = trimmed(state, { from: Math.max(range.from, start), to: Math.min(range.to, line.to) });
      if (!span) continue;
      const nodes = inlineNodes(state, line);
      for (const node of nodes) {
        // Half of a link or of a piece of code cannot have a format of its own.
        if (node.whole && node.from < span.to && span.from < node.to) {
          span = { from: Math.min(span.from, node.from), to: Math.max(span.to, node.to) };
        }
      }
      parts.push({ ...span, line, nodes });
    }
    return parts;
  });
}

function trimmed(state: EditorState, { from, to }: Span): Span | null {
  if (from >= to) return null;
  const text = state.sliceDoc(from, to);
  if (!text.trim()) return null;
  return { from: from + text.length - text.trimStart().length, to: to - (text.length - text.trimEnd().length) };
}

/** Whether all the selected letters have the format. Punctuation at the ends may stay outside its marks. */
export function hasFormat(state: EditorState, format: InlineFormat): boolean {
  const parts = selectedText(state);
  return parts.length > 0 && parts.every((part) => styled(state, part, part.nodes, NODES[format]));
}

function styled(state: EditorState, { from, to }: Span, nodes: readonly InlineNode[], name: string): boolean {
  const isMark = (at: number) => nodes.some((node) => !node.whole && ((at >= node.from && at < node.openTo) || (at >= node.closeFrom && at < node.to)));
  const letters: Array<{ at: number; text: string }> = [];
  for (let at = from; at < to; at++) {
    const text = state.sliceDoc(at, at + 1);
    if (text.trim() && !isMark(at)) letters.push({ at, text });
  }
  const isWord = ({ text }: { text: string }) => !PUNCTUATION.test(text);
  const first = letters.findIndex(isWord);
  const words = first < 0 ? letters : letters.slice(first, letters.length - [...letters].reverse().findIndex(isWord));
  return words.length > 0 && words.every(({ at }) => nodes.some((node) => node.name === name && at >= node.openTo && at < node.closeFrom));
}

/** Puts the format on the selected text, or takes it off when all of it has it. */
export function toggleFormat(state: EditorState, format: InlineFormat): TransactionSpec | null {
  const on = !hasFormat(state, format);
  const changes: Array<{ from: number; to: number; insert?: string }> = [];
  const mark = MARKS[format];
  for (const part of selectedText(state)) {
    if (on && styled(state, part, part.nodes, NODES[format])) continue;
    const same = part.nodes.filter((node) => node.name === NODES[format] && node.from <= part.to && part.from <= node.to);
    if (same.some((node) => node.from < part.line.from || node.to > part.line.to)) return null;
    const others = part.nodes.filter((node) => node.name !== NODES[format]);
    const wanted: Span[] = on
      ? [{ from: Math.min(part.from, ...same.map((node) => node.from)), to: Math.max(part.to, ...same.map((node) => node.to)) }]
      : same.flatMap((node) => [
        { from: node.openTo, to: Math.min(part.from, node.closeFrom) },
        { from: Math.max(part.to, node.openTo), to: node.closeFrom },
      ]);
    const gone = same.flatMap((node) => [{ from: node.from, to: node.openTo }, { from: node.closeFrom, to: node.to }]);
    changes.push(...gone);
    for (const span of wanted) {
      for (const { from, to } of pieces(state, span, others, gone, part.line)) {
        changes.push({ from, to: from, insert: mark }, { from: to, to, insert: mark });
      }
    }
  }
  if (!changes.length) return null;
  const set = state.changes(changes as ChangeSpec[]);
  if (set.apply(state.doc).eq(state.doc)) return null;
  const selection = EditorSelection.create(state.selection.ranges.map((range) => {
    const from = set.mapPos(range.from, 1);
    const to = Math.max(from, set.mapPos(range.to, -1));
    return range.anchor <= range.head ? EditorSelection.range(from, to) : EditorSelection.range(to, from);
  }), state.selection.mainIndex);
  const spec: TransactionSpec = { changes: set, selection };
  // Markdown has the last word: marks it would show as plain stars are not written.
  const next = state.update({ ...spec, filter: false }).state;
  return hasFormat(next, format) === on && !leavesMarks(next, mark) ? spec : null;
}

/** A mark of ours that Markdown reads as text. */
function leavesMarks(state: EditorState, mark: string): boolean {
  return selectedText(state).some(({ line, nodes }) => {
    const start = lineTextStart(state, line) ?? line.from;
    for (let at = line.text.indexOf(mark, start - line.from); at >= 0; at = line.text.indexOf(mark, at + mark.length)) {
      const pos = line.from + at;
      if (!nodes.some((node) => node.whole ? pos >= node.from && pos < node.to
        : (pos >= node.from && pos < node.openTo) || (pos >= node.closeFrom && pos < node.to))) return true;
    }
    return false;
  });
}

/** The stretches of `span` to put marks around, so that they cross no other element and Markdown takes them. */
function pieces(state: EditorState, span: Span, others: readonly InlineNode[], gone: readonly Span[], line: Line): Span[] {
  const isGone = (at: number) => gone.some((mark) => at >= mark.from && at < mark.to);
  const spaceAt = (at: number) => !state.sliceDoc(at, at + 1).trim();
  let { from, to } = span;
  for (;;) {
    while (from < to && (isGone(from) || spaceAt(from))) from++;
    while (from < to && (isGone(to - 1) || spaceAt(to - 1))) to--;
    if (from >= to) return [];
    const crossed = others.find((node) => !node.whole && node.from < to && from < node.to
      && !(from <= node.from && to >= node.to) && !(from >= node.openTo && to <= node.closeFrom));
    if (crossed) return split(crossed);
    let before = from - 1;
    while (before >= line.from && isGone(before)) before--;
    let after = to;
    while (after < line.to && isGone(after)) after++;
    const isWord = (at: number) => at >= line.from && at < line.to && !spaceAt(at) && !PUNCTUATION.test(state.sliceDoc(at, at + 1));
    // A mark between a letter and punctuation does not count: "字**“好”**" stays plain.
    if (isWord(before) && !isWord(from)) {
      const node = others.find((item) => item.from === from);
      if (node && !node.whole) return split(node);
      from = node ? node.to : from + 1;
    } else if (isWord(after) && !isWord(to - 1)) {
      const node = others.find((item) => item.to === to);
      if (node && !node.whole) return split(node);
      to = node ? node.from : to - 1;
    } else return [{ from, to }];
  }

  function split(node: InlineNode): Span[] {
    return [
      { from, to: Math.min(to, node.from) },
      { from: Math.max(from, node.openTo), to: Math.min(to, node.closeFrom) },
      { from: Math.max(from, node.to), to },
    ].flatMap((piece) => piece.from < piece.to ? pieces(state, piece, others, gone, line) : []);
  }
}

/** The one selected stretch a piece of code or a link can be made of. */
function onePart(state: EditorState) {
  const parts = state.selection.ranges.length === 1 ? selectedText(state) : [];
  if (parts.length !== 1) return null;
  const [part] = parts;
  let { from, to } = part;
  // A format picked in half goes along whole.
  for (const node of [...part.nodes].reverse()) {
    if (node.from < to && from < node.to && !(from >= node.openTo && to <= node.closeFrom)) {
      from = Math.min(from, node.from);
      to = Math.max(to, node.to);
    }
  }
  return { ...part, from, to };
}

const FORMATS = /^(StrongEmphasis|Emphasis|Strikethrough)$/;

/** The part's words, without the format marks among them. */
function plainText(state: EditorState, { from, to, nodes }: Span & { nodes: readonly InlineNode[] }): string {
  let text = "";
  for (let at = from; at < to; at++) {
    if (!nodes.some((node) => FORMATS.test(node.name) && ((at >= node.from && at < node.openTo) || (at >= node.closeFrom && at < node.to)))) {
      text += state.sliceDoc(at, at + 1);
    }
  }
  return text;
}

export function isCode(state: EditorState): boolean {
  const part = onePart(state);
  return !!part?.nodes.some((node) => node.name === "InlineCode" && node.from === part.from && node.to === part.to);
}

/** Makes the selected text code, or plain again. Code shows marks as they are, so formats in it go. */
export function toggleCode(state: EditorState): TransactionSpec | null {
  const part = onePart(state);
  if (!part) return null;
  const { from, to } = part;
  let insert: string;
  if (isCode(state)) {
    const [, ticks, text] = /^(`+)([\s\S]*)\1$/.exec(state.sliceDoc(from, to)) ?? [];
    if (!ticks || (/[[\]]/.test(text) && part.nodes.some((node) => node.name === "Link" && node.from < from && node.to > to))) return null;
    insert = text;
    return { changes: { from, to, insert }, selection: { anchor: from, head: from + insert.length } };
  }
  if (part.nodes.some((node) => !FORMATS.test(node.name) && node.from < to && from < node.to)) return null;
  insert = plainText(state, part);
  if (insert.includes("`")) return null;
  return { changes: { from, to, insert: `\`${insert}\`` }, selection: { anchor: from + 1, head: from + 1 + insert.length } };
}

export interface LinkSpot extends Span {
  /** The link the selected text is in already. */
  readonly link: InlineNode | null;
  /** Where that link leads: an address, or a page's title. */
  readonly target: string;
  /** Where the link's address is written. */
  readonly address?: Span;
}

/** Where a link would go, or null when the selected text cannot be one link. */
export function linkSpot(state: EditorState): LinkSpot | null {
  const part = onePart(state);
  if (!part) return null;
  const link = part.nodes.find((node) => /^(Link|WikiLink)$/.test(node.name) && node.from <= part.from && node.to >= part.to);
  if (link) {
    if (link.name === "WikiLink") {
      const text = state.sliceDoc(link.from, link.to);
      return text.startsWith("!") ? null : { from: link.from, to: link.to, link, target: text.slice(2, -2).split("|")[0] };
    }
    if (link.to > part.line.to || !state.sliceDoc(link.closeFrom, link.to).startsWith("](") || /[[\]]/.test(state.sliceDoc(link.openTo, link.closeFrom))) return null;
    const address = part.nodes.find((node) => node.name === "URL" && node.from > link.closeFrom && node.to < link.to);
    return { from: link.from, to: link.to, link, address, target: address ? state.sliceDoc(address.from, address.to).replace(/^<|>$/g, "") : "" };
  }
  // Right after "!" it would be a picture.
  if (state.sliceDoc(Math.max(0, part.from - 1), part.from) === "!") return null;
  if (part.nodes.some((node) => /^(Link|WikiLink|Image|Autolink|URL)$/.test(node.name) && node.from < part.to && part.from < node.to)) return null;
  if (/[[\]]/.test(state.sliceDoc(part.from, part.to))) return null;
  return { from: part.from, to: part.to, link: null, target: "" };
}

/** An address as typed or pasted, made whole; null when it is not one. */
export function linkAddress(typed: string): string | null {
  const text = typed.trim();
  if (!text || /\s/.test(text)) return null;
  if (/^(https?:\/\/|mailto:)\S/i.test(text)) return text;
  if (/^[\w.+-]+@[\w-]+(\.[\w-]+)+$/.test(text)) return `mailto:${text}`;
  return /^[\p{L}\p{N}-]+(\.[\p{L}\p{N}-]+)*\.\p{L}{2,}(:\d+)?([/?#]\S*)?$/u.test(text) ? `https://${text}` : null;
}

/** Links the selected text to an address or a page, or takes its link off (null). */
export function setLink(state: EditorState, to: { address: string } | { page: string } | null): TransactionSpec | null {
  const spot = linkSpot(state);
  if (!spot || (!to && !spot.link)) return null;
  const { link } = spot;
  const nodes = inlineNodes(state, state.doc.lineAt(spot.from));
  let label: Span = spot;
  if (link?.name === "Link") label = { from: link.openTo, to: link.closeFrom };
  else if (link) {
    const text = state.sliceDoc(link.from, link.to);
    label = { from: link.from + (text.indexOf("|") + 1 || 2), to: link.to - 2 };
  }
  const words = state.sliceDoc(label.from, label.to);
  let insert = words;
  if (to && "address" in to) {
    const address = to.address.replace(/[()<>\\]/g, (ch) => `%${ch.charCodeAt(0).toString(16).toUpperCase()}`);
    const end = spot.address ? state.sliceDoc(spot.address.to, spot.to) : ")";
    insert = `[${words}](${address}${end}`;
  } else if (to) {
    // A page link's words are plain: no formats, code or escapes, and no pipe.
    const plain = plainText(state, { ...label, nodes }).replace(/`/g, "").replace(/\\(?=[\p{P}\p{S}])/gu, "").replace(/[|]/g, " ");
    if (/[[\]]/.test(plain)) return null;
    insert = plain === to.page ? `[[${to.page}]]` : `[[${to.page}|${plain}]]`;
  }
  return { changes: { from: spot.from, to: spot.to, insert }, selection: { anchor: spot.from + insert.length } };
}
