// SPDX-License-Identifier: AGPL-3.0-only
import { EditorState, Prec, StateEffect, StateField, Transaction, type Extension, type Range } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, WidgetType, keymap, showTooltip, type DecorationSet, type Tooltip, type ViewUpdate } from "@codemirror/view";

/**
 * Fix now: select a stretch of the page, say what is wrong, and the person's
 * own Claude Code rewrites only that stretch. Once a selection settles
 * (pointer or key let go), one small floating button offers it, so selecting
 * to copy moves nothing; the button opens the box under the selected line.
 * While Claude Code answers the page takes no typing, so the fix cannot be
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
  /** Said under the box while Claude Code answers and the page takes no typing. */
  readonly waiting: string;
  /** The small close on the "Fixed" strip. */
  readonly close: string;
}

export interface FixNowDone {
  /** The new text, in editor offsets. */
  readonly from: number;
  readonly to: number;
  /** What stood there before the fix. */
  readonly before: string;
}

export interface FixNowSettings {
  readonly labels: FixNowLabels;
  readonly phase: "idle" | "working" | "undoing";
  /** The stretch being fixed, kept while Claude Code answers. */
  readonly pinned: { readonly from: number; readonly to: number } | null;
  readonly error: string | null;
  /** Why Fix now cannot run on this page, shown in place of the field. */
  readonly unavailable: string | null;
  /** What the person wrote, kept when the box is drawn again. */
  readonly draft: string;
  readonly done: FixNowDone | null;
  readonly onFix: (from: number, to: number, note: string) => void;
  readonly onUndo: () => void;
  /** The box was closed with Escape, or the "Fixed" strip was put away. */
  readonly onClose: () => void;
}

export const setFixNow = StateEffect.define<FixNowSettings | null>();

const fixNowField = StateField.define<FixNowSettings | null>({
  create: () => null,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setFixNow)) value = effect.value;
    }
    return value;
  },
});

interface FixNowView {
  /** The stretch whose box the person opened with the button. */
  readonly open: { readonly from: number; readonly to: number } | null;
  /** False while a pointer or key is down, so the button waits for the selection to settle. */
  readonly settled: boolean;
}

const setOpen = StateEffect.define<{ from: number; to: number } | null>();
const setSettled = StateEffect.define<boolean>();

const viewField = StateField.define<FixNowView>({
  create: () => ({ open: null, settled: true }),
  update(value, transaction) {
    let { open, settled } = value;
    if (open && transaction.docChanged) open = null;
    const selection = transaction.state.selection.main;
    if (open && transaction.selection && (selection.from !== open.from || selection.to !== open.to)) open = null;
    for (const effect of transaction.effects) {
      if (effect.is(setOpen)) open = effect.value;
      if (effect.is(setSettled)) settled = effect.value;
    }
    return open === value.open && settled === value.settled ? value : { open, settled };
  },
});

/** Whether Claude Code is answering: the page takes no change then, undo included. */
export function fixNowWorking(state: EditorState): boolean {
  return state.field(fixNowField, false)?.phase === "working";
}

function closeBox(view: EditorView, settings: FixNowSettings) {
  view.dispatch({ effects: setOpen.of(null) });
  settings.onClose();
  view.focus();
}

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

  eq(other: AskWidget) {
    return other.from === this.from && other.to === this.to
      && other.settings.phase === this.settings.phase && other.error === this.error
      && other.settings.unavailable === this.settings.unavailable;
  }

  toDOM(view: EditorView) {
    const { settings, from, to } = this;
    if (settings.unavailable) {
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
      reason.textContent = settings.unavailable;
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
    const go = () => { if (ready()) settings.onFix(from, to, note.value.trim()); };
    note.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.isComposing) {
        event.preventDefault();
        go();
      } else if (event.key === "Escape" && !working) {
        event.preventDefault();
        closeBox(view, settings);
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
      && other.settings.error === this.settings.error;
  }

  toDOM() {
    const { done, settings } = this;
    const root = document.createElement("div");
    root.className = "cm-fix-now-before";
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
      if (settings.phase !== "undoing") settings.onUndo();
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
      if (settings.phase !== "undoing") settings.onClose();
    });
    root.append(old, label, undo, close);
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

const fixedText = Decoration.mark({ class: "cm-fix-now-new" });

function buildDecorations(state: EditorState, settings: FixNowSettings | null): DecorationSet {
  if (!settings) return Decoration.none;
  const ranges: Range<Decoration>[] = [];
  const { done } = settings;
  if (done && !state.field(viewField).open && done.to <= state.doc.length && done.from < done.to) {
    ranges.push(Decoration.widget({ block: true, side: -1, widget: new BeforeWidget(done, settings) })
      .range(state.doc.lineAt(done.from).from));
    ranges.push(fixedText.range(done.from, done.to));
    return Decoration.set(ranges, true);
  }
  const range = settings.pinned ?? state.field(viewField).open;
  if (!range || range.to > state.doc.length) return Decoration.none;
  const error = settings.pinned ? settings.error : null;
  ranges.push(Decoration.widget({ block: true, side: 1, widget: new AskWidget(range.from, range.to, settings, error) })
    .range(state.doc.lineAt(range.to).to));
  return Decoration.set(ranges, true);
}

