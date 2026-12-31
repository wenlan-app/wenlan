// SPDX-License-Identifier: AGPL-3.0-only
import { forceParsing } from "@codemirror/language";
import { EditorState, Prec, StateEffect, StateField, Transaction, type Extension, type Range } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, WidgetType, keymap, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import { fixNowKeysFree } from "../page/fixNowStore";
import { findTables, tablesField, typedInCell } from "./tableModel";

/**
 * Fix now: select a stretch of the page, say what is wrong, and the person's
 * own AI tool (Claude Code, or Codex where Claude Code is not used) rewrites only that stretch. The bar over selected text
 * (selectionMenu.ts) offers it first; its button opens the box under the
 * selected line, or under the table the text is in.
 * While the AI tool answers the page takes no typing, so the fix cannot be
 * lost to a change of its own. After a fix the old text shows struck
 * through above the new one, with Undo.
 */
export interface FixNowLabels {
  readonly note: string;
  readonly to: string;
  readonly fix: string;
  readonly working: string;
  readonly undo: string;
  readonly fixed: string;
  /** Said under the box while the AI tool answers and the page takes no typing. */
  readonly waiting: string;
  /** The small close on the "Fixed" strip. */
  readonly close: string;
  /** Said in place of the field when the selection is longer than a fix takes. */
  readonly tooLong: string;
}

export interface FixNowDone {
  /** The new text, in editor offsets. */
  readonly from: number;
  readonly to: number;
  /** What stood there before the fix. */
  readonly before: string;
  /** The keys were free (on the page itself or in the box) when the answer
   * came, so Undo may take them once the fix shows. */
  readonly takeKeys?: boolean;
  /** The caret was in the page text when the answer came: it goes back there. */
  readonly inText?: boolean;
}

export interface FixNowSettings {
  readonly labels: FixNowLabels;
  readonly phase: "idle" | "working" | "undoing";
  /** The stretch being fixed, and the exact page text it was selected in.
   * Its box shows only while the page still reads exactly so. */
  readonly pinned: { readonly from: number; readonly to: number; readonly text: string } | null;
  readonly error: string | null;
  /** Why Fix now cannot run on this page, shown in place of the field. */
  readonly unavailable: string | null;
  /** What the person wrote, kept when the box is drawn again. */
  readonly draft: string;
  readonly done: FixNowDone | null;
  /** What the strip says about where the fixed sentence came from. */
  readonly source?: readonly string[];
  readonly onFix: (from: number, to: number, note: string) => void;
  readonly onUndo: () => void;
  /** The box was closed with Escape, or the "Fixed" strip was put away. */
  readonly onClose: () => void;
  /** The box was opened: the page may look again for a tool to ask. */
  readonly onOpen?: () => void;
}

export const setFixNow = StateEffect.define<FixNowSettings | null>();

/** Longest selection a fix takes, in characters (`MAX_SELECTION_CHARS` in the daemon's fix route). */
const MAX_SELECTION_CHARS = 2_000;

/** A change the person made themself, typing, pasting, undo or redo. */
function ownChange(tr: Transaction): boolean {
  return tr.docChanged && tr.annotation(Transaction.userEvent) !== undefined;
}

const fixNowField = StateField.define<FixNowSettings | null>({
  create: () => null,
  update(value, transaction) {
    // Any change of the text after a fix puts the strip away at once.
    if (value?.done && transaction.docChanged) value = { ...value, done: null };
    for (const effect of transaction.effects) {
      if (effect.is(setFixNow)) value = effect.value;
    }
    return value;
  },
});

interface FixNowView {
  /** The stretch whose box the person opened with the button. */
  readonly open: { readonly from: number; readonly to: number } | null;
  /** The person selected in the text now shown. Any change of the text, and
   * a newly started editor, wait for a new selection before Fix now is offered. */
  readonly fresh: boolean;
}

const setOpen = StateEffect.define<{ from: number; to: number } | null>();

