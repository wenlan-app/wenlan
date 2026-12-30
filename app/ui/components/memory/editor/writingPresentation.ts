// SPDX-License-Identifier: AGPL-3.0-only
import {
  ensureSyntaxTree,
  HighlightStyle,
  syntaxHighlighting,
  syntaxTree,
  syntaxTreeAvailable,
} from "@codemirror/language";
import {
  Facet,
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
  type Text,
  type Range,
} from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  keymap,
  ViewPlugin,
  type ViewUpdate,
  WidgetType,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import i18next from "i18next";
import { hiddenUrlPrefixLength } from "../../../lib/displayUrl";
import { isFollowedAnywhere } from "../../../lib/materialCards";
import { SourceLinkCardWidget, SourceLinkIconWidget, sourceLinkInfo, sourceLinkPlaceAt, sourceLinkUrls } from "./sourcePaste";
import {
  attachmentKind,
  attachmentName,
  attachmentUrl,
  MEDIA_EMBED,
  embedDidNotLoad,
  lookAgainForMissingEmbeds,
  mediaEmbedIsMissing,
  mediaEmbedUrl,
  parseMediaEmbed,
  primeAttachmentsDir,
  soundName,
  subscribeAttachmentsDir,
  videoSource,
  type AttachmentKind,
} from "../../../lib/pageAttachments";
import { codeFencesAt, findFrontmatterEnd, hiddenPrefixEnd, isLoneQuoteMark, markIsRevealed, pausedEmphasis, steadyMarks } from "./steadyMarks";

export const setWritingCompositionActive = StateEffect.define<boolean>();

/** The page in the editor, so `![[name]]` embeds resolve against it. */
export const writingPageId = Facet.define<string | null, string | null>({
  combine: (values) => values.find((value) => value) ?? null,
});
const refreshWritingPresentation = StateEffect.define<null>();

/** Where files of the pages folder load from that did not load in this view. */
const unshownSources = new WeakMap<EditorView, Set<string>>();

const writingCompositionActive = StateField.define<boolean>({
  create: () => false,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setWritingCompositionActive)) value = effect.value;
    }
    return value;
  },
});



interface WritingRanges {
  decorations: DecorationSet;
  atomic: DecorationSet;
}

type TreeNodeLike = Readonly<{
  name: string;
  from: number;
  to: number;
  firstChild: TreeNodeLike | null;
  nextSibling: TreeNodeLike | null;
  parent: TreeNodeLike | null;
}>;

const linkDefinitionsByDoc = new WeakMap<Text, Set<string>>();

/** Whether `[label]` has a `[label]: url` definition somewhere on the page. */
function hasLinkDefinition(state: EditorState, label: string): boolean {
  let labels = linkDefinitionsByDoc.get(state.doc);
  if (!labels) {
    labels = new Set();
    for (const match of state.doc.toString().matchAll(/^ {0,3}\[([^\]\n]+)\]:/gm)) {
      labels.add(match[1].trim().replace(/\s+/g, " ").toLowerCase());
    }
    linkDefinitionsByDoc.set(state.doc, labels);
  }
  return labels.has(label.trim().replace(/\s+/g, " ").toLowerCase());
}

/** Width of a list item's leading spaces: each level reads as a clear step. */
function listIndentEm(indent: string): number {
  let width = 0;
  for (const char of indent) width += char === "\t" ? 2.8 : 0.7;
  return Math.round(width * 100) / 100;
}

/**
 * Width of an ordered marker such as "1." or "12)": room for each character
 * at a monospace font's 0.6em plus the gap before the text, so a theme that
 * sets a monospace body font does not squeeze it.
 */
export function orderedMarkerEm(length: number): number {
  return Math.max(1.35, Math.round((0.62 * length + 0.4) * 100) / 100);
}

class ListMarkerWidget extends WidgetType {
  constructor(
    readonly kind: "bullet" | "ordered",
    readonly label: string,
    readonly width: string,
  ) {
    super();
  }

  eq(other: ListMarkerWidget): boolean {
    return other.kind === this.kind && other.label === this.label && other.width === this.width;
  }

  toDOM(): HTMLElement {
    const marker = document.createElement("span");
    marker.className = "cm-writing-list-marker";
    marker.dataset.writingListMarker = this.kind;
    marker.setAttribute("aria-hidden", "true");
    marker.textContent = this.label;
    marker.style.width = this.width;
    return marker;
  }
}

class TaskCheckboxWidget extends WidgetType {
  constructor(
    readonly from: number,
    readonly to: number,
    readonly checked: boolean,
    readonly label: string,
  ) {
    super();
  }

  eq(other: TaskCheckboxWidget): boolean {
    return (
      other.from === this.from &&
      other.to === this.to &&
      other.checked === this.checked &&
      other.label === this.label
    );
  }

  toDOM(view: EditorView): HTMLElement {
    const checkbox = document.createElement("input");
    checkbox.className = "cm-writing-task-checkbox";
    checkbox.type = "checkbox";
    checkbox.checked = this.checked;
    checkbox.dataset.writingTaskFrom = String(this.from);
    checkbox.setAttribute(
      "aria-label",
      this.label.trim() || (this.checked ? "[x]" : "[ ]"),
    );
    checkbox.addEventListener("change", () => {
      const current = view.state.sliceDoc(this.from, this.to);
      if (view.state.readOnly || !/^\[[ xX]\]$/.test(current)) {
        checkbox.checked = this.checked;
        return;
      }
      view.dispatch({
        changes: {
          from: this.from,
          to: this.to,
          insert: checkbox.checked ? "[x]" : "[ ]",
        },
        userEvent: "input",
      });
      view.dom
        .querySelector<HTMLInputElement>(
          `.cm-writing-task-checkbox[data-writing-task-from="${this.from}"]`,
        )
        ?.focus({ preventScroll: true });
    });
    return checkbox;
  }
}

class ImageWidget extends WidgetType {
  constructor(
    readonly source: string,
    readonly alt: string,
    readonly kind: AttachmentKind = "image",
    /** Shown above its own Markdown while the caret is in it. */
    readonly open = false,
    /** An Obsidian embed's `|300` width. */
    readonly width?: number,
    /** From the pages folder, not the web. */
    readonly local = false,
  ) {
    super();
  }

  eq(other: ImageWidget): boolean {
    return other.source === this.source && other.alt === this.alt && other.kind === this.kind
      && other.open === this.open && other.width === this.width;
  }

  // A click on an image opens its source; a player keeps its own controls.
  ignoreEvent(event: Event): boolean {
    return this.kind !== "image" || event.type !== "mousedown";
  }