/** The floating button, at the end of a settled selection when no box is open. */
function fixButton(state: EditorState): Tooltip | null {
  const settings = state.field(fixNowField);
  const view = state.field(viewField);
  const selection = state.selection.main;
  // After a fix, a new selection still offers it; opening it puts the
  // "Fixed" strip away.
  if (!settings || settings.pinned || settings.phase !== "idle") return null;
  if (view.open || !view.settled || selection.empty || state.sliceDoc(selection.from, selection.to).trim() === "") return null;
  const { from, to } = selection;
  return {
    pos: selection.head,
    above: selection.head === from,
    arrow: false,
    create: (editor) => {
      const dom = document.createElement("div");
      dom.className = "cm-fix-now-float";
      const button = document.createElement("button");
      button.type = "button";
      button.className = "cm-fix-now-open";
      button.dataset.testid = "fix-now-open";
      button.textContent = settings.labels.fix;
      button.addEventListener("mousedown", (event) => event.preventDefault());
      button.addEventListener("click", (event) => {
        event.preventDefault();
        editor.dispatch({ effects: setOpen.of({ from, to }) });
        if (settings.done) settings.onClose();
      });
      dom.append(button);
      return { dom };
    },
  };
}

/** Tracks when a selection settles, and puts focus in the box it opens. */
const settleWatcher = ViewPlugin.fromClass(class {
  constructor(readonly view: EditorView) {
    view.dom.ownerDocument.addEventListener("mouseup", this.up);
    // The page was redrawn with newer text (a new editor state) just after a
    // refusal: the field keeps the person where they were.
    const settings = view.state.field(fixNowField, false);
    if (settings?.phase === "idle" && settings.pinned && settings.error) this.focusBox();
  }

  private focusBox() {
    requestAnimationFrame(() => {
      this.view.dom.querySelector<HTMLElement>(".cm-fix-now-note, .cm-fix-now--unavailable")?.focus();
    });
  }

  readonly up = () => this.settle(true);

  settle(settled: boolean) {
    if (this.view.state.field(viewField).settled !== settled) {
      // A dispatch from inside an update is not allowed; mouseup/keyup come after.
      queueMicrotask(() => {
        if (this.view.state.field(viewField).settled !== settled) {
          this.view.dispatch({ effects: setSettled.of(settled) });
        }
      });
    }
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
    if (opened || refused || redrawn) this.focusBox();
  }

  private refocusUntil = 0;

  destroy() {
    this.view.dom.ownerDocument.removeEventListener("mouseup", this.up);
  }
}, {
  eventHandlers: {
    mousedown() { this.settle(false); },
    keydown(event) {
      if (event.shiftKey || event.metaKey || event.ctrlKey) this.settle(false);
      const settings = this.view.state.field(fixNowField);
      if (event.key === "Escape" && settings?.done && settings.phase === "idle") settings.onClose();
    },
    keyup() { this.settle(true); },
  },
});

export function fixNow(initial: FixNowSettings | null): Extension {
  return [
    fixNowField.init(() => initial),
    viewField,
    settleWatcher,
    showTooltip.compute(["selection", fixNowField, viewField], fixButton),
    // While Claude Code answers, the person's typing waits: a change of their
    // own would make the fix come back as "page changed". Undo and redo skip
    // the filter, so their keys are taken here too.
    Prec.highest(keymap.of(["Mod-z", "Mod-y", "Mod-Shift-z"].map((key) => ({
      key,
      run: (view: EditorView) => fixNowWorking(view.state),
    })))),
    EditorState.transactionFilter.of((tr) =>
      tr.docChanged && tr.annotation(Transaction.userEvent) !== undefined
        && tr.startState.field(fixNowField)?.phase === "working" ? [] : tr),
    EditorView.decorations.compute(["doc", "selection", fixNowField, viewField], (state) =>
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
      ".cm-tooltip.cm-fix-now-float": {
        border: "none",
        background: "transparent",
      },
      ".cm-fix-now-open": {
        padding: "3px 10px",
        border: "1px solid var(--mem-accent-indigo)",
        borderRadius: "var(--mem-r-6, 6px)",
        background: "var(--mem-accent-indigo)",
        color: "white",
        font: "inherit",
        fontSize: "var(--mem-text-sm)",
        cursor: "pointer",
        boxShadow: "0 1px 3px rgba(0, 0, 0, 0.18)",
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
        marginLeft: "auto",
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
        color: "white",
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
      ".cm-fix-now-error": {
        flexBasis: "100%",
        margin: "0",
        color: "var(--mem-danger, #b42318)",
      },
    }),
  ];
}
