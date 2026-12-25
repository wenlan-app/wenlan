// SPDX-License-Identifier: AGPL-3.0-only
import { isolateHistory, redo, undo } from "@codemirror/commands";
import { ensureSyntaxTree } from "@codemirror/language";
import {
  EditorSelection,
  type ChangeSet,
  type ChangeSpec,
  type EditorState,
  type SelectionRange,
  type TransactionSpec,
} from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { toggleCode, toggleFormat } from "./inlineFormat";
import { findTables } from "./tableModel";
import type { MarkdownEditorCommand } from "./MarkdownEditor";

type InlineCommand = "bold" | "italic" | "strikethrough" | "inlineCode" | "link";
type LineCommand =
  | "paragraph"
  | "heading1"
  | "heading2"
  | "heading3"
  | "blockquote"
  | "bulletList"
  | "numberedList";

interface SelectedLine {
  number: number;
  from: number;
  to: number;
  text: string;
  indent: string;
  body: string;
}

interface HeadingPrefix {
  markerLength: number;
  separatorLength: 0 | 1;
}

export function runMarkdownCommand(
  view: EditorView,
  command: MarkdownEditorCommand,
): boolean {
  if (view.state.readOnly || view.compositionStarted) return false;
  if (command === "undo") return undo(view);
  if (command === "redo") return redo(view);
  // A cell or a table's row is no place for a heading or a list.
  if (isLineCommand(command)) return inTable(view) ? false : runLineCommand(view, command);
  if (!isInlineCommand(command)) return false;

  const { ranges } = view.state.selection;
  if (command !== "link" && ranges.some((range) => !range.empty)) {
    return apply(view, command === "inlineCode" ? toggleCode(view.state) : toggleFormat(view.state, command));
  }
  if (command === "strikethrough") return false;
  if (!ranges.every((range) => linkIsSafe(view.state, range))) {
    return false;
  }

  const transaction = view.state.changeByRange((range) =>
    inlineRangeChange(range, command),
  );
  view.dispatch({ ...transaction, annotations: isolateHistory.of("full") });
  view.focus();
  return true;
}

/** Makes a change the person asked for with one press, as one step to undo. */
export function apply(view: EditorView, spec: TransactionSpec | null): boolean {
  if (!spec) return false;
  view.dispatch({ ...spec, annotations: isolateHistory.of("full") });
  view.focus();
  return true;
}

function inTable(view: EditorView): boolean {
  const { from, to } = view.state.selection.main;
  return !!view.dom.closest(".cm-md-table") || findTables(view.state).some((table) => table.from <= to && from <= table.to);
}

function isInlineCommand(command: MarkdownEditorCommand): command is InlineCommand {
  return (
    command === "bold" ||
    command === "italic" ||
    command === "strikethrough" ||
    command === "inlineCode" ||
    command === "link"
  );
}

function isLineCommand(command: MarkdownEditorCommand): command is LineCommand {
  return (
    command === "paragraph" ||
    command === "heading1" ||
    command === "heading2" ||
    command === "heading3" ||
    command === "blockquote" ||
    command === "bulletList" ||
    command === "numberedList"
  );
}

function isHeadingCommand(
  command: LineCommand,
): command is "paragraph" | "heading1" | "heading2" | "heading3" {
  return (
    command === "paragraph" ||
    command === "heading1" ||
    command === "heading2" ||
    command === "heading3"
  );
}

function linkIsSafe(state: EditorState, range: SelectionRange): boolean {
  const selected = state.sliceDoc(range.from, range.to);
  return !selected.includes("]") && !selected.includes("\\") && !hasLineBreak(selected);
}

function hasLineBreak(value: string): boolean {
  return value.includes("\n") || value.includes("\r");
}

function inlineRangeChange(
  range: SelectionRange,
  command: Exclude<InlineCommand, "strikethrough">,
): { range: SelectionRange; changes: ChangeSpec | readonly ChangeSpec[] } {
  if (range.empty) {
    const [insert, caretOffset] = emptySkeleton(command);
    return {
      changes: { from: range.from, to: range.to, insert },
      range: EditorSelection.cursor(range.from + caretOffset),
    };
  }
  return {
    changes: [{ from: range.from, insert: "[" }, { from: range.to, insert: "]()" }],
    range: EditorSelection.cursor(range.to + 3),
  };
}

function emptySkeleton(command: Exclude<InlineCommand, "strikethrough">): readonly [insert: string, caretOffset: number] {
  if (command === "bold") return ["****", 2];
  if (command === "italic") return ["**", 1];
  if (command === "inlineCode") return ["``", 1];
  return ["[]()", 1];
}

function runLineCommand(view: EditorView, command: LineCommand): boolean {
  const lines = selectedLines(view.state);
  // A cursor on an empty line must be able to start a block before typing.
  // Preserve blank separators when formatting a multi-line selection.
  const nonEmpty = lines.filter((line) => line.body.length > 0 || lines.length === 1);
  if (nonEmpty.length === 0) return false;

  const changes = lineChanges(view.state, nonEmpty, command);
  if (changes.length === 0) return false;
  const changeSet = view.state.changes(changes);
  const selection = mapSelection(view.state.selection, changeSet);
  view.dispatch({ changes: changeSet, selection, annotations: isolateHistory.of("full") });
  view.focus();
  return true;
}

