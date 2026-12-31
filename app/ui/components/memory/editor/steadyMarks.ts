// SPDX-License-Identifier: AGPL-3.0-only
//
// Clicking and typing never move the text. Markdown marks stay hidden while
// the caret is beside them; the one exception is an inline element (bold,
// link, code…) the arrow keys walk up to, which shows its marks to edit.
//
// Because the marks are hidden, edits must not break them by accident: this
// file keeps the caret out of hidden marks and keeps marks in pairs.
import { syntaxTree } from "@codemirror/language";
import {
  ChangeSet,
  EditorSelection,
  EditorState,
  Prec,
  StateEffect,
  StateField,
  type Text,
  type ChangeSpec,
  type Extension,
  type Line,
  type TransactionSpec,
  Transaction,
} from "@codemirror/state";
import { type Command, EditorView, keymap } from "@codemirror/view";

interface Span {
  from: number;
  to: number;
}

/** An inline element and the text between its opening and closing marks. */
interface InlineElement extends Span {
  openTo: number;
  closeFrom: number;
  /** False for an element with no text of its own, such as a bare URL. */
  paired: boolean;
  /** Its marks only count beside text, so no space may touch their inside. */
  tight: boolean;
  /** Where the bar of `[[Page|other words]]` stands. */
  barAt?: number;
}

interface CodeFences {
  opening: Line;
  closing: Line;
  /** The opening mark itself, after any list or quote marks on its line. */
  markFrom: number;
}

type SyntaxNode = ReturnType<ReturnType<typeof syntaxTree>["resolveInner"]>;