const viewField = StateField.define<FixNowView>({
  create: () => ({ open: null, fresh: false }),
  update(value, transaction) {
    let { open, fresh } = value;
    if (open && transaction.docChanged) open = null;
    if (transaction.docChanged) fresh = false;
    else if (transaction.selection && (transaction.isUserEvent("select") || transaction.annotation(typedInCell))) fresh = true;
    const selection = transaction.state.selection.main;
    if (open && transaction.selection && (selection.from !== open.from || selection.to !== open.to)) open = null;
    for (const effect of transaction.effects) {
      if (effect.is(setOpen)) open = effect.value;
      // A fix that was dropped (the page changed, the connection dropped)
      // takes its box along: the words have to be selected again.
      if (effect.is(setFixNow) && !effect.value?.pinned && transaction.startState.field(fixNowField, false)?.pinned) open = null;
    }
    return open === value.open && fresh === value.fresh ? value : { open, fresh };
  },
});

/** Whether a fix or its Undo is running: the page takes no change then, undo included. */
export function fixNowBusy(state: EditorState): boolean {
  const settings = state.field(fixNowField, false);
  if (!settings || settings.phase === "idle") return false;
  // Once the text is not the one the fix was asked on, the fix is refused
  // anyway, so typing is free again.
  const { pinned } = settings;
  if (settings.phase === "working" && pinned) return state.doc.length === pinned.text.length && state.doc.toString() === pinned.text;
  return true;
}

const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);
/** Opens the box for the selection from the keyboard. */
const OPEN_KEY = "Mod-Shift-Enter";
const OPEN_KEY_ARIA = isMac ? "Meta+Shift+Enter" : "Control+Shift+Enter";
const OPEN_KEY_TEXT = isMac ? "\u2318\u21e7\u21a9" : "Ctrl+Shift+Enter";

/** The box for the selection, when a fix can be asked for it. */
function openable(state: EditorState): { from: number; to: number } | null {
  const settings = state.field(fixNowField, false);
  const selection = state.selection.main;
  const { open, fresh } = state.field(viewField);
  if (!settings || settings.pinned || settings.phase !== "idle" || open || !fresh) return null;
  if (selection.empty || state.sliceDoc(selection.from, selection.to).trim() === "") return null;
  return { from: selection.from, to: selection.to };
}

/** Focus this feature moves by itself only leaves the page or its own box:
 * never another field, the Find panel or the page text. */
function focusIsFree(view: EditorView): boolean {
  return fixNowKeysFree(view.dom.ownerDocument);
}

/** When each Fixed strip first showed, so a key already down then does not press it. */
const stripShownAt = new WeakMap<FixNowDone, number>();
const EARLY_KEY_MS = 500;

/** After a keyboard Undo, the held key goes nowhere until it is let go. */
function swallowHeldKey(doc: Document, key: string) {
  const down = (event: KeyboardEvent) => {
    if (event.key === key && event.repeat) { event.preventDefault(); event.stopPropagation(); }
  };
  const up = (event: KeyboardEvent) => {
    if (event.key !== key) return;
    doc.removeEventListener("keydown", down, true);
    doc.removeEventListener("keyup", up, true);
  };
  doc.addEventListener("keydown", down, true);
  doc.addEventListener("keyup", up, true);
}

function openBox(view: EditorView, range: { from: number; to: number }) {
  const settings = view.state.field(fixNowField);
  view.dispatch({ effects: setOpen.of(range) });
  settings?.onOpen?.();
  // The box is drawn by now: give it the keys at once, so nothing typed
  // right after opening lands on the selected text.
  view.dom.querySelector<HTMLElement>(".cm-fix-now-note, .cm-fix-now--unavailable")?.focus();
  // After a fix, opening a new box puts the "Fixed" strip away.
  if (settings?.done) settings.onClose();
}

function closeBox(view: EditorView, settings: FixNowSettings) {
  view.dispatch({ effects: setOpen.of(null) });
  settings.onClose();
  view.focus();
}

/** The box each drawn Fix now element shows now. */
const askShown = new WeakMap<HTMLElement, AskWidget>();