  toDOM(view: EditorView): HTMLElement {
    const element = this.draw();
    // `error` does not bubble, so a sound's player is caught on the way down.
    if (this.local) element.addEventListener("error", () => this.didNotLoad(view), { capture: true, once: true });
    return element;
  }

  private didNotLoad(view: EditorView): void {
    const sources = unshownSources.get(view) ?? new Set<string>();
    if (!view.dom.isConnected || sources.has(this.source)) return;
    embedDidNotLoad(this.source);
    unshownSources.set(view, sources.add(this.source));
    view.dispatch({ effects: refreshWritingPresentation.of(null) });
  }

  private draw(): HTMLElement {
    if (this.kind === "audio") {
      const sound = document.createElement("span");
      sound.className = `page-attachment-audio${this.open ? " cm-writing-image-open" : ""}`;
      const name = sound.appendChild(document.createElement("span"));
      name.textContent = this.alt;
      name.setAttribute("aria-hidden", "true");
      const audio = sound.appendChild(document.createElement("audio"));
      audio.src = this.source;
      audio.controls = true;
      audio.preload = "metadata";
      if (this.alt) audio.setAttribute("aria-label", this.alt);
      return sound;
    }
    if (this.kind === "video") {
      const video = document.createElement("video");
      video.className = `cm-writing-image cm-writing-video${this.open ? " cm-writing-image-open" : ""}`;
      video.src = videoSource(this.source);
      video.controls = true;
      video.preload = "metadata";
      if (this.alt) video.setAttribute("aria-label", this.alt);
      if (this.width) video.style.width = `${this.width}px`;
      return video;
    }
    const image = document.createElement("img");
    image.className = `cm-writing-image${this.open ? " cm-writing-image-open" : ""}`;
    image.src = this.source;
    image.alt = this.alt;
    image.setAttribute("loading", "lazy");
    image.setAttribute("decoding", "async");
    image.setAttribute("referrerpolicy", "no-referrer");
    image.draggable = false;
    if (this.width) image.style.width = `${this.width}px`;
    return image;
  }
}

/** Says that a file of the pages folder is not here, in place of a broken picture. */
class UnshownFileWidget extends WidgetType {
  constructor(readonly name: string) {
    super();
  }

  eq(other: UnshownFileWidget): boolean {
    return other.name === this.name;
  }

  toDOM(): HTMLElement {
    const note = document.createElement("span");
    note.className = "page-attachment-unshown";
    note.textContent = i18next.t("pageAttachments.unshown", { name: this.name });
    return note;
  }

  ignoreEvent(event: Event): boolean {
    return event.type !== "mousedown";
  }
}

class CalloutBadgeWidget extends WidgetType {
  constructor(
    readonly type: string,
    readonly label: string,
  ) {
    super();
  }

  eq(other: CalloutBadgeWidget): boolean {
    return other.type === this.type && other.label === this.label;
  }

  toDOM(): HTMLElement {
    const badge = document.createElement("span");
    badge.className = "cm-writing-callout-badge";
    badge.dataset.calloutType = this.type;
    badge.textContent = this.label;
    return badge;
  }
}

/**
 * The file name of an inline-code file path (`~/a/b/run.md`, `/x/y.txt`,
 * `docs/plan.md`, `specs/archive/`), or null when the code is not a path.
 */
const BARE_FILE_NAME = /^[\w@-][\w.@-]*\.(?:md|markdown|txt|json|jsonl|html?|pdf|png|jpe?g|gif|webp|svg|csv|tsv|ya?ml|toml|mp4|mov|docx?|xlsx?|pptx?|zip)$/i;