const WIKI_LINK = /(?<!!)\[\[([^\]\n]+)\]\]/g;
const BLOCK_CODE = /^(FencedCode|CodeBlock|HTMLBlock|CommentBlock)$/;
const BLOCK_MARKS = /^(?: {0,3}>[ \t]?)*(?: {0,3}#{1,6}[ \t])?/;
const CALLOUT_MARK = /^\[![A-Za-z0-9_-]+\][+-]?(?:[ \t]|$)/;

function hasAncestor(node: SyntaxNode, names: RegExp): boolean {
  for (let current: SyntaxNode | null = node; current; current = current.parent) {
    if (names.test(current.name)) return true;
  }
  return false;
}

/**
 * Where a line's text starts after its hidden heading, quote and callout
 * marks, or null when it has none. A mark still being typed ("#", ">") has
 * no space after it yet and stays visible.
 */
export function hiddenPrefixEnd(state: EditorState, line: Line): number | null {
  const marks = BLOCK_MARKS.exec(line.text)![0];
  if (!marks.trim() || line.from <= findFrontmatterEnd(state)) return null;
  const node = syntaxTree(state).resolveInner(line.from + marks.search(/\S/), 1);
  if (hasAncestor(node, BLOCK_CODE)) return node.name === "QuoteMark" ? hiddenQuoteEnd(state, line) : null;
  if (marks === ">" && isLoneQuoteMark(state, line)) return null;
  const callout = marks.includes(">") ? CALLOUT_MARK.exec(line.text.slice(marks.length)) : null;
  return line.from + marks.length + (callout?.[0].length ?? 0);
}

const frontmatterEnds = new WeakMap<Text, number>();

/** Where the page's opening `---` properties end, or -1 without any. */
export function findFrontmatterEnd({ doc }: EditorState): number {
  const known = frontmatterEnds.get(doc);
  if (known !== undefined) return known;
  let end = -1;
  if (doc.line(1).text === "---") {
    for (let lineNumber = 2; lineNumber <= doc.lines && end < 0; lineNumber += 1) {
      const line = doc.line(lineNumber);
      if (line.text === "---" || line.text === "...") end = line.to;
    }
  }
  frontmatterEnds.set(doc, end);
  return end;
}

/** Where a line's text starts after the marks of the quotes it is in. */
function hiddenQuoteEnd(state: EditorState, line: Line): number | null {
  const mark = /^(?: {0,3}>)/.exec(line.text);
  if (!mark) return null;
  let depth = 0;
  for (let node: SyntaxNode | null = syntaxTree(state).resolveInner(line.from + mark[0].length, -1); node; node = node.parent) {
    if (node.name === "Blockquote") depth += 1;
  }
  const marks = depth ? new RegExp(`^(?: {0,3}>[ \\t]?){1,${depth}}`).exec(line.text)?.[0] : null;
  return marks ? line.from + marks.length : null;
}

/** A ">" with nothing around it: still being typed, not yet a quote. */
export function isLoneQuoteMark(state: EditorState, line: Line): boolean {
  if (line.text.trim() !== ">" || /\s$/.test(line.text)) return false;
  const quoted = (number: number) =>
    number >= 1 && number <= state.doc.lines && /^ {0,3}>/.test(state.doc.line(number).text);
  return !quoted(line.number - 1) && !quoted(line.number + 1);
}

/** The inline elements touching a range, outer ones before the ones inside. */
function inlineElements(state: EditorState, from: number, to: number): InlineElement[] {
  const elements: InlineElement[] = [];
  const first = state.doc.lineAt(from);
  const last = state.doc.lineAt(to);
  const tree = syntaxTree(state);
  const text = state.sliceDoc(first.from, last.to);
  for (const match of text.matchAll(WIKI_LINK)) {
    const start = first.from + match.index;
    if (hasAncestor(tree.resolveInner(start, 1), /Code|HTMLBlock/)) continue;
    const end = start + match[0].length;
    const bar = match[1].indexOf("|");
    elements.push({
      from: start,
      to: end,
      openTo: start + 2 + bar + 1,
      closeFrom: end - 2,
      paired: true,
      tight: false,
      ...(bar > 0 ? { barAt: start + 2 + bar } : {}),
    });
  }
  tree.iterate({
    from: first.from,
    to: last.to,
    enter({ name, node }) {
      const whole = () => elements.push({
        from: node.from, to: node.to, openTo: node.from, closeFrom: node.to, paired: false, tight: false,
      });
      if (name === "HorizontalRule" || name === "URL") return void whole();
      const mark = {
        StrongEmphasis: "EmphasisMark",
        Emphasis: "EmphasisMark",
        Strikethrough: "StrikethroughMark",
        InlineCode: "CodeMark",
        Link: "LinkMark",
      }[name];
      if (!mark) return;
      const marks = node.getChildren(mark);
      if (marks.length < 2) return;
      if (name === "Link" && !node.getChild("URL")) return void whole();
      elements.push({
        from: node.from,
        to: node.to,
        openTo: marks[0].to,
        closeFrom: (name === "Link" ? marks[1] : marks[marks.length - 1]).from,
        paired: true,
        tight: name !== "InlineCode" && name !== "Link",
      });
    },
  });
  return elements
    .filter((element) => element.from <= to && element.to >= from)
    .sort((a, b) => a.from - b.from || b.to - a.to);
}

/** The fence lines of the closed, non-empty code block around a position. */
export function codeFencesAt(state: EditorState, pos: number): CodeFences | null {
  for (const side of [1, -1] as const) {
    for (let node: SyntaxNode | null = syntaxTree(state).resolveInner(pos, side); node; node = node.parent) {
      if (node.name !== "FencedCode") continue;
      const opening = state.doc.lineAt(node.from);
      const closing = state.doc.lineAt(node.to);
      if (node.getChildren("CodeMark").length < 2 || closing.number - opening.number < 2) return null;
      return { opening, closing, markFrom: node.from };
    }
  }
  return null;
}

/** A position at a line's hidden marks, moved to the text after them. */
function afterQuoteMarks(state: EditorState, pos: number): number {
  return Math.max(pos, hiddenPrefixEnd(state, state.doc.lineAt(pos)) ?? pos);
}

/**
 * Where the code starts on a line of quoted or listed code picked from its very
 * beginning. Without the quote's marks or the list's indent the block breaks.
 */
function nestedCodeStart(state: EditorState, pos: number): number | null {
  const line = state.doc.lineAt(pos);
  if (pos !== line.from) return null;
  let start = afterQuoteMarks(state, pos);
  const fences = codeFencesAt(state, start);
  if (!fences || line.from <= fences.opening.from || line.from >= fences.closing.from) return null;
  if (start === pos) {
    const indent = /^ */.exec(fences.opening.text)![0].length;
    start += Math.min(indent, /^ */.exec(line.text)![0].length);
  }
  return start > pos ? start : null;
}

/** Whether a line is a fence that stays when what is above it, up to `from`, goes. */
function isKeptFence(state: EditorState, line: Line, from: number): boolean {
  const fences = codeFencesAt(state, line.from);
  return fences?.opening.from === line.from || (fences?.closing.from === line.from && from > fences.opening.from);
}

const revealMark = StateEffect.define<Span | null>();

const revealedMark = StateField.define<Span | null>({
  create: () => null,
  update(value, transaction) {
    for (const effect of transaction.effects) if (effect.is(revealMark)) return effect.value;
    if (!transaction.selection && !transaction.docChanged) return value;
    const { state } = transaction;
    const caret = state.selection.main;
    if (state.selection.ranges.length !== 1 || !caret.empty) return null;
    if (value) {
      // Typing just outside the element leaves it.
      const from = transaction.changes.mapPos(value.from, 1);
      const to = transaction.changes.mapPos(value.to, -1);
      if (from <= caret.head && caret.head <= to) return { from, to };
    }
    if (transaction.isUserEvent("input")) {
      // The fence being typed stays in view until the caret leaves its line.
      const fences = codeFencesAt(state, caret.head);
      const line = state.doc.lineAt(caret.head);
      // So does a link's address: hidden, it would be typed blind.
      const address = inlineElements(state, caret.head, caret.head)
        .find((element) => element.paired && element.closeFrom < caret.head && caret.head < element.to);
      if (address) return { from: address.from, to: address.to };
      return fences && (line.from === fences.opening.from || line.from === fences.closing.from)
        ? { from: line.from, to: line.to }
        : null;
    }
    const byKeyboard = transaction.isUserEvent("select")
      && !transaction.isUserEvent("select.pointer")
      && !transaction.isUserEvent("select.search");
    if (!byKeyboard) return null;
    const reached = inlineElements(state, caret.head, caret.head).find((element) =>
      [element.from, element.openTo, element.closeFrom, element.to].includes(caret.head));
    return reached ? { from: reached.from, to: reached.to } : null;
  },
});

/** Whether the arrow keys walked up to this element, so it shows its marks. */
export function markIsRevealed(state: EditorState, from: number, to: number): boolean {
  const revealed = state.field(revealedMark, false);
  return !!revealed && revealed.from <= from && to <= revealed.to;
}

/**
 * Bold (or italic, struck) text just given a trailing space, `**two |**`:
 * Markdown stops reading it as bold until the next letter. It keeps its look
 * so its marks do not blink between words.
 */
export function pausedEmphasis(state: EditorState): (Span & { openTo: number; closeFrom: number; mark: string }) | null {
  const caret = state.selection.main;
  if (!caret.empty) return null;
  const line = state.doc.lineAt(caret.head);
  const column = caret.head - line.from;
  const mark = /^(?:\*\*|__|~~|\*|_)/.exec(line.text.slice(column))?.[0];
  const before = line.text.slice(0, column);
  if (!mark || !/\S[ \t]+$/.test(before)) return null;
  const open = before.lastIndexOf(mark);
  if (open < 0 || !/^\S/.test(before.slice(open + mark.length))) return null;
  if (hasAncestor(syntaxTree(state).resolveInner(caret.head, -1), /Code/)) return null;
  return {
    from: line.from + open,
    openTo: line.from + open + mark.length,
    closeFrom: caret.head,
    to: caret.head + mark.length,
    mark,
  };
}

/** Where a caret aimed at a hidden mark comes to rest instead. */
function restingCaret(transaction: Transaction): number {
  const { state, startState } = transaction;
  let head = state.selection.main.head;
  const line = state.doc.lineAt(head);
  const prefixEnd = hiddenPrefixEnd(state, line) ?? 0;
  const fences = codeFencesAt(state, Math.max(head, prefixEnd));
  if (fences && !transaction.isUserEvent("input") && !markIsRevealed(state, line.from, line.to)) {
    const onOpening = line.from === fences.opening.from;
    if (onOpening || line.from === fences.closing.from) {
      const firstLine = state.doc.line(fences.opening.number + 1);
      const firstCode = hiddenPrefixEnd(state, firstLine) ?? firstLine.from;
      const lastCode = fences.closing.from - 1;
      const start = startState.selection.main.head;
      const leaving = !transaction.docChanged && !transaction.isUserEvent("select.pointer")
        && start >= firstCode && start <= lastCode;
      if (!leaving) return onOpening ? firstCode : lastCode;
      if (onOpening) return fences.opening.from > 0 ? fences.opening.from - 1 : start;
      return fences.closing.to < state.doc.length ? fences.closing.to + 1 : start;
    }
  }
  // A callout's mark being typed keeps the caret inside it.
  if (transaction.isUserEvent("input") && head > line.from + BLOCK_MARKS.exec(line.text)![0].length) return head;
  head = Math.max(head, prefixEnd);
  if (transaction.isUserEvent("select.pointer")) {
    // A click at either end of an element lands outside it, so what is typed
    // next is plain text.
    const elements = inlineElements(state, head, head)
      .filter((element) => element.paired && !markIsRevealed(state, element.from, element.to));
    for (const element of [...elements].reverse()) {
      if (head === element.openTo) head = element.from;
      else if (head === element.closeFrom) head = element.to;
    }
  }
  return head;
}

const keepCaretOutOfMarks = EditorState.transactionFilter.of((transaction) => {
  if (!transaction.selection && !transaction.docChanged) return transaction;
  if (transaction.isUserEvent("input.type.compose") || transaction.newSelection.ranges.length !== 1) return transaction;
  let range = transaction.newSelection.main;
  if (range.empty) {
    const head = restingCaret(transaction);
    return head === range.head
      ? transaction
      : [transaction, { selection: EditorSelection.cursor(head), sequential: true }];
  }
  if (transaction.docChanged) return transaction;
  const line = transaction.newDoc.lineAt(range.from);
  // A triple click picks the line, not the line break after it, so what is
  // typed or pasted over it stays off the next line.
  const byPointer = transaction.isUserEvent("select.pointer");
  const code = byPointer ? nestedCodeStart(transaction.startState, range.from) : null;
  const start = code ?? hiddenPrefixEnd(transaction.startState, line);
  if (byPointer && line.to > (code ?? line.from) && range.from === line.from && range.to === line.to + 1) {
    range = range.anchor < range.head
      ? EditorSelection.range(range.from, range.to - 1)
      : EditorSelection.range(range.to - 1, range.from);
  }
  const picked = range === transaction.newSelection.main ? transaction : [transaction, { selection: range, sequential: true }];
  if (range.to > line.to) return picked;
  // Selecting a heading's text leaves its hidden mark out, so typing over it
  // keeps the heading.
  if (start === null || range.from >= start || range.to <= start) return picked;
  return [transaction, {
    selection: range.anchor < range.head
      ? EditorSelection.single(start, range.to)
      : EditorSelection.single(range.anchor, start),
    sequential: true,
  }];
});

/**
 * What to change instead, so marks stay in pairs, and where the caret and the
 * typed text go; or null when the edit breaks no mark.
 */
function keepMarksPaired(
  state: EditorState, from: number, to: number, typed: string,
): { changes: ChangeSpec[]; at: number; insert: string } | null {
  const code = nestedCodeStart(state, from);
  if (typed && code !== null && to > code) {
    const stop = to === state.doc.lineAt(to).from ? to - 1 : to;
    return keepMarksPaired(state, code, stop, typed)
      ?? { changes: [{ from: code, to: stop, insert: typed }], at: code, insert: typed };
  }
  const above = codeFencesAt(state, from)?.closing;
  if (above && from >= above.from && to >= above.to && !markIsRevealed(state, above.from, above.to)) {
    // Only the hidden fence is picked: what is typed goes on in the code.
    if (to === above.to) return { changes: [{ from: above.from - 1, insert: typed }], at: above.from - 1, insert: typed };
    // Picked from below up to a hidden closing fence: the fence stays.
    const start = above.to + 1;
    return keepMarksPaired(state, start, to, typed) ?? { changes: [{ from: start, to, insert: typed }], at: start, insert: typed };
  }
  const kept: Span[] = [];
  const extra: Span[] = [];
  const spaces: ChangeSpec[] = [];
  let end = to;
  let at = from;
  let insert = typed;

  const lastLine = state.doc.lineAt(to);
  const prefixEnd = hiddenPrefixEnd(state, lastLine);
  const joins = from > state.doc.lineAt(from).from && from < lastLine.from && !typed.endsWith("\n");
  // Joined to the line above, a heading or quote becomes part of its text.
  if (joins && prefixEnd !== null && to < prefixEnd) end = prefixEnd;
  // Whole lines picked with a triple click: what is typed takes their place,
  // and the line below stays its own.
  if (typed && !typed.endsWith("\n") && (prefixEnd !== null || isKeptFence(state, lastLine, from)) && to === lastLine.from && from === state.doc.lineAt(from).from) {
    end = to - 1;
  }

  for (const pos of [from, to]) {
    const fences = codeFencesAt(state, afterQuoteMarks(state, pos));
    if (!fences) continue;
    const { opening, closing } = fences;
    const touches = (fence: Line) => to >= fence.from && to <= Math.max(fence.from, hiddenPrefixEnd(state, fence) ?? 0);
    if (from <= opening.from && touches(closing)) {
      extra.push({ from: to, to: closing.to });
      continue;
    }
    // Ending just before a fence, the edit leaves it a line of its own.
    const fence = [opening, closing].find((line) => from < line.from && touches(line));
    if (fence && from > state.doc.lineAt(from).from) {
      end = fence.from - 1;
      if (typed.endsWith("\n")) {
        // A new empty line in quoted code keeps the quote's marks.
        insert = typed.trim() ? typed.slice(0, -1) : typed + state.sliceDoc(fence.from, afterQuoteMarks(state, fence.from));
      }
      break;
    }
    const takesOpening = from <= opening.from && to > fences.markFrom && to < closing.from;
    const takesClosing = from > opening.to && from < closing.from && to >= closing.to;
    // Half a code block's fences would turn the rest of the page into code.
    if (takesOpening) extra.push({ from: closing.from - 1, to: closing.to });
    if (takesClosing) extra.push({ from: fences.markFrom, to: afterQuoteMarks(state, opening.to + 1) });
  }

  const touched = inlineElements(state, from, end).filter((element) =>
    element.paired && element.from < end && element.to > from
    && !(from <= element.from && element.to <= end)
    && !markIsRevealed(state, element.from, element.to));
  const text = (span: Span) => state.sliceDoc(span.from, span.to);
  const opened = touched.find((element) => from >= element.openTo && end >= element.to);
  const closed = touched.find((element) => from <= element.from && end <= element.closeFrom);
  // From one bold into another, what is left of both is a single bold.
  const merges = opened && closed && opened !== closed
    && text({ from: opened.from, to: opened.openTo }) === text({ from: closed.from, to: closed.openTo })
    && text({ from: opened.closeFrom, to: opened.to }) === text({ from: closed.closeFrom, to: closed.to })
    && (opened.tight || text({ from: opened.from, to: opened.openTo }).startsWith("`"))
    && from > opened.openTo && end < closed.closeFrom;
  const newLine = typed.includes("\n");
  // What stays of an element's text, its emptied inner elements left out.
  const remains = (element: InlineElement) => {
    const typedInside = from >= element.openTo && !(newLine && end >= element.closeFrom);
    let left = typedInside ? typed.trim() : "";
    for (let pos = element.openTo; pos < element.closeFrom; pos += 1) {
      if (pos >= from && pos < end) pos = end - 1;
      else if (!extra.some((span) => span.from <= pos && pos < span.to)) left += state.sliceDoc(pos, pos + 1);
    }
    return left.trim() !== "";
  };
  for (const element of [...touched].reverse()) {
    if (merges && (element === opened || element === closed)) continue;
    // Backspace over the other words of `[[Page|words]]`, or over the bar,
    // leaves the link to the page.
    if (element.barAt && from >= element.barAt && end <= element.closeFrom && !newLine && state.selection.main.empty) continue;
    if (!remains(element)) {
      extra.push({ from: element.from, to: element.openTo }, { from: element.closeFrom, to: element.to });
      continue;
    }
    const takesOpen = from < element.openTo;
    const takesClose = end > element.closeFrom || (newLine && end === element.closeFrom);
    if (takesOpen) kept.push({ from: element.from, to: element.openTo });
    if (takesClose) kept.push({ from: element.closeFrom, to: element.to });
    // A new line starts after the element, not between its marks.
    if (takesClose && newLine) at = Math.max(at, element.to);
    if (!element.tight || touched.length > 1 || (typed && !newLine && from >= element.openTo)) continue;
    if (takesClose) {
      const space = /[ \t]+$/.exec(state.sliceDoc(element.openTo, from))?.[0];
      if (space) spaces.push({ from: from - space.length, to: from });
      if (space && !newLine) spaces.push({ from: element.to, insert: space });
      if (space && newLine && !/^\s/.test(typed)) insert = space + typed;
    } else if (from <= element.openTo) {
      const space = /^[ \t]+/.exec(state.sliceDoc(end, element.closeFrom))?.[0];
      if (space) {
        spaces.push({ from: end, to: end + space.length }, { from: element.from, insert: space });
        at = Math.min(at, element.from);
      }
    }
  }
  if (end === to && at === from && kept.length === 0 && extra.length === 0 && spaces.length === 0) return null;

  const changes: ChangeSpec[] = insert ? [{ from: at, insert }] : [];
  const cut = (span: Span) => {
    let next = span.from;
    for (const mark of [...kept].sort((a, b) => a.from - b.from)) {
      if (mark.to <= next || mark.from >= span.to) continue;
      if (mark.from > next) changes.push({ from: next, to: mark.from });
      next = Math.max(next, mark.to);
    }
    if (next < span.to) changes.push({ from: next, to: span.to });
  };
  cut({ from, to: end });
  for (const span of extra) {
    if (span.from < from) changes.push({ from: span.from, to: Math.min(span.to, from) });
    if (span.to > end) changes.push({ from: Math.max(span.from, end), to: span.to });
  }
  return { changes: [...changes, ...spaces], at, insert };
}

const keepMarksWhole = EditorState.transactionFilter.of((transaction): TransactionSpec | readonly TransactionSpec[] => {
  if (!transaction.docChanged || transaction.isUserEvent("input.type.compose")) return transaction;
  const { startState } = transaction;
  const picked = startState.selection.main;
  const edits: Array<Span & { typed: string }> = [];
  transaction.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
    edits.push({ from, to, typed: inserted.toString() });
  });
  if (edits.length !== 1) return transaction;
  const { from, to, typed } = edits[0];
  if (transaction.isUserEvent("input.type") && from === to && needsCalloutSpace(startState, from) && /^[^\s+-]/.test(typed)) {
    return [transaction, {
      changes: { from, insert: " " },
      selection: EditorSelection.cursor(transaction.newSelection.main.head + 1),
      sequential: true,
    }];
  }
  // Only a deletion, or text put in place of what the person picked. Closing a
  // bracket, Replace and completions change exactly what they say they do.
  const replacesPick = !picked.empty && picked.from === from
    && (picked.to === to || (typed.includes("\n") && !startState.sliceDoc(picked.to, to).trim()))
    && (transaction.annotation(Transaction.userEvent) === "input"
      || ["input.type", "input.paste", "input.drop"].some((event) => transaction.isUserEvent(event)));
  if (from === to || !(transaction.isUserEvent("delete") || replacesPick)) return transaction;
  const paired = keepMarksPaired(startState, from, to, typed);
  if (!paired) return transaction;
  const changes = ChangeSet.of(paired.changes, startState.doc.length);
  return {
    changes,
    selection: EditorSelection.cursor(changes.mapPos(paired.at, -1) + paired.insert.length),
    effects: transaction.effects,
    scrollIntoView: true,
    userEvent: transaction.annotation(Transaction.userEvent),
  };
});