class AskWidget extends WidgetType {
  constructor(
    readonly from: number,
    readonly to: number,
    readonly settings: FixNowSettings,
    /** A refused fix's message; a newly opened box shows none. */
    readonly error: string | null,
  ) {
    super();
  }

  /** Same box, drawn the same way: only its words or send action may differ. */
  private sameShape(other: AskWidget) {
    return other.from === this.from && other.to === this.to
      && other.settings.phase === this.settings.phase && other.error === this.error
      && other.settings.unavailable === this.settings.unavailable;
  }

  eq(other: AskWidget) {
    // A changed tool changes the words and what Fix sends.
    return this.sameShape(other) && other.settings.labels === this.settings.labels
      && other.settings.onFix === this.settings.onFix;
  }

  /** A new tool name or send action, in the box already open: the note the
   * person is typing, and the keys, stay where they are. */
  updateDOM(dom: HTMLElement) {
    const shown = askShown.get(dom);
    if (!shown || !this.sameShape(shown)) return false;
    const { labels, phase } = this.settings;
    askShown.set(dom, this);
    dom.querySelector(".cm-fix-now")?.setAttribute("aria-label", labels.fix);
    const note = dom.querySelector<HTMLInputElement>(".cm-fix-now-note");
    if (note) {
      note.placeholder = labels.note;
      note.setAttribute("aria-label", labels.note);
    }
    const target = dom.querySelector(".cm-fix-now-to");
    if (target) target.textContent = labels.to;
    const button = dom.querySelector(".cm-fix-now-button");
    if (button) button.textContent = phase === "working" ? labels.working : labels.fix;
    const waiting = dom.querySelector(".cm-fix-now-reason");
    if (waiting) waiting.textContent = labels.waiting;
    return true;
  }

  toDOM(view: EditorView) {
    const { settings, from, to } = this;
    const tooLong = [...view.state.sliceDoc(from, to)].length > MAX_SELECTION_CHARS;
    const unavailable = settings.unavailable ?? (tooLong ? settings.labels.tooLong : null);
    if (unavailable) {
      const root = document.createElement("div");
      root.className = "cm-fix-now cm-fix-now--unavailable";
      root.dataset.testid = "fix-now-box";
      root.tabIndex = -1;
      root.addEventListener("mousedown", (event) => event.preventDefault());
      root.addEventListener("keydown", (event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          closeBox(view, settings);
        }
      });
      const reason = document.createElement("p");
      reason.className = "cm-fix-now-reason";
      reason.textContent = unavailable;
      root.append(reason);
      return root;
    }
    const working = settings.phase === "working";
    // The outer block keeps the space around the box, so the box itself can
    // round all four corners.
    const wrap = document.createElement("div");
    wrap.className = "cm-fix-now-wrap";
    wrap.addEventListener("mousedown", (event) => { if (event.target === wrap) event.preventDefault(); });
    const root = document.createElement("div");
    root.className = "cm-fix-now";
    root.dataset.testid = "fix-now-box";
    root.setAttribute("role", "group");
    root.setAttribute("aria-label", settings.labels.fix);
    root.addEventListener("mousedown", (event) => { if (event.target === root) event.preventDefault(); });
    wrap.append(root);
    askShown.set(wrap, this);
    // What the box shows now, after any update in place.
    const shown = () => askShown.get(wrap)?.settings ?? settings;

    const note = document.createElement("input");
    note.type = "text";
    note.className = "cm-fix-now-note";
    note.dataset.testid = "fix-now-note";
    note.placeholder = settings.labels.note;
    note.setAttribute("aria-label", settings.labels.note);
    note.maxLength = 500;
    note.value = settings.draft;
    note.disabled = working;

