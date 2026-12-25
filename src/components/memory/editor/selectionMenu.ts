// SPDX-License-Identifier: AGPL-3.0-only
import { type Extension, Prec, StateEffect, StateField } from "@codemirror/state";
import { type Command, EditorView, keymap, showTooltip, type Tooltip, type TooltipView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { primaryShortcutModifier } from "../../../lib/windowChrome";
import { type BlockKind, blockKind, blockKinds, turnInto } from "./blockKind";
import { hasFormat, isCode, type InlineFormat, linkAddress, linkSpot, selectedText, setLink, toggleCode, toggleFormat } from "./inlineFormat";
import { apply, runMarkdownCommand } from "./markdownCommands";
import { linkCompletionMatches, linkCompletionText, type LinkCompletionNote } from "./wikiLinkCompletion";
import { setWritingCompositionActive } from "./writingPresentation";
import "./selectionMenu.css";

export type SelectionMenuLabels = Record<BlockKind | InlineFormat | "label" | "turnInto" | "code" | "link" | "linkField" | "addressField" | "removeLink" | "noPages", string> & {
  linkTo(address: string): string;
};

export interface SelectionMenuOptions {
  /** What else can be done with the selected text, offered before the formats; null when it cannot now. */
  action?(view: EditorView): { label: string; title: string; keys: string; run(): void } | null;
  labels(): SelectionMenuLabels;
  blocked(view: EditorView): boolean;
  /** The pages a link can lead to; null while they are being read, undefined where only addresses can be linked. */
  notes(): readonly LinkCompletionNote[] | null | undefined;
  /** The link field opened, so the host can read its pages. */
  onLinkField(): void;
  onPick(note: LinkCompletionNote): void;
  /** A table cell's text is always plain text, so there is nothing to turn it into. */
  inCell: boolean;
}

/** Shows the menu at a place in the text, or hides it (null). */
const showMenu = StateEffect.define<number | null>();

/** Long enough for a double click's or a held arrow key's last change. */
const SETTLE_MS = 140;
/** Reading more text than this on every change would slow typing; the buttons still work on it. */
const READ_LENGTH = 10_000;
let nextId = 0;

// A drag that starts on the page can end in a table cell's own editor.
let pressed = false;
if (typeof document !== "undefined") {
  document.addEventListener("pointerdown", (event) => { pressed = event.button === 0; }, true);
  for (const type of ["pointerup", "pointercancel"]) document.addEventListener(type, () => { pressed = false; }, true);
}

const FORMATS: readonly { id: InlineFormat | "code"; glyph: string; key: string; shift?: boolean }[] = [
  { id: "bold", glyph: "B", key: "B" },
  { id: "italic", glyph: "I", key: "I" },
  { id: "strikethrough", glyph: "S", key: "S", shift: true },
  { id: "code", glyph: "</>", key: "E" },
];

function shortcut(key: string, shift = false): string {
  const modifier = primaryShortcutModifier();
  return modifier === "⌘" ? `${shift ? "⇧" : ""}⌘${key}` : `${modifier}+${shift ? "Shift+" : ""}${key}`;
}

function button(className: string, label: string, run: () => void): HTMLButtonElement {
  const element = document.createElement("button");
  element.type = "button";
  element.tabIndex = -1;
  element.className = className;
  element.setAttribute("aria-label", label);
  element.addEventListener("click", run);
  return element;
}

function linkIcon(): SVGElement {
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  for (const [name, value] of Object.entries({ width: "16", height: "16", viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", "stroke-width": "2", "stroke-linecap": "round", "aria-hidden": "true" })) icon.setAttribute(name, value);
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M10 14a4.5 4.5 0 0 0 6.4 0l3-3A4.5 4.5 0 0 0 13 4.6l-1 1M14 10a4.5 4.5 0 0 0-6.4 0l-3 3A4.5 4.5 0 0 0 11 19.4l1-1");
  icon.append(path);
  return icon;
}

/**
 * The small bar over selected text. It floats, so nothing on the page moves,
 * and it comes once the selection has settled.
 */
export function createSelectionMenu(options: SelectionMenuOptions): Extension {
  const field = StateField.define<{ pos: number } | null>({
    create: () => null,
    update(value, transaction) {
      const { selection } = transaction.state;
      for (const effect of transaction.effects) {
        if (effect.is(showMenu)) value = effect.value === null ? null : { pos: effect.value };
        if (effect.is(setWritingCompositionActive) && effect.value) value = null;
      }
      if (!value || transaction.state.readOnly || selection.ranges.length !== 1 || selection.main.empty) return null;
      if (!transaction.docChanged && !transaction.selection) return value;
      // The bar stays over the text it changes.
      const pos = transaction.changes.mapPos(value.pos, -1);
      return { pos: pos >= selection.main.from && pos <= selection.main.to ? pos : selection.main.from };
    },
    provide: (menu) => showTooltip.compute([menu], (state): Tooltip | null => {
      const value = state.field(menu);
      return value && { pos: value.pos, above: true, create: createBar };
    }),
  });

  let bar: Bar | null = null;
  /** Text was selected and the bar has not come yet. */
  let wanted = false;
  const hasOffer = (view: EditorView): boolean =>
    selectedText(view.state).length > 0 || (!options.inCell && !!blockKind(view.state)) || !!options.action?.(view);
  const hide = (view: EditorView): boolean => {
    wanted = false;
    if (!view.state.field(field)) return false;
    view.dispatch({ effects: showMenu.of(null) });
    return true;
  };

  class Bar implements TooltipView {
    readonly dom = document.createElement("div");
    readonly offset = { x: 0, y: 6 };
    private readonly action = button("cm-selection-action", "", () => {
      this.closePanel();
      const action = options.action?.(this.view);
      if (action) action.run();
      else this.drawAction();
    });
    private readonly kind = button("cm-selection-kind", "", () => this.openKinds());
    private readonly formats = new Map<InlineFormat | "code", HTMLButtonElement>();
    private readonly link = button("", "", () => this.openLink());
    private panel: { opener: HTMLButtonElement; element: HTMLElement; update?(): void } | null = null;

    constructor(private readonly view: EditorView) {
      const { dom } = this;
      dom.className = "mem-popover-surface cm-selection-menu";
      dom.setAttribute("role", "toolbar");
      this.action.hidden = true;
      this.action.dataset.testid = "fix-now-open";
      dom.append(this.action);
      if (!options.inCell) {
        this.kind.setAttribute("aria-haspopup", "menu");
        dom.append(this.kind);
      }
      for (const { id, glyph } of FORMATS) {
        const element = button(`is-${id}`, "", () => this.run(() => runMarkdownCommand(view, id === "code" ? "inlineCode" : id)));
        element.textContent = glyph;
        this.formats.set(id, element);
        dom.append(element);
      }
      this.link.append(linkIcon());
      this.link.setAttribute("aria-haspopup", "dialog");
      dom.append(this.link);
      // The text keeps its selection and the focus while the bar is clicked.
      dom.addEventListener("mousedown", (event) => { if (!(event.target instanceof HTMLInputElement)) event.preventDefault(); });
      dom.addEventListener("keydown", (event) => this.keydown(event));
      dom.addEventListener("focusout", (event) => { if (!dom.contains(event.relatedTarget as Node | null)) leave(view); });
      this.update();
    }

    mount(): void { bar = this; }

    destroy(): void { if (bar === this) bar = null; }

    update(update?: ViewUpdate): void {
      if (update && !update.docChanged && !update.selectionSet && !update.transactions.some(({ effects }) => effects.length)) return;
      this.drawAction();
      // A cell's bar hears of a change before the page does.
      if (update && options.inCell) queueMicrotask(() => this.drawAction());
      const { state } = this.view;
      const { from, to } = state.selection.main;
      const isLong = to - from > READ_LENGTH;
      const labels = options.labels();
      const isText = isLong || selectedText(state).length > 0;
      this.dom.setAttribute("aria-label", labels.label);
      const kind = options.inCell ? null : isLong ? "mixed" : blockKind(state);
      this.kind.hidden = !kind;
      if (kind) {
        const mixed = kind === "mixed";
        this.kind.textContent = mixed ? labels.turnInto : labels[kind];
        this.kind.setAttribute("aria-label", mixed ? labels.turnInto : `${labels.turnInto}: ${labels[kind]}`);
        this.kind.title = labels.turnInto;
      }
      for (const { id, key, shift } of FORMATS) {
        const element = this.formats.get(id)!;
        element.hidden = !isText;
        element.setAttribute("aria-label", labels[id]);
        element.title = `${labels[id]} ${shortcut(key, shift)}`;
        element.setAttribute("aria-pressed", String(!isLong && (id === "code" ? isCode(state) : hasFormat(state, id))));
        element.disabled = isLong ? id === "code" : !(id === "code" ? toggleCode(state) : toggleFormat(state, id));
      }
      const spot = isLong ? null : linkSpot(state);
      this.link.hidden = !isText;
      this.link.setAttribute("aria-label", labels.link);
      this.link.title = labels.link;
      this.link.setAttribute("aria-pressed", String(Boolean(spot?.link)));
      this.link.disabled = !spot;
      if (update?.docChanged || update?.selectionSet) this.closePanel();
      else this.panel?.update?.();
    }

    /** Kept in its place, but off, once the text has changed: the other buttons must not move under the pointer. */
    private drawAction(): void {
      const action = options.action?.(this.view);
      if (!action && document.activeElement === this.action) this.view.focus();
      this.action.disabled = !action;
      if (!action) return;
      this.action.hidden = false;
      this.action.textContent = action.label;
      this.action.title = action.title;
      this.action.setAttribute("aria-label", action.label);
      this.action.setAttribute("aria-keyshortcuts", action.keys);
    }

    focus(): void {
      this.dom.querySelector<HTMLButtonElement>(":scope > button:not([hidden], :disabled)")?.focus();
    }

    private run(action: () => void): void {
      this.closePanel();
      if (!options.blocked(this.view)) action();
      this.view.focus();
    }

    private keydown(event: KeyboardEvent): void {
      if (event.isComposing || event.keyCode === 229) return;
      const { panel } = this;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (panel) this.closePanel();
        this.view.focus();
        return;
      }
      if (event.target instanceof HTMLInputElement) return;
      const inPanel = panel?.element.contains(event.target as Node);
      const step = { [inPanel ? "ArrowDown" : "ArrowRight"]: 1, [inPanel ? "ArrowUp" : "ArrowLeft"]: -1 }[event.key];
      if (!step) return;
      event.preventDefault();
      const items = [...(inPanel ? panel!.element : this.dom).querySelectorAll<HTMLButtonElement>(":scope > button:not([hidden], :disabled)")];
      items[(items.indexOf(event.target as HTMLButtonElement) + step + items.length) % items.length]?.focus();
    }

    private openPanel(opener: HTMLButtonElement, element: HTMLElement, update?: () => void): boolean {
      const again = this.panel?.opener === opener;
      this.closePanel();
      if (again) return false;
      element.classList.add("mem-popover-surface", "cm-selection-panel");
      opener.setAttribute("aria-expanded", "true");
      this.dom.append(element);
      this.panel = { opener, element, update };
      update?.();
      const at = this.dom.getBoundingClientRect();
      const { height, width } = element.getBoundingClientRect();
      const left = Math.max(8, Math.min(at.left, innerWidth - width - 8));
      element.style.left = `${left - at.left}px`;
      element.classList.toggle("is-above", at.bottom + 4 + height > innerHeight - 8 && at.top - 4 - height > 8);
      return true;
    }

    private closePanel(): void {
      const { panel } = this;
      if (!panel) return;
      this.panel = null;
      const hadFocus = panel.element.contains(document.activeElement);
      panel.opener.setAttribute("aria-expanded", "false");
      if (hadFocus) this.view.focus();
      panel.element.remove();
    }

    private openKinds(): void {
      const labels = options.labels();
      const now = blockKind(this.view.state);
      const menu = document.createElement("div");
      menu.setAttribute("role", "menu");
      menu.setAttribute("aria-label", labels.turnInto);
      for (const kind of blockKinds) {
        const item = button("", labels[kind], () => this.run(() => apply(this.view, turnInto(this.view.state, kind))));
        item.textContent = labels[kind];
        item.setAttribute("role", "menuitemradio");
        item.setAttribute("aria-checked", String(kind === now));
        menu.append(item);
      }
      const byKeyboard = document.activeElement === this.kind;
      if (this.openPanel(this.kind, menu) && byKeyboard) menu.querySelector("button")!.focus();
    }

    private openLink(): void {
      const { view } = this;
      const spot = linkSpot(view.state);
      if (!spot || options.blocked(view)) return;
      const labels = options.labels();
      const hint = options.notes() === undefined ? labels.addressField : labels.linkField;
      const words = selectedText(view.state).map(({ from, to }) => view.state.sliceDoc(from, to)).join(" ");
      const panel = document.createElement("div");
      panel.setAttribute("role", "dialog");
      panel.setAttribute("aria-label", labels.link);
      const input = document.createElement("input");
      input.type = "text";
      input.spellcheck = false;
      input.value = spot.target;
      input.placeholder = hint;
      input.setAttribute("aria-label", hint);
      const list = document.createElement("div");
      list.id = `selection-links-${++nextId}`;
      input.setAttribute("role", "combobox");
      input.setAttribute("aria-autocomplete", "list");
      input.setAttribute("aria-controls", list.id);
      list.setAttribute("role", "listbox");
      list.setAttribute("aria-label", hint);
      panel.append(input, list);
      if (spot.link) {
        const remove = button("is-remove", labels.removeLink, () => this.run(() => apply(view, setLink(view.state, null))));
        remove.textContent = labels.removeLink;
        remove.tabIndex = 0;
        panel.append(remove);
      }
      let active = 0;
      let choices: { text: string; space?: string; run(): void }[] = [];
      const draw = () => {
        const query = input.value;
        // Left as it was, the link stays as it is.
        const isSame = !!spot.link && query === spot.target;
        const address = isSame ? null : linkAddress(query);
        const notes = isSame ? null : options.notes();
        const pages = notes ? linkCompletionMatches(notes, query.trim()) : [];
        // Before anything is typed, the pages the selected words name come first.
        const named = notes && !query.trim() ? linkCompletionMatches(notes, words) : [];
        const shown = named.length ? named : address ? pages.slice(0, 4) : pages;
        choices = [
          ...(address ? [{ text: labels.linkTo(address), run: () => apply(view, setLink(view.state, { address })) }] : []),
          ...shown.map((note) => ({
            text: note.title.trim(),
            space: note.space,
            run: () => { if (apply(view, setLink(view.state, { page: linkCompletionText(note) }))) options.onPick(note); },
          })),
        ];
        active = Math.max(0, Math.min(active, choices.length - 1));
        list.replaceChildren(...choices.map((choice, index) => {
          const row = button("", choice.space ? `${choice.text}, ${choice.space}` : choice.text, () => this.run(choice.run));
          row.id = `${list.id}-${index}`;
          row.setAttribute("role", "option");
          row.setAttribute("aria-selected", String(index === active));
          const text = row.appendChild(document.createElement("span"));
          text.textContent = choice.text;
          if (choice.space) row.appendChild(document.createElement("small")).textContent = choice.space;
          return row;
        }));
        input.setAttribute("aria-expanded", String(choices.length > 0));
        if (choices.length) input.setAttribute("aria-activedescendant", `${list.id}-${active}`);
        else input.removeAttribute("aria-activedescendant");
        if (!choices.length && notes && query.trim()) list.appendChild(document.createElement("p")).textContent = labels.noPages;
      };
      input.addEventListener("input", () => { active = 0; draw(); });
      input.addEventListener("keydown", (event) => {
        if (event.isComposing || event.keyCode === 229) return;
        if (event.key === "Enter") {
          event.preventDefault();
          const choice = choices[active];
          if (choice) this.run(choice.run);
          else if (input.value === spot.target) this.closePanel();
        } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          active = choices.length ? (active + (event.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length : 0;
          draw();
        }
      });
      options.onLinkField();
      if (!this.openPanel(this.link, panel, draw)) return;
      input.focus({ preventScroll: true });
      input.select();
    }
  }
  const createBar = (view: EditorView): TooltipView => new Bar(view);

  /** The focus went somewhere that is neither the text nor its bar. Another window does not count. */
  const leave = (view: EditorView): void => {
    setTimeout(() => {
      if (document.hasFocus() && !view.hasFocus && !bar?.dom.contains(document.activeElement) && view.state.field(field, false)) hide(view);
    }, 0);
  };

  const settling = ViewPlugin.define((view) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const settle = () => {
      const { state } = view;
      const { main, ranges } = state.selection;
      if (!wanted || pressed) return;
      wanted = false;
      if (state.field(field)) return;
      if (main.empty || ranges.length !== 1 || !view.hasFocus || options.blocked(view)) return;
      if (!hasOffer(view)) return;
      const [first] = selectedText(state);
      const start = first?.from ?? main.from;
      const { top } = view.scrollDOM.getBoundingClientRect();
      const onScreen = (pos: number) => { const at = view.coordsAtPos(pos); return !!at && at.top > Math.max(top, 0) && at.bottom < innerHeight; };
      view.dispatch({ effects: showMenu.of(onScreen(start) || !onScreen(main.to) ? start : main.to) });
    };
    const schedule = () => { clearTimeout(timer); timer = setTimeout(settle, SETTLE_MS); };
    const down = (event: PointerEvent) => {
      if (event.button === 0 && view.contentDOM.contains(event.target as Node)) hide(view);
    };
    document.addEventListener("pointerdown", down);
    document.addEventListener("pointerup", schedule);
    return {
      update(update) {
        if (update.docChanged) wanted = false;
        if (!update.selectionSet || !update.transactions.some((transaction) => transaction.isUserEvent("select"))) return;
        wanted = !update.state.selection.main.empty;
        if (wanted) schedule();
      },
      destroy() {
        clearTimeout(timer);
        document.removeEventListener("pointerdown", down);
        document.removeEventListener("pointerup", schedule);
      },
    };
  });

  /** On selected text; with none, the keys keep whatever they do elsewhere. */
  const onSelection = (run: (view: EditorView) => void): Command => (view) => {
    if (view.state.selection.main.empty || options.blocked(view)) return false;
    run(view);
    return true;
  };
  const open = (view: EditorView): void => {
    if (!view.state.field(field)) view.dispatch({ effects: showMenu.of(view.state.selection.main.from) });
  };
  return [
    field,
    settling,
    Prec.highest(keymap.of([
      {
        key: "Escape",
        run: (view) => {
          if (options.blocked(view) || !hide(view)) return false;
          // As everywhere on the page, a Tab right after Escape leaves the text.
          if (!options.inCell) view.setTabFocusMode(2000);
          return true;
        },
      },
      { key: "Alt-F10", run: onSelection((view) => { if (hasOffer(view)) { open(view); bar?.focus(); } }) },
      { key: "Mod-e", run: onSelection((view) => runMarkdownCommand(view, "inlineCode")) },
      { key: "Mod-Shift-s", run: onSelection((view) => runMarkdownCommand(view, "strikethrough")) },
    ])),
    EditorView.domEventHandlers({ blur: (_event, view) => { leave(view); return false; } }),
  ];
}