/** Directly after a callout's mark: text typed there needs a space first. */
function needsCalloutSpace(state: EditorState, pos: number): boolean {
  const line = state.doc.lineAt(pos);
  return pos === line.to && line.text.endsWith("]") && hiddenPrefixEnd(state, line) === pos;
}

/**
 * An input method writes into the page itself, past the filters above. So what
 * they would do is done just before it starts.
 */
function prepareComposition(view: EditorView): void {
  const { state } = view;
  const { from, to, empty } = state.selection.main;
  if (state.readOnly || state.selection.ranges.length !== 1) return;
  const line = state.doc.lineAt(from);
  if (empty) {
    if (needsCalloutSpace(state, from)) {
      view.dispatch({ changes: { from, insert: " " }, selection: { anchor: from + 1 }, userEvent: "input.type" });
    }
  } else if (
    keepMarksPaired(state, from, to, "x")
    // Over whole code lines the browser would leave its first letter behind.
    || ((to > line.to || !state.sliceDoc(line.from, from).trim()) && codeFencesAt(state, afterQuoteMarks(state, from)))
  ) {
    // Whole lines picked with a triple click leave their own line to write on.
    const wholeLines = from === state.doc.lineAt(from).from && to === state.doc.lineAt(to).from;
    const start = nestedCodeStart(state, from) ?? from;
    view.dispatch({ changes: { from: start, to: wholeLines ? to - 1 : to }, selection: { anchor: start }, userEvent: "delete.selection" });
  }
}