    const row = document.createElement("div");
    row.className = "cm-fix-now-row";
    const target = document.createElement("span");
    target.className = "cm-fix-now-to";
    target.textContent = settings.labels.to;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "cm-fix-now-button";
    button.dataset.testid = "fix-now-button";
    button.textContent = working ? settings.labels.working : settings.labels.fix;
    const ready = () => !working && note.value.trim() !== "";
    button.disabled = !ready();
    note.addEventListener("input", () => { button.disabled = !ready(); });
    const go = () => { if (ready()) shown().onFix(from, to, note.value.trim()); };
    note.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.isComposing) {
        event.preventDefault();
        go();
      } else if (event.key === "Escape" && !working) {
        event.preventDefault();
        closeBox(view, shown());
      }
    });
    button.addEventListener("mousedown", (event) => event.preventDefault());
    button.addEventListener("click", (event) => {
      event.preventDefault();
      go();
    });
    row.append(target, button);
    root.append(note, row);
    if (working) {
      const waiting = document.createElement("p");
      waiting.className = "cm-fix-now-reason";
      waiting.setAttribute("role", "status");
      waiting.textContent = settings.labels.waiting;
      root.append(waiting);
    }
    if (this.error) {
      const error = document.createElement("p");
      error.className = "cm-fix-now-error";
      error.setAttribute("role", "alert");
      error.textContent = this.error;
      root.append(error);
    }
    return wrap;
  }

  ignoreEvent() {
    return true;
  }
}

class BeforeWidget extends WidgetType {
  constructor(readonly done: FixNowDone, readonly settings: FixNowSettings) {
    super();
  }

  eq(other: BeforeWidget) {
    return other.done === this.done && other.settings.phase === this.settings.phase
      && other.settings.error === this.settings.error
      && sameLines(other.settings.source, this.settings.source);
  }

  /** Only the source lines change while the strip stands: Undo keeps the keys. */
  updateDOM(dom: HTMLElement, _view: EditorView, from: BeforeWidget) {
    if (from.done !== this.done || from.settings.phase !== this.settings.phase || from.settings.error !== this.settings.error) return false;
    const lines = dom.querySelector(".cm-fix-now-source");
    if (!lines) return false;
    lines.replaceChildren(...sourceLines(this.settings.source));
    return true;
  }

  toDOM(view: EditorView) {
    const { done, settings } = this;
    const root = document.createElement("div");
    root.className = "cm-fix-now-before";
    if (!stripShownAt.has(done)) stripShownAt.set(done, Date.now());
    // A key press on Undo or close counts only when it is a new press made
    // after the strip appeared; a mouse click always counts.
    let lastKey: { key: string; repeat: boolean } | null = null;
    root.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") lastKey = { key: event.key, repeat: event.repeat };
    }, true);
    const keyIgnored = (event: MouseEvent) => event.detail === 0
      && (Boolean(lastKey?.repeat) || Date.now() - (stripShownAt.get(done) ?? 0) < EARLY_KEY_MS);
    root.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && settings.phase !== "undoing") {
        event.preventDefault();
        settings.onClose();
        view.focus();
      }
    });
    root.dataset.testid = "fix-now-before";
    root.addEventListener("mousedown", (event) => { if (event.target === root) event.preventDefault(); });
    const old = document.createElement("del");
    old.className = "cm-fix-now-old";
    old.textContent = done.before;
    const label = document.createElement("span");
    label.className = "cm-fix-now-fixed";
    label.setAttribute("role", "status");
    label.textContent = settings.labels.fixed;
    const undo = document.createElement("button");
    undo.type = "button";
    undo.className = "cm-fix-now-undo";
    undo.dataset.testid = "fix-now-undo";
    undo.textContent = settings.labels.undo;
    undo.disabled = settings.phase === "undoing";
    undo.addEventListener("mousedown", (event) => event.preventDefault());
    undo.addEventListener("click", (event) => {
      event.preventDefault();
      if (settings.phase === "undoing" || keyIgnored(event)) return;
      if (event.detail === 0 && lastKey) swallowHeldKey(view.dom.ownerDocument, lastKey.key);
      settings.onUndo();
    });
    const close = document.createElement("button");
    close.type = "button";
    close.className = "cm-fix-now-close";
    close.dataset.testid = "fix-now-close";
    close.setAttribute("aria-label", settings.labels.close);
    close.textContent = "\u00d7";
    close.disabled = settings.phase === "undoing";
    close.addEventListener("mousedown", (event) => event.preventDefault());
    close.addEventListener("click", (event) => {
      event.preventDefault();
      if (settings.phase !== "undoing" && !keyIgnored(event)) settings.onClose();
    });
    const source = document.createElement("div");
    source.className = "cm-fix-now-source";
    source.dataset.testid = "fix-now-source";
    source.setAttribute("role", "status");
    source.append(...sourceLines(settings.source));
    root.append(old, label, undo, close, source);
    if (settings.error) {
      const error = document.createElement("p");
      error.className = "cm-fix-now-error";
      error.setAttribute("role", "alert");
      error.textContent = settings.error;
      root.append(error);
    }
    return root;
  }

  ignoreEvent() {
    return true;
  }
}