export function filePathName(code: string): string | null {
  const path = code.trim();
  // Any name will do for a file Wenlan follows: footage is often called with spaces.
  if (isFollowedAnywhere(path)) return path.split(/[\\/]/).pop()!;
  if (!path || /\s/.test(path) || /^[a-z][a-z0-9+.-]*:\/\//i.test(path)) return null;
  const segments = path.split("/");
  // A bare file name reads the same way as the files beside it in a path.
  if (segments.length < 2) return BARE_FILE_NAME.test(path) ? path : null;
  const folder = path.endsWith("/");
  const last = folder ? segments[segments.length - 2] : segments[segments.length - 1];
  if (!last || !/^[\w.@-]+$/.test(last)) return null;
  // Rooted paths are always paths; a relative one needs a file extension or
  // a trailing slash, so `a/b` or `and/or` in code stays as written.
  const rooted = /^(~|\.{1,2})?\//.test(path);
  if (!rooted && !folder && !/\.[A-Za-z0-9]{1,8}$/.test(last)) return null;
  if (segments.slice(0, -1).some((segment, index) => !segment && index > 0)) return null;
  return folder ? `${last}/` : last;
}

/** Draws what there is to say about a file the text names, right after its name. */
const textFileStates = Facet.define<TextFileStates, TextFileStates | null>({ combine: (values) => values[0] ?? null });

export interface TextFileStates {
  show(container: HTMLElement, path: string): void;
  hide(container: HTMLElement): void;
}

const FILE_STATE = "[data-file-state]";
const drawnStates = new WeakMap<Element, TextFileStates>();

/** A closed table cell is a copy of a drawing: gives the copy its own states. */
export function showFileStates(view: EditorView, root: HTMLElement): void {
  const states = view.state.facet(textFileStates);
  if (!states) return;
  for (const state of root.querySelectorAll<HTMLElement>(FILE_STATE)) {
    // What the drawing showed when it was copied is not alive here.
    state.replaceChildren();
    // Its button is pressed, not the cell around it.
    for (const type of ["mousedown", "click"]) state.addEventListener(type, (event) => event.stopPropagation());
    drawnStates.set(state, states);
    states.show(state, state.dataset.fileState!);
  }
}

/** Before a cell or its whole table is drawn again or taken away. */
export function hideFileStates(root: HTMLElement): void {
  for (const state of root.querySelectorAll<HTMLElement>(FILE_STATE)) drawnStates.get(state)?.hide(state);
}

class FilePathWidget extends WidgetType {
  constructor(readonly name: string, readonly path: string, readonly states: TextFileStates | null) {
    super();
  }

  eq(other: FilePathWidget): boolean {
    return other.name === this.name && other.path === this.path && other.states === this.states;
  }

  toDOM(): HTMLElement {
    const chip = this.chip();
    if (!this.states) return chip;
    const box = document.createElement("span");
    const state = box.appendChild(document.createElement("span"));
    box.prepend(chip);
    state.dataset.fileState = this.path;
    state.addEventListener("mousedown", (event) => event.preventDefault());
    this.states.show(state, this.path);
    return box;
  }

  destroy(dom: HTMLElement): void {
    if (this.states && dom.lastElementChild) this.states.hide(dom.lastElementChild as HTMLElement);
  }

  private chip(): HTMLElement {
    const chip = document.createElement("span");
    chip.className = "cm-writing-file-path";
    chip.textContent = this.name;
    chip.title = this.path;
    chip.addEventListener("mousedown", (event) => event.preventDefault());
    chip.addEventListener("click", () => {
      void navigator.clipboard?.writeText(this.path).then(() => {
        chip.classList.add("cm-writing-file-path-copied");
        window.setTimeout(() => chip.classList.remove("cm-writing-file-path-copied"), 1200);
      }).catch(() => undefined);
    });
    return chip;
  }

  ignoreEvent(event: Event): boolean {
    return event.type === "mousedown" || event.type === "click";
  }
}

class HorizontalRuleWidget extends WidgetType {
  eq(other: HorizontalRuleWidget): boolean {
    return other instanceof HorizontalRuleWidget;
  }

  toDOM(): HTMLElement {
    const rule = document.createElement("span");
    rule.className = "cm-writing-horizontal-rule";
    rule.setAttribute("aria-hidden", "true");
    return rule;
  }
}

// Keep the line's syntax and file names in place from a reference press
// through its click. Revealing a path on focus can move the link a line down.
const referenceGestures = new WeakSet<EditorView>();

export function setReferenceGesture(view: EditorView, active: boolean): void {
  if (active) referenceGestures.add(view);
  else referenceGestures.delete(view);
}

/**
 * The visible ranges, and the lines around each end of the selection: those
 * stay drawn when scrolled out of view, and must keep their height.
 */
function drawnRanges(view: EditorView): { from: number; to: number }[] {
  const { doc, selection } = view.state;
  const ranges = view.visibleRanges.map(({ from, to }) => ({ from, to }));
  for (const pos of new Set([selection.main.anchor, selection.main.head])) {
    const line = doc.lineAt(pos);
    const from = doc.line(Math.max(1, line.number - 1)).from;
    const { to } = doc.line(Math.min(doc.lines, line.number + 1));
    ranges.push({ from, to });
  }
  ranges.sort((a, b) => a.from - b.from);
  const merged: typeof ranges = [];
  for (const range of ranges) {
    const last = merged[merged.length - 1];
    if (last && range.from <= last.to) last.to = Math.max(last.to, range.to);
    else merged.push(range);
  }
  return merged;
}

class WritingPresentationValue {
  decorations: DecorationSet;
  atomic: DecorationSet;
  private readonly stopAttachmentWatch: () => void;

  constructor(view: EditorView) {
    lookAgainForMissingEmbeds(view.state.facet(writingPageId));
    ({ decorations: this.decorations, atomic: this.atomic } = buildWritingRanges(view));
    // Page images from `_attachments/` show once the folder is known.
    this.stopAttachmentWatch = subscribeAttachmentsDir(() => {
      view.dispatch({ effects: refreshWritingPresentation.of(null) });
    });
  }

  destroy(): void {
    this.stopAttachmentWatch();
  }

  update(update: ViewUpdate): void {
    if (update.state.field(writingCompositionActive)) {
      // An input method owns the text it is composing: keep the page drawn as
      // it is until the word is chosen, for its candidates and for the reader.
      this.decorations = this.decorations.map(update.changes);
      this.atomic = this.atomic.map(update.changes);
      return;
    }
    if (!update.docChanged && referenceGestures.has(update.view)) return;
    // Language parsing can advance in a transaction that does not change the
    // document or selection, so every view update is a valid rebuild signal.
    // The builder itself is bounded to CodeMirror's visible ranges.
    ({ decorations: this.decorations, atomic: this.atomic } = buildWritingRanges(update.view));
  }
}

const writingPresentationPlugin = ViewPlugin.fromClass(WritingPresentationValue, {
  decorations: (value) => value.decorations,
});

const writingHighlightStyle = HighlightStyle.define([
  { tag: tags.heading, class: "cm-writing-syntax-heading" },
  {
    tag: [tags.comment, tags.meta, tags.atom, tags.keyword],
    class: "cm-writing-syntax-muted",
  },
  { tag: tags.emphasis, class: "cm-writing-syntax-emphasis" },
]);

const writingTheme = EditorView.theme({
  "&[data-editor-presentation-mode=writing] .cm-scroller": {
    fontFamily: "var(--mem-font-body)",
  },
  "&[data-editor-presentation-mode=writing] .cm-content": {
    fontSize: "var(--reading-font-size, 15px)",
    lineHeight: "var(--reading-line-height, 1.75)",
  },
  ".cm-line": {
    paddingLeft: "0",
    paddingRight: "0",
  },
  ".cm-writing-heading": {
    color: "var(--mem-text)",
    fontFamily: "var(--mem-font-heading)",
    fontWeight: "500",
    lineHeight: "1.4",
  },
  // One body line above a heading, the space a blank source line gives;
  // half a body line below it, whether or not a blank line is there.
  ".cm-writing-heading-space-above": {
    paddingTop: "calc(var(--reading-font-size, 15px) * var(--reading-line-height, 1.75))",
  },
  ".cm-writing-heading-space-below": {
    paddingBottom: "calc(var(--reading-font-size, 15px) * var(--reading-line-height, 1.75) / 2)",
  },
  // The blank line under a heading keeps the body type; only its box is
  // shortened to the same half line.
  ".cm-writing-heading-gap": {
    height: "calc(var(--reading-font-size, 15px) * var(--reading-line-height, 1.75) / 2)",
    overflow: "hidden",
  },
  ".cm-writing-heading-1": {
    fontSize: "20px",
  },
  ".cm-writing-heading-2": {
    fontSize: "18px",
  },
  ".cm-writing-heading-3": {
    fontSize: "15.5px",
  },
  // Deeper headings step down in size and up in weight so they still read as
  // headings next to the 15px body, and the deepest two recede in colour.
  ".cm-writing-heading-4": {
    fontSize: "15px",
    fontWeight: "600",
  },
  ".cm-writing-heading-5, .cm-writing-heading-6": {
    fontSize: "13.5px",
    fontWeight: "600",
    color: "var(--mem-text-secondary)",
  },
  "&[data-editor-presentation-mode=writing] .cm-writing-syntax-heading": {
    color: "var(--mem-text)",
    fontFamily: "inherit",
    fontWeight: "inherit",
  },
  "&[data-editor-presentation-mode=writing] .cm-writing-syntax-muted": {
    color: "var(--mem-text-tertiary)",
    fontWeight: "400",
  },
  "&[data-editor-presentation-mode=writing] .cm-writing-syntax-emphasis": {
    color: "var(--mem-text)",
  },
  ".cm-writing-strong": {
    fontWeight: "700",
  },
  ".cm-writing-emphasis": {
    fontStyle: "italic",
  },
  ".cm-writing-inline-code, .cm-writing-fenced-code": {
    fontFamily: "var(--mem-font-mono)",
  },
  ".cm-writing-file-path": {
    position: "relative",
    padding: "0.05em 0.4em",
    borderRadius: "var(--mem-r-4)",
    backgroundColor: "var(--mem-hover)",
    color: "var(--mem-text-secondary)",
    fontSize: "0.9em",
    cursor: "copy",
    whiteSpace: "nowrap",
  },
  ".cm-writing-file-path:hover": {
    color: "var(--mem-text)",
  },
  // In place of the name, so the words after it do not move.
  ".cm-writing-file-path.cm-writing-file-path-copied": {
    color: "transparent",
  },
  ".cm-writing-file-path-copied::after": {
    content: '"✓"',
    position: "absolute",
    inset: "0",
    textAlign: "center",
    color: "var(--mem-accent-page)",
  },
  ".cm-writing-inline-code": {
    padding: "0.08em 0.3em",
    borderRadius: "var(--mem-r-3)",
    backgroundColor: "var(--mem-hover)",
  },
  ".cm-writing-fenced-code": {
    boxSizing: "border-box",
    paddingLeft: "0.75rem",
    paddingRight: "0.75rem",
    fontSize: "0.9em",
    lineHeight: "1.6",
    color: "var(--mem-accent-warm)",
    backgroundColor: "var(--mem-hover)",
  },
  ".cm-writing-fenced-code-first": {
    paddingTop: "0.28rem",
    borderTopLeftRadius: "var(--mem-radius-sm)",
    borderTopRightRadius: "var(--mem-radius-sm)",
  },
  ".cm-writing-fenced-code-last": {
    paddingBottom: "0.28rem",
    borderBottomLeftRadius: "var(--mem-radius-sm)",
    borderBottomRightRadius: "var(--mem-radius-sm)",
  },
  // A code block's hidden fence lines are its padding.
  ".cm-writing-fence-hidden": {
    height: "0.6rem",
    padding: "0 0.75rem",
    overflow: "hidden",
  },
  ".cm-writing-strikethrough": {
    textDecoration: "line-through",
    textDecorationThickness: "1px",
  },
  ".cm-writing-link": {
    color: "var(--mem-link)",
    textDecoration: "underline",
    textDecorationColor: "color-mix(in srgb, var(--mem-link) 45%, transparent)",
    textUnderlineOffset: "0.16em",
  },
  ".cm-writing-link-external::after": {
    content: '"\\2197"',
    display: "inline-block",
    marginLeft: "0.15em",
    fontSize: "0.8em",
    lineHeight: "1",
    textDecoration: "none",
  },
  ".cm-writing-image": {
    boxSizing: "border-box",
    display: "inline-block",
    maxWidth: "100%",
    maxHeight: "20rem",
    border: "1px solid var(--mem-border)",
    borderRadius: "var(--mem-radius-sm)",
    objectFit: "contain",
    verticalAlign: "middle",
  },
  ".cm-writing-image-open": {
    display: "block",
    marginBottom: "0.25rem",
  },
  ".cm-writing-media-source": {
    color: "var(--mem-text-tertiary)",
    fontSize: "0.85em",
  },
  // Quiet the link and URL highlighting inside the source too.
  ".cm-writing-media-source *": {
    color: "inherit",
  },
  ".cm-writing-list-marker": {
    boxSizing: "border-box",
    display: "inline-block",
    minWidth: "1.35em",
    paddingRight: "0.35em",
    textIndent: "0",
    color: "var(--mem-text-secondary)",
    fontVariantNumeric: "tabular-nums",
    textAlign: "right",
    // "1." must never break into "1" over ".". The editor's line wrapping
    // sets overflow-wrap: anywhere, so a marker a hair too narrow (a theme
    // with a monospace body font makes each character 0.6em) splits.
    whiteSpace: "nowrap",
    userSelect: "none",
  },
  ".cm-writing-plain-brackets, .cm-writing-plain-brackets *:not(.cm-writing-link, .cm-writing-link *)": {
    color: "var(--mem-text)",
  },
  // The hanging indent is for the line's own text; a chip, icon or link
  // arrow inside it must not inherit the negative indent and shift.
  ".cm-writing-list-item *, .cm-writing-list-item *::before, .cm-writing-list-item *::after, .cm-writing-list-continuation-line *, .cm-writing-list-continuation-line *::before, .cm-writing-list-continuation-line *::after": {
    textIndent: "0",
  },
  ".cm-writing-list-indent, .cm-writing-list-continuation": {
    display: "inline-block",
    whiteSpace: "pre",
    textIndent: "0",
  },
  '.cm-writing-list-marker[data-writing-list-marker="bullet"]': {
    textAlign: "center",
  },
  ".cm-writing-task-checkbox": {
    width: "0.95rem",
    height: "0.95rem",
    margin: "0 0.48rem 0 0",
    verticalAlign: "-0.12rem",
    accentColor: "var(--mem-accent-indigo)",
    cursor: "pointer",
  },
  ".cm-writing-task-checkbox:focus": {
    outline: "2px solid var(--mem-accent-page)",
    outlineOffset: "2px",
  },
  ".cm-writing-blockquote": {
    boxSizing: "border-box",
    borderLeft: "2px solid var(--mem-accent-indigo-border)",
    paddingLeft: "0.8rem",
    color: "var(--mem-text-secondary)",
  },
  ".cm-writing-callout": {
    borderLeftColor: "var(--mem-accent-indigo)",
    paddingRight: "0.75rem",
    backgroundColor:
      "color-mix(in srgb, var(--mem-indigo-bg) 55%, transparent)",
  },
  ".cm-writing-callout-badge": {
    boxSizing: "border-box",
    display: "inline-flex",
    alignItems: "center",
    minHeight: "1.25rem",
    marginRight: "0.45rem",
    padding: "0.05rem 0.42rem",
    border: "1px solid var(--mem-accent-indigo-border)",
    borderRadius: "999px",
    color: "var(--mem-accent-indigo)",
    backgroundColor: "var(--mem-detail-surface)",
    fontFamily: "var(--mem-font-body)",
    fontSize: "0.72em",
    fontWeight: "600",
    letterSpacing: "0.02em",
    lineHeight: "1",
    verticalAlign: "0.08em",
  },
  ".cm-writing-horizontal-rule": {
    boxSizing: "border-box",
    display: "inline-block",
    width: "100%",
    height: "1px",
    backgroundColor: "var(--mem-border)",
    verticalAlign: "middle",
  },
});

/** Links that leave the app for the browser; wiki references use "#" hrefs. */
function isBrowserUrl(url: string): boolean {
  return /^https?:\/\//i.test(url.trim());
}

export function writingPresentation(states?: TextFileStates | null): Extension {
  return [
    states ? textFileStates.of(states) : [],
    writingCompositionActive,
    steadyMarks(),
    // Let CodeMirror synchronize the DOM selection before revealing its syntax.
    EditorView.focusChangeEffect.of(() =>
      refreshWritingPresentation.of(null),
    ),
    EditorView.editorAttributes.of({
      "data-editor-presentation-mode": "writing",
    }),
    writingPresentationPlugin,
    EditorView.domEventHandlers({ mousedown: revealClickedImage }),
    keymap.of([{ key: "Backspace", run: deleteMediaLineAbove }]),
    EditorView.atomicRanges.of(
      (view) => view.plugin(writingPresentationPlugin)?.atomic ?? Decoration.none,
    ),
    syntaxHighlighting(writingHighlightStyle),
    writingTheme,
  ];
}

function buildWritingRanges(view: EditorView): WritingRanges {
  const decorations: Array<Range<Decoration>> = [];
  const atomic: Array<Range<Decoration>> = [];
  const concealKeys = new Set<string>();
  const lineKeys = new Set<string>();
  const markKeys = new Set<string>();
  const state = view.state;
  const sourceLinks = state.field(sourceLinkUrls, false);
  const contentFocused =
    view.contentDOM === view.contentDOM.ownerDocument.activeElement;
  const frontmatterEnd = findFrontmatterEnd(state);

  const addConcealment = (
    from: number,
    to: number,
    widget?: WidgetType,
  ): void => {
    if (from >= to) return;
    const key = `${from}:${to}`;
    if (concealKeys.has(key)) return;
    concealKeys.add(key);
    const range = Decoration.replace({ writingConceal: true, widget }).range(from, to);
    decorations.push(range);
    atomic.push(range);
  };

  const addLineClass = (at: number, className: string): void => {
    const key = `${at}:${className}`;
    if (lineKeys.has(key)) return;
    lineKeys.add(key);
    decorations.push(Decoration.line({ class: className }).range(at));
  };

  const addMarkClass = (from: number, to: number, className: string): void => {
    if (from >= to) return;
    const key = `${from}:${to}:${className}`;
    if (markKeys.has(key)) return;
    markKeys.add(key);
    decorations.push(Decoration.mark({ class: className }).range(from, to));
  };

  const addListLine = (at: number, className: string, column: string): void => {
    const key = `${at}:${className}`;
    if (lineKeys.has(key)) return;
    lineKeys.add(key);
    decorations.push(Decoration.line({
      class: className,
      attributes: { style: `padding-left: ${column}; text-indent: calc(-1 * ${column})` },
    }).range(at));
  };

  const addListIndent = (from: number, to: number, widthEm: number): void => {
    if (from >= to) return;
    const key = `${from}:${to}:cm-writing-list-indent`;
    if (markKeys.has(key)) return;
    markKeys.add(key);
    decorations.push(Decoration.mark({
      class: "cm-writing-list-indent",
      attributes: { style: `width: ${widthEm}em` },
    }).range(from, to));
  };

  for (const visible of drawnRanges(view)) {
    const tree = syntaxTreeAvailable(state, visible.to)
      ? syntaxTree(state)
      : ensureSyntaxTree(state, visible.to, 20);
    if (!tree) continue;
    tree.iterate({
      from: visible.from,
      to: visible.to,
      enter(node) {
        const parent = node.node.parent;

        if (/^ATXHeading[1-6]$/.test(node.name)) {
          const level = node.name.slice("ATXHeading".length);
          const line = state.doc.lineAt(node.from);
          // "#" alone is still being typed; the space after it makes a heading.
          if (/^#{1,6}$/.test(state.sliceDoc(node.from, line.to))) return false;
          addLineClass(line.from, `cm-writing-heading cm-writing-heading-${level}`);
          // A heading reads the same whether or not its source has a blank
          // line around it: a full line of space above, half a line below,
          // so the heading sits with the text it introduces.
          if (line.number > 1 && line.from - 1 > frontmatterEnd
            && state.doc.line(line.number - 1).text.trim() !== "") {
            addLineClass(line.from, "cm-writing-heading-space-above");
          }
          if (line.number < state.doc.lines) {
            const next = state.doc.line(line.number + 1);
            addLineClass(
              next.text.trim() === "" ? next.from : line.from,
              next.text.trim() === "" ? "cm-writing-heading-gap" : "cm-writing-heading-space-below",
            );
          }
          return;
        }

        if (node.name === "StrongEmphasis") {
          addMarkClass(node.from, node.to, "cm-writing-strong");
          return;
        }
        if (node.name === "Emphasis") {
          addMarkClass(node.from, node.to, "cm-writing-emphasis");
          return;
        }
        if (node.name === "InlineCode") {
          // A file path reads as its file name; the whole path shows on
          // hover, copies on click and returns as text beside the caret.
          const marks = directChildrenNamed(node.node, "CodeMark");
          const opening = marks[0];
          const closing = marks[marks.length - 1];
          const path = opening && closing && marks.length >= 2 ? state.sliceDoc(opening.to, closing.from) : "";
          const name = filePathName(path);
          const typingIt = contentFocused && caretInside(state, node.from, node.to);
          if (name && !typingIt && !(contentFocused && markIsRevealed(state, node.from, node.to))) {
            addConcealment(node.from, node.to, new FilePathWidget(name, path.trim(), isFollowedAnywhere(path.trim()) ? state.facet(textFileStates) : null));
            return false;
          }
          addMarkClass(node.from, node.to, "cm-writing-inline-code");
          return;
        }
        if (node.name === "Strikethrough") {
          addMarkClass(node.from, node.to, "cm-writing-strikethrough");
          return;
        }
        if (node.name === "Image") {
          const marks = directChildrenNamed(node.node, "LinkMark");
          const url = directChildrenNamed(node.node, "URL")[0];
          const opening = marks[0];
          const closingLabel = marks[1];
          if (!url || !opening || !closingLabel || marks.length < 4) return;
          const target = state.sliceDoc(url.from, url.to);
          const source = mediaSource(target);
          if (!source) return;
          const written = state.sliceDoc(opening.to, closingLabel.from);
          const file = attachmentName(target) ?? "";
          const kind = attachmentKind(file) ?? "image";
          const alt = kind === "audio" ? soundName(written, file) : written;
          if (unshownSources.get(view)?.has(source)) {
            if (!mediaIsRevealed(state, node.from, node.to, contentFocused)) {
              addConcealment(node.from, node.to, new UnshownFileWidget(soundName(written, file)));
            }
            return;
          }
          if (!mediaIsRevealed(state, node.from, node.to, contentFocused)) {
            addConcealment(node.from, node.to, new ImageWidget(source, alt, kind, false, undefined, file !== ""));
            return;
          }
          // The image stays in view, its Markdown a quiet line beneath it.
          decorations.push(
            Decoration.widget({ widget: new ImageWidget(source, alt, kind, true, undefined, file !== ""), side: -1 }).range(node.from),
          );
          addMarkClass(node.from, node.to, "cm-writing-media-source");
          return;
        }
        if (node.name === "Link") {
          const marks = directChildrenNamed(node.node, "LinkMark");
          const url = directChildrenNamed(node.node, "URL")[0];
          const opening = marks[0];
          const closingLabel = marks[1];
          const closing = marks[marks.length - 1];
          if (url && /^#(?:concept|memory):[^\s#]+$/.test(state.sliceDoc(url.from, url.to))) return;
          // `[VERIFIED]` or `[source: …]` with no link behind it is text, not
          // a link: CommonMark only links a bracket that has a definition.
          if (marks.length === 2) {
            const label = state.sliceDoc(node.from + 1, node.to - 1);
            const wiki = state.sliceDoc(node.from - 1, node.from) === "[" || state.sliceDoc(node.to, node.to + 1) === "]";
            if (!wiki && !/^\d+$/.test(label.trim()) && !hasLinkDefinition(state, label)) {
              addMarkClass(node.from, node.to, "cm-writing-plain-brackets");
            }
            return;
          }
          if (url && marks.length >= 4 && opening && closingLabel && closing) {
            addMarkClass(opening.to, closingLabel.from, "cm-writing-link");
            if (!(contentFocused && markIsRevealed(state, node.from, node.to))) {
              const target = state.sliceDoc(url.from, url.to);
              const source = sourceLinkInfo(sourceLinks, target);
              const place = source ? sourceLinkPlaceAt(state, node.from, node.to) : null;
              const canPreview = Boolean(source?.previewable && place?.alone);
              // A link alone on its line, marked so, reads as its source's card.
              if (source && canPreview && place?.preview) {
                addConcealment(node.from, node.to, new SourceLinkCardWidget(target, state.sliceDoc(opening.to, closingLabel.from), node.from));
                return;
              }
              addConcealment(opening.from, opening.to);
              addConcealment(closingLabel.from, closing.to);
              // The arrow stands in for the hidden URL, so it only shows
              // while the URL is concealed. A link saved as a source shows
              // its site's icon instead.
              if (source) {
                decorations.push(Decoration.widget({
                  widget: new SourceLinkIconWidget(target, node.from, canPreview, Boolean(place?.preview)),
                  side: -1,
                }).range(closingLabel.from));
              } else if (isBrowserUrl(target)) {
                addMarkClass(opening.to, closingLabel.from, "cm-writing-link-external");
              }
            }
          }
          return;
        }
        // A bare URL (GFM autolink) is a link in its own right: it reads the
        // same as a labelled link, arrow included.
        if (
          node.name === "URL"
          && parent
          && (!["Link", "Image", "LinkReference", "Autolink"].includes(parent.name)
            // A bare URL inside plain brackets, "[VERIFIED https://…]".
            || (parent.name === "Link" && directChildrenNamed(parent, "LinkMark").length === 2))
          && isBrowserUrl(state.sliceDoc(node.from, node.to))
        ) {
          addMarkClass(node.from, node.to, "cm-writing-link cm-writing-link-external");
          // Read like the reader shows it: site and path, no "https://".
          // The full address comes back when the arrow keys reach it.
          if (!(contentFocused && markIsRevealed(state, node.from, node.to))) {
            const url = state.sliceDoc(node.from, node.to);
            addConcealment(node.from, node.from + hiddenUrlPrefixLength(url));
            if (url.endsWith("/")) addConcealment(node.to - 1, node.to);
          }
          return;
        }
        if (node.name === "HorizontalRule") {
          if (node.to <= frontmatterEnd) return;
          if (!(contentFocused && markIsRevealed(state, node.from, node.to))) {
            addConcealment(node.from, node.to, new HorizontalRuleWidget());
          }
          return;
        }
        if (node.name === "FencedCode") {
          addFencedCodeLineClasses(
            state,
            node.from,
            node.to,
            visible.from,
            visible.to,
            addLineClass,
          );
          const fenceMarks = directChildrenNamed(node.node, "CodeMark");
          const openingFence = fenceMarks[0];
          const closingFence = fenceMarks[fenceMarks.length - 1];
          if (
            fenceMarks.length >= 2 &&
            openingFence &&
            closingFence &&
            codeFencesAt(state, node.from)
          ) {
            for (const fence of [openingFence, closingFence]) {
              const line = state.doc.lineAt(fence.from);
              if (contentFocused && markIsRevealed(state, line.from, line.to)) continue;
              addConcealment(fence.from, line.to);
              addLineClass(line.from, "cm-writing-fence-hidden");
            }
          }
          return;
        }

        if (!parent) return;

        if (node.name === "ListMark" && parent.name === "ListItem") {
          const list = parent.parent;
          const markerTo = markerWithSeparatorEnd(state, node.to, parent.to);
          const task = directChildrenNamed(parent, "Task")[0];
          const itemLine = state.doc.lineAt(node.from);
          // The item's text column: its indent plus the marker (bullet,
          // number or checkbox). A long item wraps back to that column, and
          // the item's own next lines ("- file\n  SHA-256: …") start there.
          const indentText = state.sliceDoc(itemLine.from, node.from);
          const indentEm = listIndentEm(indentText);
          const markerWidth = task
            ? "1.43rem"
            : `${list?.name === "OrderedList" ? orderedMarkerEm(node.to - node.from) : 1.35}em`;
          const column = `calc(${indentEm}em + ${markerWidth})`;
          addListLine(itemLine.from, "cm-writing-list-item", column);
          // A nested item's leading spaces are a few pixels wide in a
          // proportional font; widen them so each level is visible.
          if (/^[ \t]+$/.test(indentText)) addListIndent(itemLine.from, node.from, indentEm);
          const indentLength = node.from - itemLine.from;
          const contentColumn = markerTo - itemLine.from;
          for (let at = itemLine.to + 1; at < parent.to && at <= state.doc.length;) {
            const line = state.doc.lineAt(at);
            at = line.to + 1;
            if (!line.text.trim() || /^\s*(?:[-*+]|\d+[.)])(?:\s|$)|^\s*(?:```|~~~)/.test(line.text)) continue;
            // Only the item's own lines: deeper ones belong to a nested item.
            if ((/^[ \t]*/.exec(line.text)?.[0].length ?? 0) !== contentColumn) continue;
            addListLine(line.from, "cm-writing-list-continuation-line", column);
            if (indentLength > 0) addListIndent(line.from, line.from + indentLength, indentEm);
            decorations.push(Decoration.mark({
              class: "cm-writing-list-continuation",
              attributes: { style: `width: ${markerWidth}` },
            }).range(line.from + indentLength, line.from + contentColumn));
          }
          // A list marker stays a bullet (or number) while the caret is on its
          // line, as in Obsidian: only a selection over the marker itself
          // shows the source "- ". The line's text reveals its own syntax as usual.
          const taskMarker = task ? directChildrenNamed(task, "TaskMarker")[0] : undefined;
          if (markerIsRevealed(state, node.from, taskMarker ? taskMarker.to : markerTo, contentFocused)) {
            return;
          }
          if (task) {
            addConcealment(node.from, markerTo);
          } else if (list?.name === "BulletList") {
            addConcealment(
              node.from,
              markerTo,
              new ListMarkerWidget("bullet", "•", markerWidth),
            );
          } else if (list?.name === "OrderedList") {
            addConcealment(
              node.from,
              markerTo,
              new ListMarkerWidget("ordered", state.sliceDoc(node.from, node.to), markerWidth),
            );
          }
          return;
        }

        if (node.name === "TaskMarker" && parent.name === "Task") {
          const listMark = parent.parent ? directChildrenNamed(parent.parent, "ListMark")[0] : undefined;
          if (markerIsRevealed(state, listMark?.from ?? node.from, node.to, contentFocused)) {
            return;
          }
          addConcealment(
            node.from,
            node.to,
            new TaskCheckboxWidget(
              node.from,
              node.to,
              /x/i.test(state.sliceDoc(node.from, node.to)),
              taskAccessibleLabel(
                state.sliceDoc(node.to, state.doc.lineAt(node.from).to),
              ),
            ),
          );
          return;
        }

        const blockquote =
          node.name === "QuoteMark"
            ? closestAncestorNamed(parent, "Blockquote")
            : null;
        if (blockquote) {
          const callout = parseCalloutHeader(state, blockquote);
          const line = state.doc.lineAt(node.from);
          addLineClass(
            line.from,
            callout
              ? `cm-writing-blockquote cm-writing-callout cm-writing-callout-${callout.type}`
              : "cm-writing-blockquote",
          );
          if (isLoneQuoteMark(state, line)) return;
          addConcealment(
            node.from,
            markerWithSeparatorEnd(state, node.to, blockquote.to),
          );
          if (
            callout &&
            line.from === callout.lineFrom &&
            callout.markerFrom >= node.to &&
            // Only a mark still being typed has the caret inside it.
            !(contentFocused && caretInside(state, callout.markerFrom, callout.markerTo))
          ) {
            addConcealment(
              callout.markerFrom,
              Math.max(callout.markerTo, hiddenPrefixEnd(state, line) ?? 0),
              new CalloutBadgeWidget(callout.type, callout.label),
            );
          }
          return;
        }

        if (contentFocused && markIsRevealed(state, parent.from, parent.to)) return;

        if (node.name === "HeaderMark" && /^ATXHeading[1-6]$/.test(parent.name)) {
          if (node.to <= frontmatterEnd) return;
          if (node.from === parent.from) {
            const separator = state.sliceDoc(node.to, node.to + 1);
            const separatorLength = separator === " " || separator === "\t" ? 1 : 0;
            addConcealment(node.from, node.to + separatorLength);
          } else {
            addConcealment(node.from, node.to);
          }
          return;
        }

        if (
          node.name === "EmphasisMark" &&
          (parent.name === "StrongEmphasis" || parent.name === "Emphasis")
        ) {
          addConcealment(node.from, node.to);
          return;
        }

        if (node.name === "CodeMark" && parent.name === "InlineCode") {
          addConcealment(node.from, node.to);
          return;
        }

        if (node.name === "StrikethroughMark" && parent.name === "Strikethrough") {
          addConcealment(node.from, node.to);
        }
      },
    });

    // Obsidian image embeds, `![[name.png]]`, show as the image (Markdown
    // has no node for them, so they are found in the text).
    const text = state.sliceDoc(visible.from, visible.to);
    for (const match of text.matchAll(MEDIA_EMBED)) {
      const from = visible.from + match.index;
      const to = from + match[0].length;
      if (from <= frontmatterEnd || insideCode(tree.resolveInner(from, 1))) continue;
      const embed = parseMediaEmbed(match[1]);
      if (!embed) continue;
      const source = mediaEmbedUrl(embed, state.facet(writingPageId));
      if (!source && !mediaEmbedIsMissing(embed, state.facet(writingPageId))) continue;
      const alt = embed.kind === "audio" ? soundName(embed.alt, embed.name) : embed.alt;
      if (!source || unshownSources.get(view)?.has(source)) {
        if (!mediaIsRevealed(state, from, to, contentFocused)) {
          addConcealment(from, to, new UnshownFileWidget(soundName(embed.alt, embed.name)));
        }
        continue;
      }
      if (!mediaIsRevealed(state, from, to, contentFocused)) {
        addConcealment(from, to, new ImageWidget(source, alt, embed.kind, false, embed.width, true));
        continue;
      }
      decorations.push(
        Decoration.widget({ widget: new ImageWidget(source, alt, embed.kind, true, embed.width, true), side: -1 }).range(from),
      );
      addMarkClass(from, to, "cm-writing-media-source");
    }
  }

  const paused = contentFocused ? pausedEmphasis(state) : null;
  if (paused) {
    addConcealment(paused.from, paused.openTo);
    addConcealment(paused.closeFrom, paused.to);
    addMarkClass(paused.openTo, paused.closeFrom, paused.mark === "~~"
      ? "cm-writing-strikethrough"
      : paused.mark.length === 2 ? "cm-writing-strong" : "cm-writing-emphasis");
  }

  return {
    decorations: Decoration.set(decorations, true),
    atomic: Decoration.set(atomic, true),
  };
}

function caretInside(state: EditorView["state"], from: number, to: number): boolean {
  const { empty, head } = state.selection.main;
  return empty && head > from && head < to;
}

interface CalloutHeader {
  type: string;
  label: string;
  lineFrom: number;
  markerFrom: number;
  markerTo: number;
}

function parseCalloutHeader(
  state: EditorView["state"],
  blockquote: TreeNodeLike,
): CalloutHeader | null {
  const line = state.doc.lineAt(blockquote.from);
  const match = /^\s*>\s*(\[!([A-Za-z0-9_-]+)\][+-]?)(?=\s|$)/.exec(line.text);
  if (!match) return null;
  const markerOffset = match[0].lastIndexOf(match[1]);
  const type = match[2].toLowerCase();
  return {
    type,
    label: type
      .split(/[-_]+/)
      .filter(Boolean)
      .map((part) => part[0].toUpperCase() + part.slice(1))
      .join(" "),
    lineFrom: line.from,
    markerFrom: line.from + markerOffset,
    markerTo: line.from + markerOffset + match[1].length,
  };
}

/** Where a rendered image, video or sound loads from, or null when it stays as text. */
function mediaSource(target: string): string | null {
  const attachment = attachmentName(target);
  if (!attachment) return safeRemoteImageSource(target);
  const source = attachmentUrl(target);
  if (!source) void primeAttachmentsDir();
  return source;
}

const MEDIA_LINE = /^!\[[^\]\n]*\]\(([^)\s]+)\)\s*$/;

/**
 * Backspace on an empty line under an image, video or sound removes both lines, so
 * one key undoes a drop. Elsewhere Backspace keeps its ordinary meaning.
 */
function deleteMediaLineAbove(view: EditorView): boolean {
  const { state } = view;
  if (state.readOnly || state.selection.ranges.length > 1) return false;
  const caret = state.selection.main;
  const line = state.doc.lineAt(caret.head);
  if (!caret.empty || line.length > 0 || line.number === 1) return false;
  const above = state.doc.line(line.number - 1);
  const target = MEDIA_LINE.exec(above.text)?.[1];
  if (!target || !mediaSource(target)) return false;
  const from = above.number > 1 ? above.from - 1 : above.from;
  view.dispatch({
    changes: { from, to: line.from },
    selection: { anchor: from },
    userEvent: "delete.backward",
    scrollIntoView: true,
  });
  return true;
}

function safeRemoteImageSource(source: string): string | null {
  try {
    const parsed = new URL(source);
    return parsed.protocol === "http:" || parsed.protocol === "https:"
      ? source
      : null;
  } catch {
    return null;
  }
}

function taskAccessibleLabel(source: string): string {
  return source
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, "$2")
    .replace(/\[\[([^\]]+)\]\]/g, "$1")
    .replace(/(`+)(.*?)\1/g, "$2")
    .replace(/(\*\*|__|~~)(.*?)\1/g, "$2")
    .replace(/[*_~]/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function directChildrenNamed(node: TreeNodeLike, name: string): TreeNodeLike[] {
  const matches: TreeNodeLike[] = [];
  for (let child = node.firstChild; child; child = child.nextSibling) {
    if (child.name === name) matches.push(child);
  }
  return matches;
}

const CODE_NODES = new Set(["InlineCode", "FencedCode", "CodeBlock", "CodeText", "HTMLBlock", "CommentBlock"]);

function insideCode(node: TreeNodeLike | null): boolean {
  for (let current = node; current; current = current.parent) {
    if (CODE_NODES.has(current.name)) return true;
  }
  return false;
}

function closestAncestorNamed(
  node: TreeNodeLike | null,
  name: string,
): TreeNodeLike | null {
  for (let current = node; current; current = current.parent) {
    if (current.name === name) return current;
  }
  return null;
}

function markerWithSeparatorEnd(
  state: EditorView["state"],
  markerTo: number,
  constructTo: number,
): number {
  const separator = state.sliceDoc(markerTo, markerTo + 1);
  return separator === " " || separator === "\t"
    ? Math.min(constructTo, markerTo + 1)
    : markerTo;
}

/** A list or task marker shows its source only while the caret is inside it. */
function markerIsRevealed(
  state: EditorView["state"],
  markerFrom: number,
  markerTo: number,
  contentFocused: boolean,
): boolean {
  if (!contentFocused) return false;
  return state.selection.ranges.some((range) =>
    range.empty && range.head > markerFrom && range.head < markerTo,
  );
}

/**
 * An image, video or sound stays shown while the caret only touches it, so Backspace
 * after it or Delete before it removes the whole Markdown line as one unit.
 */
function mediaIsRevealed(
  state: EditorView["state"],
  constructFrom: number,
  constructTo: number,
  contentFocused: boolean,
): boolean {
  if (!contentFocused) return false;
  return state.selection.ranges.some((range) =>
    range.empty
      ? range.head > constructFrom && range.head < constructTo
      : range.from >= constructFrom && range.to <= constructTo,
  );
}

function revealClickedImage(event: MouseEvent, view: EditorView): boolean {
  const image = event.target instanceof Element ? event.target.closest("img.cm-writing-image, .page-attachment-unshown") : null;
  if (!image || event.button !== 0 || event.detail > 1) return false;
  const from = view.posAtDOM(image);
  if (view.state.sliceDoc(from, from + 2) !== "![") return false;
  event.preventDefault();
  // One that did not load is tried again: it may have arrived since.
  if (image.matches(".page-attachment-unshown")) unshownSources.delete(view);
  view.focus();
  view.dispatch({ selection: { anchor: from + 2 } });
  return true;
}

function addFencedCodeLineClasses(
  state: EditorView["state"],
  codeFrom: number,
  codeTo: number,
  visibleFrom: number,
  visibleTo: number,
  addLineClass: (at: number, className: string) => void,
): void {
  const firstLineNumber = state.doc.lineAt(codeFrom).number;
  const lastLineNumber = state.doc.lineAt(Math.max(codeFrom, codeTo - 1)).number;
  let line = state.doc.lineAt(Math.max(codeFrom, visibleFrom));
  while (line.from < codeTo && line.from < visibleTo) {
    addLineClass(line.from, "cm-writing-fenced-code");
    if (line.number === firstLineNumber) {
      addLineClass(line.from, "cm-writing-fenced-code-first");
    }
    if (line.number === lastLineNumber) {
      addLineClass(line.from, "cm-writing-fenced-code-last");
    }
    if (line.number === state.doc.lines) break;
    line = state.doc.line(line.number + 1);
  }
}