/**
 * Typing over several lines, the browser also removes hidden marks around
 * them, such as the end of a code block. So the letter is put in here instead.
 */
function typeOverLines(event: InputEvent, view: EditorView): boolean {
  const { state } = view;
  const { from, to } = state.selection.main;
  if (event.inputType !== "insertText" || !event.data || event.isComposing || view.composing) return false;
  if (state.readOnly || state.selection.ranges.length !== 1 || to <= state.doc.lineAt(from).to) return false;
  const text = event.data;
  const insert = () => state.update(state.replaceSelection(text), { userEvent: "input.type", scrollIntoView: true });
  if (!state.facet(EditorView.inputHandler).some((handler) => handler(view, from, to, text, insert))) view.dispatch(insert());
  return true;
}

const loneCaret = (state: EditorState): number | null =>
  !state.readOnly && state.selection.ranges.length === 1 && state.selection.main.empty
    ? state.selection.main.head
    : null;

/** Steps over marks hidden beside the caret, so the key acts on visible text. */
function stepOverHiddenMarks(view: EditorView, direction: -1 | 1): void {
  const start = loneCaret(view.state);
  if (start === null) return;
  let head = start;
  for (let moved = true; moved;) {
    moved = false;
    for (const element of inlineElements(view.state, head, head)) {
      if (!element.paired) continue;
      if (head !== (direction < 0 ? element.to : element.from)) continue;
      const inside = hiddenUpTo(view, head, direction);
      if (inside === null || inside <= element.from || inside >= element.to) continue;
      head = inside;
      moved = true;
    }
  }
  if (head !== start) view.dispatch({ selection: EditorSelection.cursor(head) });
}