function sameLines(a: readonly string[] = [], b: readonly string[] = []): boolean {
  return a.length === b.length && a.every((line, i) => line === b[i]);
}

function sourceLines(lines: readonly string[] = []): HTMLElement[] {
  return lines.map((line) => {
    const row = document.createElement("p");
    row.textContent = line;
    return row;
  });
}

/** The line at `pos`, or its whole table: a table is drawn as one block. */
function blockAround(state: EditorState, pos: number): { from: number; to: number } {
  return findTables(state).find((table) => table.from <= pos && pos <= table.to) ?? state.doc.lineAt(pos);
}

const fixedText = Decoration.mark({ class: "cm-fix-now-new" });

function buildDecorations(state: EditorState, settings: FixNowSettings | null): DecorationSet {
  if (!settings) return Decoration.none;
  const ranges: Range<Decoration>[] = [];
  const { done } = settings;
  if (done && !state.field(viewField).open && done.to <= state.doc.length && done.from < done.to) {
    ranges.push(Decoration.widget({ block: true, side: -1, widget: new BeforeWidget(done, settings) })
      .range(blockAround(state, done.from).from));
    ranges.push(fixedText.range(done.from, done.to));
    return Decoration.set(ranges, true);
  }
  const { pinned } = settings;
  // A pinned box belongs to the exact text it was selected in; on any other
  // text its offsets mean other words, so it is not drawn.
  const kept = pinned && state.doc.length === pinned.text.length && state.doc.toString() === pinned.text ? pinned : null;
  if (pinned && !kept) return Decoration.none;
  const range = kept ?? state.field(viewField).open;
  if (!range || range.to > state.doc.length) return Decoration.none;
  const error = settings.pinned ? settings.error : null;
  ranges.push(Decoration.widget({ block: true, side: 1, widget: new AskWidget(range.from, range.to, settings, error) })
    .range(blockAround(state, range.to).to));
  return Decoration.set(ranges, true);
}

/** What the bar over selected text offers first, or null where nothing can be fixed now. */
export function fixNowAction(state: EditorState): { label: string; title: string; keys: string; run(view: EditorView): void } | null {
  const range = openable(state);
  if (!range) return null;
  const { fix } = state.field(fixNowField)!.labels;
  return { label: fix, title: `${fix} (${OPEN_KEY_TEXT})`, keys: OPEN_KEY_ARIA, run: (view) => openBox(view, range) };
}