function selectedLines(state: EditorState): SelectedLine[] {
  const numbers = new Set<number>();
  for (const range of state.selection.ranges) {
    const first = state.doc.lineAt(range.from).number;
    let lastPosition = range.to;
    if (range.to > range.from && range.to < state.doc.length) {
      const lastLine = state.doc.lineAt(range.to);
      if (range.to === lastLine.from) lastPosition -= 1;
    }
    const last = state.doc.lineAt(lastPosition).number;
    for (let number = first; number <= last; number += 1) numbers.add(number);
  }

  return [...numbers]
    .sort((left, right) => left - right)
    .map((number) => {
      const line = state.doc.line(number);
      const indent = line.text.match(/^[ \t]*/)?.[0] ?? "";
      return {
        number,
        from: line.from,
        to: line.to,
        text: line.text,
        indent,
        body: line.text.slice(indent.length),
      };
    });
}

function lineChanges(
  state: EditorState,
  lines: readonly SelectedLine[],
  command: LineCommand,
): ChangeSpec[] {
  if (isHeadingCommand(command)) {
    return headingChanges(state, lines, command);
  }

  const remove = lines.every((line) => recognizedBlockPrefix(state, line, command) !== null);
  let orderedIndex = 0;
  return lines.map((line) => {
    const prefix = recognizedBlockPrefix(state, line, command);
    const at = line.from + line.indent.length;
    if (remove && prefix) return { from: at, to: at + prefix.length };

    const insert =
      command === "blockquote"
        ? "> "
        : command === "bulletList"
          ? "- "
          : `${(orderedIndex += 1)}. `;
    const otherListPrefix = command === "bulletList"
      ? recognizedBlockPrefix(state, line, "numberedList")
      : command === "numberedList"
        ? recognizedBlockPrefix(state, line, "bulletList")
        : null;
    return { from: at, to: at + (otherListPrefix?.length ?? 0), insert };
  });
}

function headingChanges(
  state: EditorState,
  lines: readonly SelectedLine[],
  command: "paragraph" | "heading1" | "heading2" | "heading3",
): ChangeSpec[] {
  const level = command === "paragraph" ? 0 : Number(command.charAt(command.length - 1));
  const changes: ChangeSpec[] = [];
  for (const line of lines) {
    const prefix = recognizedHeadingPrefix(state, line);
    const at = line.from + line.indent.length;
    if (level === 0) {
      if (prefix) {
        changes.push({
          from: at,
          to: at + prefix.markerLength + prefix.separatorLength,
        });
      }
      continue;
    }
    if (prefix) {
      changes.push({
        from: at,
        to: at + prefix.markerLength,
        insert: "#".repeat(level),
      });
    } else {
      changes.push({ from: at, insert: `${"#".repeat(level)} ` });
    }
  }
  return changes;
}

function recognizedHeadingPrefix(
  state: EditorState,
  line: SelectedLine,
): HeadingPrefix | null {
  const match = /^(#{1,6})(?=[ \t]|$)/.exec(line.body);
  if (!match) return null;
  const markerFrom = line.from + line.indent.length;
  const markerLength = match[1].length;
  if (
    !hasSyntaxNodeAt(
      state,
      /^HeaderMark$/,
      markerFrom,
      markerFrom + markerLength,
    )
  ) {
    return null;
  }
  const separator = line.body.charAt(markerLength);
  return {
    markerLength,
    separatorLength: separator === " " || separator === "\t" ? 1 : 0,
  };
}

function recognizedBlockPrefix(
  state: EditorState,
  line: SelectedLine,
  command: "blockquote" | "bulletList" | "numberedList",
): string | null {
  const markerFrom = line.from + line.indent.length;
  if (command === "blockquote") {
    const match = /^>[ \t]?/.exec(line.body);
    return match && hasSyntaxNodeAt(state, /^QuoteMark$/, markerFrom, markerFrom + 1)
      ? match[0]
      : null;
  }
  if (command === "bulletList") {
    const match = /^[-+*][ \t]+/.exec(line.body);
    return match && hasSyntaxNodeAt(state, /^ListMark$/, markerFrom, markerFrom + 1)
      ? match[0]
      : null;
  }
  const match = /^\d{1,9}[.)][ \t]+/.exec(line.body);
  const markerTo = match ? markerFrom + match[0].trimEnd().length : markerFrom;
  return match && hasSyntaxNodeAt(state, /^ListMark$/, markerFrom, markerTo)
    ? match[0]
    : null;
}

function hasSyntaxNodeAt(
  state: EditorState,
  name: RegExp,
  from: number,
  to: number,
): boolean {
  const tree = ensureSyntaxTree(state, to, 100);
  if (!tree) return false;
  let found = false;
  tree.iterate({
    from,
    to,
    enter(node) {
      if (name.test(node.name) && node.from === from && node.to <= to) {
        found = true;
        return false;
      }
      return undefined;
    },
  });
  return found;
}

function mapSelection(selection: EditorSelection, changes: ChangeSet): EditorSelection {
  return EditorSelection.create(
    selection.ranges.map((range) => {
      if (range.empty) {
        const position = changes.mapPos(range.head, 1);
        return EditorSelection.cursor(
          position,
          range.assoc,
          range.bidiLevel ?? undefined,
          range.goalColumn ?? undefined,
        );
      }
      const mapEndpoint = (position: number): number =>
        changes.mapPos(position, position === range.from ? -1 : 1);
      return EditorSelection.range(
        mapEndpoint(range.anchor),
        mapEndpoint(range.head),
        range.goalColumn ?? undefined,
        range.bidiLevel ?? undefined,
      );
    }),
    selection.mainIndex,
  );
}