/**
 * The far side of the hidden text beginning at the caret, if any. An element
 * drawn as one piece (a file name, a card) is hidden whole, so the caller,
 * which wants a place inside the element, does not step into it.
 */
function hiddenUpTo(view: EditorView, head: number, direction: -1 | 1): number | null {
  let far: number | null = null;
  for (const source of view.state.facet(EditorView.atomicRanges)) {
    source(view).between(head, head, (from, to) => {
      if (direction < 0 ? to === head && from < head : from === head && to > head) far = direction < 0 ? from : to;
    });
  }
  return far;
}

const deleteBackward: Command = (view) => {
  const { state } = view;
  const head = loneCaret(state);
  if (head === null) return false;
  const fences = codeFencesAt(state, head);
  const line = state.doc.lineAt(head);
  const textFrom = hiddenPrefixEnd(state, line) ?? line.from;
  if (fences && line.number === fences.opening.number + 1 && head === textFrom) {
    const { opening, closing } = fences;
    if (state.sliceDoc(opening.to + 1, closing.from).trim()) {
      // Nothing to join: show the fence instead, to change its language.
      view.dispatch({
        selection: EditorSelection.cursor(opening.to),
        effects: revealMark.of({ from: opening.from, to: opening.to }),
      });
    } else {
      view.dispatch({ changes: { from: fences.markFrom, to: closing.to }, userEvent: "delete.backward" });
    }
    return true;
  }
  if (fences && line.number > fences.opening.number && head === textFrom && head > line.from) {
    view.dispatch({ changes: { from: line.from - 1, to: head }, userEvent: "delete.backward", scrollIntoView: true });
    return true;
  }
  if (head === line.from && line.length > 0 && head > 0) {
    const above = codeFencesAt(state, head - 1);
    if (above && above.closing.to === head - 1) {
      view.dispatch({ selection: EditorSelection.cursor(above.closing.from - 1), scrollIntoView: true });
      return true;
    }
  }
  stepOverHiddenMarks(view, -1);
  return false;
};