/** Puts focus in the box it opens. */
const focusKeeper = ViewPlugin.fromClass(class {
  constructor(readonly view: EditorView) {
    // The page was redrawn with newer text (a new editor state) just after a
    // refusal: the field keeps the person where they were.
    const settings = view.state.field(fixNowField, false);
    if (settings?.phase === "idle" && settings.pinned && settings.error && focusIsFree(view)) this.focusBox();
    // Started for the fixed text: the fix just landed.
    if (settings?.phase === "idle" && settings.done) this.landed(settings.done);
  }

  private landed(done: FixNowDone) {
    const view = this.view;
    requestAnimationFrame(() => {
      // Far down a page just drawn, a table is not read yet, and the strip goes above it.
      forceParsing(view, Math.min(done.to, view.state.doc.length), 200);
      const at = Math.min(done.to, view.state.doc.length);
      const { main } = view.state.selection;
      if (!main.empty || main.head !== at) view.dispatch({ selection: { anchor: at } });
      if (!focusIsFree(view)) return;
      if (done.takeKeys !== false) view.dom.querySelector<HTMLElement>(".cm-fix-now-undo")?.focus();
      else if (done.inText) view.focus();
    });
  }

  private focusBox() {
    requestAnimationFrame(() => {
      if (!focusIsFree(this.view)) return;
      this.view.dom.querySelector<HTMLElement>(".cm-fix-now-note, .cm-fix-now--unavailable")?.focus();
    });
  }

  update(update: ViewUpdate) {
    const opened = update.transactions.some((tr) => tr.effects.some((effect) => effect.is(setOpen) && effect.value));
    const before = update.startState.field(fixNowField);
    const after = update.state.field(fixNowField);
    // A refused fix gives the field back, to say it differently.
    const refused = before?.phase === "working" && after?.phase === "idle" && Boolean(after.error) && Boolean(after.pinned);
    // The page can be redrawn with its newer text just after a refusal, which
    // draws the box again: focus follows it for a moment.
    if (refused) this.refocusUntil = Date.now() + 1000;
    const redrawn = update.docChanged && Date.now() < this.refocusUntil;
    // The open box found a tool to ask after it opened: its note field is
    // new, and takes the keys unless they are somewhere else now.
    const nowAvailable = Boolean(update.startState.field(viewField).open && update.state.field(viewField).open
      && before?.unavailable && !after?.unavailable);
    if (opened || ((refused || redrawn || nowAvailable) && focusIsFree(this.view))) this.focusBox();
    // Fixed, or dropped: the box is gone, so the page takes the keys again.
    if (before?.pinned && !after?.pinned) {
      // A landed fix gives the keys to Undo instead (see landed).
      if (!after?.done && focusIsFree(this.view)) this.view.focus();
      // Dropped: the old selection now covers other words, so it goes too.
      // After the page is drawn again, which can come a moment later.
      // A selection the person made since is theirs and stays.
      if (!after?.done) {
        const view = this.view;
        const { from, to } = before.pinned;
        requestAnimationFrame(() => requestAnimationFrame(() => {
          const { main } = view.state.selection;
          if (!main.empty && (main.from === from && main.to === to || !view.state.field(viewField).fresh)) view.dispatch({ selection: { anchor: main.head } });
        }));
      }
    }
    // A fix landed: a caret at the end of the new text, so no old highlight
    // stays, and Undo takes the keys when they were in the page or the box.
    if (!before?.done && after?.done) this.landed(after.done);
    // Undone or put away: the page takes the keys back when they were on the strip.
    if (before?.done && !after?.done) {
      const view = this.view;
      // Not from the box: opening a new box is what put the strip away.
      const onStrip = () => {
        const active = view.dom.ownerDocument.activeElement;
        return !active || active === view.dom.ownerDocument.body || Boolean(active.closest(".cm-fix-now-before"));
      };
      if (onStrip()) requestAnimationFrame(() => { if (onStrip()) view.focus(); });
    }
    if (before?.done && update.docChanged) {
      const settings = before;
      queueMicrotask(() => settings.onClose());
    }
  }

  private refocusUntil = 0;
}, {
  eventHandlers: {
    keydown(event) {
      const settings = this.view.state.field(fixNowField);
      if (event.key === "Escape" && settings?.done && settings.phase === "idle") settings.onClose();
    },
  },
});