const deleteForward: Command = (view) => {
  const { state } = view;
  const head = loneCaret(state);
  if (head === null) return false;
  const line = state.doc.lineAt(head);
  if (head === line.to && head < state.doc.length) {
    const inside = codeFencesAt(state, head);
    if (inside && head === inside.closing.from - 1) return true;
    const below = codeFencesAt(state, afterQuoteMarks(state, head + 1));
    if (line.length > 0 && below && below.opening.from === head + 1) {
      // An empty quoted line goes; a line with text is not joined to the fence.
      if (/^[ \t>]*$/.test(line.text)) {
        view.dispatch({ changes: { from: line.from, to: head + 1 }, userEvent: "delete.forward", scrollIntoView: true });
      }
      return true;
    }
  }
  stepOverHiddenMarks(view, 1);
  return false;
};

/** From the start of a heading's text, Left goes to the line above. */
const leaveHiddenPrefix: Command = (view) => {
  const { state } = view;
  const head = state.selection.main.head;
  if (state.selection.ranges.length !== 1 || !state.selection.main.empty) return false;
  const line = state.doc.lineAt(head);
  if (line.from === 0 || head !== hiddenPrefixEnd(state, line)) return false;
  view.dispatch({ selection: EditorSelection.cursor(line.from - 1), scrollIntoView: true, userEvent: "select" });
  return true;
};