export function fixNow(initial: FixNowSettings | null): Extension {
  return [
    fixNowField.init(() => initial),
    viewField,
    focusKeeper,
    tablesField,
    // While the AI tool answers, the person's typing waits: a change of their
    // own would make the fix come back as "page changed". Undo and redo skip
    // the filter, so their keys are taken here too.
    Prec.highest(keymap.of([
      ...["Mod-z", "Mod-y", "Mod-Shift-z"].map((key) => ({
        key,
        run: (view: EditorView) => fixNowBusy(view.state),
      })),
      {
        key: OPEN_KEY,
        run: (view: EditorView) => {
          const range = openable(view.state);
          if (range) openBox(view, range);
          return Boolean(range);
        },
      },
    ])),
    // The browser's own undo and redo (menu, gestures) and every other input
    // come as beforeinput; undo's own change skips the filter below.
    Prec.highest(EditorView.domEventHandlers({
      beforeinput(event, view) {
        if (!fixNowBusy(view.state)) return false;
        event.preventDefault();
        return true;
      },
    })),
    EditorState.transactionFilter.of((tr) =>
      ownChange(tr) && fixNowBusy(tr.startState) ? [] : tr),
    EditorView.decorations.compute(["doc", "selection", fixNowField, viewField, tablesField], (state) =>
      buildDecorations(state, state.field(fixNowField))),
    EditorView.theme({
      ".cm-fix-now-wrap, .cm-fix-now-before": {
        "--space-above": "6px",
        "--space-below": "12px",
        borderTop: "var(--space-above) solid transparent",
        borderBottom: "var(--space-below) solid transparent",
        fontSize: "var(--mem-text-sm)",
        lineHeight: "1.5",
      },
      ".cm-fix-now": {
        display: "flex",
        flexDirection: "column",
        gap: "8px",
        maxWidth: "36rem",
        padding: "10px 12px",
        border: "1px solid var(--mem-border)",
        borderRadius: "var(--mem-r-8)",
        background: "var(--mem-surface-raised, var(--mem-bg))",
        fontSize: "var(--mem-text-sm)",
        lineHeight: "1.5",
      },
      ".cm-fix-now-reason": {
        margin: "0",
        color: "var(--mem-text-tertiary)",
      },
      ".cm-fix-now-note": {
        width: "100%",
        boxSizing: "border-box",
        padding: "6px 8px",
        border: "1px solid var(--mem-border)",
        borderRadius: "var(--mem-r-6, 6px)",
        background: "var(--mem-bg)",
        color: "var(--mem-text-primary)",
        font: "inherit",
        outline: "none",
      },
      ".cm-fix-now-note:focus-visible": {
        borderColor: "var(--mem-accent-indigo)",
        boxShadow: "0 0 0 2px var(--mem-focus-ring)",
      },
      ".cm-fix-now-close": {
        padding: "0 6px",
        border: "none",
        background: "transparent",
        color: "var(--mem-text-tertiary)",
        font: "inherit",
        fontSize: "1.1em",
        lineHeight: "1",
        cursor: "pointer",
      },
      ".cm-fix-now-row": {
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: "10px",
      },
      ".cm-fix-now-to, .cm-fix-now-fixed": {
        color: "var(--mem-text-tertiary)",
      },
      ".cm-fix-now-button, .cm-fix-now-undo": {
        padding: "4px 12px",
        border: "1px solid var(--mem-border)",
        borderRadius: "var(--mem-r-6, 6px)",
        background: "var(--mem-bg)",
        color: "var(--mem-text-primary)",
        font: "inherit",
        cursor: "pointer",
      },
      ".cm-fix-now-button:not(:disabled)": {
        background: "var(--mem-accent-indigo)",
        borderColor: "var(--mem-accent-indigo)",
        color: "var(--mem-text-on-accent, #fff)",
      },
      ".cm-fix-now-button:disabled, .cm-fix-now-undo:disabled": {
        opacity: "0.55",
        cursor: "default",
      },
      ".cm-fix-now-before": {
        display: "flex",
        flexWrap: "wrap",
        alignItems: "baseline",
        gap: "4px 10px",
      },
      ".cm-fix-now-old": {
        color: "var(--mem-text-tertiary)",
      },
      ".cm-fix-now-new": {
        backgroundColor: "color-mix(in srgb, var(--mem-accent-indigo) 10%, transparent)",
        borderRadius: "var(--mem-r-3)",
      },
      ".cm-fix-now-source": {
        flexBasis: "100%",
        color: "var(--mem-text-secondary)",
      },
      ".cm-fix-now-source:empty": { display: "none" },
      ".cm-fix-now-source p": { margin: "0" },
      ".cm-fix-now-error": {
        flexBasis: "100%",
        margin: "0",
        color: "var(--mem-danger, #b42318)",
      },
    }),
  ];
}