/** Shift+Left from the start of the text goes on to the line above. */
const selectPastHiddenPrefix: Command = ({ state, dispatch }) => {
  const { anchor, head } = state.selection.main;
  const line = state.doc.lineAt(head);
  if (state.selection.ranges.length !== 1 || anchor < head || line.from === 0 || head !== hiddenPrefixEnd(state, line)) return false;
  dispatch(state.update({ selection: EditorSelection.single(anchor, line.from - 1), scrollIntoView: true, userEvent: "select" }));
  return true;
};

/** A new line in quoted code stays in the quote. */
const newQuotedCodeLine: Command = ({ state, dispatch }) => {
  const { from, to } = state.selection.main;
  const line = state.doc.lineAt(from);
  const start = afterQuoteMarks(state, line.from);
  const fences = codeFencesAt(state, start);
  if (state.readOnly || state.selection.ranges.length !== 1 || start === line.from || from < start) return false;
  if (!fences || line.from <= fences.opening.from || to >= fences.closing.from) return false;
  dispatch(state.update(state.replaceSelection(`\n${state.sliceDoc(line.from, start)}`), { scrollIntoView: true, userEvent: "input" }));
  return true;
};

/** Enter before a heading's text makes room above it; the heading stays one. */
const openLineAboveHeading: Command = (view) => {
  const { state } = view;
  const head = loneCaret(state);
  if (head === null) return false;
  const line = state.doc.lineAt(head);
  if (head === line.to || !/^ {0,3}#/.test(line.text) || head !== hiddenPrefixEnd(state, line)) return false;
  view.dispatch({ changes: { from: line.from, insert: "\n" }, scrollIntoView: true, userEvent: "input" });
  return true;
};

/** Down from a code block that ends the page adds a line to go on writing. */
const leaveLastCodeBlock: Command = (view) => {
  const { state } = view;
  const head = loneCaret(state);
  const fences = head === null ? null : codeFencesAt(state, head);
  if (head === null || !fences || fences.closing.to < state.doc.length) return false;
  if (state.doc.lineAt(head).number !== fences.closing.number - 1) return false;
  view.dispatch({
    changes: { from: state.doc.length, insert: "\n" },
    selection: EditorSelection.cursor(state.doc.length + 1),
    scrollIntoView: true,
    userEvent: "input",
  });
  return true;
};

export function steadyMarks(): Extension {
  return [
    revealedMark,
    EditorView.focusChangeEffect.of((_state, focusing) => focusing ? null : revealMark.of(null)),
    EditorView.domEventHandlers({
      compositionstart: (_event, view) => prepareComposition(view),
      beforeinput: typeOverLines,
    }),
    // Filters run last to first: pair the marks, then settle the caret.
    keepCaretOutOfMarks,
    keepMarksWhole,
    Prec.high(keymap.of([
      { key: "Backspace", run: deleteBackward },
      { key: "Mod-Backspace", run: deleteBackward },
      { key: "Alt-Backspace", mac: "Alt-Backspace", run: deleteBackward },
      { key: "Delete", run: deleteForward },
      { key: "Mod-Delete", run: deleteForward },
      { key: "ArrowLeft", run: leaveHiddenPrefix, shift: selectPastHiddenPrefix },
      { key: "Mod-ArrowLeft", mac: "Alt-ArrowLeft", run: leaveHiddenPrefix, shift: selectPastHiddenPrefix },
      { key: "ArrowDown", run: leaveLastCodeBlock },
      { key: "Enter", run: newQuotedCodeLine },
      { key: "Enter", run: openLineAboveHeading },
    ])),
  ];
}
