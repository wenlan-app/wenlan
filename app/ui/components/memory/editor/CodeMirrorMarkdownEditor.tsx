// SPDX-License-Identifier: AGPL-3.0-only
import {
  forwardRef,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from "react";
import {
  defaultKeymap,
  history,
  historyField,
  historyKeymap,
  redo,
  redoDepth,
  undo,
  undoDepth,
} from "@codemirror/commands";
import { closeSearchPanel, findNext, findPrevious, openSearchPanel, search, searchPanelOpen } from "@codemirror/search";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { ChangeSet, Compartment, EditorState, type EditorStateConfig, Transaction, type TransactionSpec } from "@codemirror/state";
import {
  drawSelection,
  dropCursor,
  EditorView,
  highlightSpecialChars,
  keymap,
  placeholder,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { toast } from "sonner";
import { caretStays } from "./caretStays";
import { createSelectionMenu, type SelectionMenuLabels } from "./selectionMenu";
import { createSlashEditing, refreshSlashLabels, slashItems, type SlashLabels } from "./slashEditing";
import { mediaPaste } from "./mediaPaste";
import { setSourceLinkUrls, sourceCardMount, sourceIconMount, sourceLinkPreference, sourceLinkUrls, sourcePaste, type SourcePasteLabels } from "./sourcePaste";
import type {
  MarkdownEditorHandle,
  MarkdownEditorProps,
  MarkdownEditorStatus,
} from "./MarkdownEditor";
import { runMarkdownCommand } from "./markdownCommands";
import { indentMarkdown, markdownBrackets, outdentMarkdown } from "./markdownTyping";
import { createWikiLinkEditing, setResolvedWikiLinkTargets, setEditorReferenceContext } from "./wikiLinkEditing";
import { createLinkCompletion, refreshLinkCompletion, type LinkCompletionLabels, type LinkCompletionNote } from "./wikiLinkCompletion";
import {
  setWritingCompositionActive,
  writingPageId,
  writingPresentation,
} from "./writingPresentation";
import { markdownBlocks } from "./markdownBlocks";
import { openCellEditor, refreshTableLinks, runOnPage, type TableLabels } from "./tableEditing";
import { materialCardsEditing } from "./materialCardsEditing";
import { pageLayersEditing, setPageLayers } from "./pageLayersEditing";
import { sentenceProposals, setSentenceProposals } from "./sentenceProposals";
import { fixNow, fixNowAction, fixNowBusy, setFixNow } from "./fixNow";
import { aiChangeMarks, setAiChangeMarks } from "./aiChangeMarks";
import { sentenceAuthorship, setSentenceAuthorship } from "./sentenceAuthorship";
import { cardSectionOf } from "../../../lib/materialCards";
import { headingKey } from "../../../lib/pageSection";
import { changedWords } from "./changedWords";

type ExternalEdits = Parameters<MarkdownEditorHandle["applyExternalEdits"]>[0];

// The writer's last choice between a saved link and its preview card, for the next paste.
const SOURCE_LINK_PREVIEW_KEY = "wenlan-source-link-preview";
const sourceLinkPreviewChoice = {
  prefer(): boolean {
    try {
      return localStorage.getItem(SOURCE_LINK_PREVIEW_KEY) === "card";
    } catch {
      return false;
    }
  },
  remember(preview: boolean): void {
    try {
      localStorage.setItem(SOURCE_LINK_PREVIEW_KEY, preview ? "card" : "link");
    } catch {
      // Not remembered; links stay links.
    }
  },
};

const markdownHighlighting = syntaxHighlighting(
  HighlightStyle.define([
    { tag: tags.heading, color: "var(--mem-accent-page)", fontWeight: "600" },
    { tag: tags.strong, color: "var(--mem-text)", fontWeight: "700" },
    { tag: tags.emphasis, color: "var(--mem-text-secondary)", fontStyle: "italic" },
    { tag: [tags.link, tags.url], color: "var(--mem-link)" },
    { tag: tags.monospace, color: "var(--mem-accent-warm)" },
    { tag: [tags.comment, tags.meta], color: "var(--mem-text-tertiary)" },
    { tag: [tags.atom, tags.keyword], color: "var(--mem-accent-sage)" },
  ]),
);

const sourcePreservingDefaultKeymap = defaultKeymap.filter(
  (binding) => binding.key !== "Mod-Enter" && binding.key !== "Escape",
);

// Only the find and replace keys from @codemirror/search: its go-to-line,
// select-next-occurrence and select-all-matches bindings are left out.
// Escape is handled with the editor's own Escape below, so an open panel
// closes before the editor is left.
const findKeymap = [
  { key: "Mod-f", run: openSearchPanel, scope: "editor search-panel" },
  { key: "F3", run: findNext, shift: findPrevious, scope: "editor search-panel", preventDefault: true },
  { key: "Mod-g", run: findNext, shift: findPrevious, scope: "editor search-panel", preventDefault: true },
  { key: "Escape", run: closeSearchPanel, scope: "search-panel" },
];

export interface CodeMirrorMarkdownEditorProps extends MarkdownEditorProps {
  onConstructionFailure?(): void;
}

export const CodeMirrorMarkdownEditor = forwardRef<
  MarkdownEditorHandle,
  CodeMirrorMarkdownEditorProps
>(function CodeMirrorMarkdownEditor(props, ref) {
  const { t } = useTranslation();
  const minHeight = props.minHeight ?? 300;
  const slashLabelsRef = useRef<SlashLabels>({ label: t("slashEditing.label"), ...Object.fromEntries(slashItems.map((item) => [item.id, t(`slashEditing.${item.id}`)])) } as SlashLabels);
  const linkLabelsRef = useRef<LinkCompletionLabels>(linkCompletionLabels(t));
  const linkNotesRef = useRef<readonly LinkCompletionNote[] | null>(props.linkNotes ?? null);
  const sourcePasteLabelsRef = useRef<SourcePasteLabels>(sourcePasteLabels(t));
  const tableLabelsRef = useRef<TableLabels>(tableLabels(t));
  const selectionLabelsRef = useRef<SelectionMenuLabels>(selectionMenuLabels(t));
  const latestLinksRef = useRef({ targets: props.wikiLinkTargets, context: props.referenceContext });
  latestLinksRef.current = { targets: props.wikiLinkTargets, context: props.referenceContext };
  const mountRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const focusRequestedRef = useRef(false);
  const disabledCompartmentRef = useRef(new Compartment());
  const attributesCompartmentRef = useRef(new Compartment());
  const searchPhrasesCompartmentRef = useRef(new Compartment());
  const compositionActiveRef = useRef(false);
  const lastStatusRef = useRef<{
    callback: ((status: MarkdownEditorStatus) => void) | undefined;
    key: string;
  } | null>(null);
  const callbacksRef = useRef({
    sessionId: props.sessionId,
    onDocumentChange: props.onDocumentChange,
    onSelectionChange: props.onSelectionChange,
    onSave: props.onSave,
    onCancel: props.onCancel,
    onConstructionFailure: props.onConstructionFailure,
    onStatusChange: props.onStatusChange,
    onReferenceActivate: props.onReferenceActivate,
    onReferencePreview: props.onReferencePreview,
    onWikiPageActivate: props.onWikiPageActivate,
    onWikiLinkPreview: props.onWikiLinkPreview,
    onWikiLinkPreviewLeave: props.onWikiLinkPreviewLeave,
    onLinkPick: props.onLinkPick,
    onLinkMenuChange: props.onLinkMenuChange,
    onLinkBracket: props.onLinkBracket,
    onSavePastedSource: props.onSavePastedSource,
    mountSourceIcon: props.mountSourceIcon,
    mountSourceCard: props.mountSourceCard,
  });

  const publishStatus = (view: EditorView): void => {
    const status: MarkdownEditorStatus = {
      sessionId: callbacksRef.current.sessionId,
      engine: "codemirror",
      ready: true,
      compositionActive: compositionActiveRef.current,
      canUndo: undoDepth(view.state) > 0,
      canRedo: redoDepth(view.state) > 0,
    };
    const callback = callbacksRef.current.onStatusChange;
    if (!callback) return;
    const key = JSON.stringify(status);
    if (
      lastStatusRef.current?.callback === callback &&
      lastStatusRef.current.key === key
    ) {
      return;
    }
    lastStatusRef.current = { callback, key };
    callback(status);
  };

  /** Edits made from outside this session, replayed after undo and redo. */
  const externalEditsRef = useRef<ExternalEdits[]>([]);

  /** Not the person's own step: undo leaves it in place. */
  const applyOutsideHistory = (view: EditorView, edits: ExternalEdits): void => {
    const changes = edits(view.state.doc.toString());
    if (changes.length === 0) return;
    view.dispatch({
      changes: changes.flatMap(({ from, to, insert }) => changedWords(view.state.sliceDoc(from, to), insert, from)),
      annotations: [Transaction.addToHistory.of(false), Transaction.remote.of(true)],
    });
  };

  const withExternalEditsReplayed = (tr: Transaction): Transaction => {
    if (!tr.docChanged || externalEditsRef.current.length === 0 ||
        !(tr.isUserEvent("undo") || tr.isUserEvent("redo"))) return tr;
    // Only the text this undo or redo put back can predate the edit. Links
    // typed since then stay as typed, even one that names the old title.
    let restored: Array<[number, number]> = [];
    tr.changes.iterChangedRanges((_fromA, _toA, fromB, toB) => {
      if (toB > fromB) restored.push([fromB, toB]);
    });
    let doc = tr.newDoc;
    const specs: TransactionSpec[] = [];
    for (const edits of externalEditsRef.current) {
      if (restored.length === 0) break;
      // A link counts when any restored character falls inside it: undo may
      // put back a single letter that makes "[[Ol]]" name the old title again.
      const changes = edits(doc.toString()).filter(({ from, to, scope }) => {
        const [linkFrom, linkTo] = scope ?? [from, to];
        return restored.some(([start, end]) => start < linkTo && end > linkFrom);
      });
      if (changes.length === 0) continue;
      const set = ChangeSet.of(changes.map(({ from, to, insert }) => ({ from, to, insert })), doc.length);
      specs.push({ changes: set, sequential: true });
      restored = restored.map(([start, end]) => [set.mapPos(start, -1), set.mapPos(end, 1)]);
      doc = set.apply(doc);
    }
    if (specs.length === 0) return tr;
    // A Transaction is a valid first spec: its history annotation carries over.
    return tr.startState.update(tr as unknown as TransactionSpec, ...specs);
  };

  const composing = (view: EditorView): boolean => compositionActiveRef.current || view.compositionStarted;
  const actionsBlocked = (view: EditorView): boolean =>
    view.state.readOnly || fixNowBusy(view.state) || composing(view);

  const requestSave = (): boolean => {
    const view = viewRef.current;
    if (!view || actionsBlocked(view)) return false;
    callbacksRef.current.onSave(view.state.doc.toString());
    return true;
  };

  const requestCancel = (): boolean => {
    const view = viewRef.current;
    if (!view || actionsBlocked(view)) return false;
    callbacksRef.current.onCancel();
    return true;
  };

  useImperativeHandle(
    ref,
    () => ({
      focus(): void {
        focusRequestedRef.current = true;
        if (viewRef.current) {
          viewRef.current.focus();
        }
      },
      runCommand(command): boolean {
        const view = viewRef.current;
        if (!view || actionsBlocked(view)) return false;
        if (command === "find") return openSearchPanel(view);
        let applied = false;
        if (command === "undo" || command === "redo") runOnPage(view, (page) => (applied = runMarkdownCommand(page, command)));
        else applied = runMarkdownCommand(openCellEditor(view) ?? view, command);
        publishStatus(view);
        return applied;
      },
      applyExternalEdits(edits): boolean {
        const view = viewRef.current;
        // Goes in while Fix now works too: that fix is of the older text, and is
        // refused when it answers.
        if (!view || view.state.readOnly || composing(view)) return false;
        // Undo can bring back text from before this edit (a deleted
        // paragraph that still names the old title); see the filter below.
        externalEditsRef.current = [...externalEditsRef.current.slice(-7), edits];
        applyOutsideHistory(view, edits);
        publishStatus(view);
        return true;
      },
      exportState() {
        const view = viewRef.current;
        if (!view) return null;
        const { anchor, head } = view.state.selection.main;
        return { selection: { anchor, head }, history: view.state.toJSON({ history: historyField }).history };
      },
      isBusy(): boolean {
        const view = viewRef.current;
        return !view || actionsBlocked(view) || !view.state.selection.main.empty || searchPanelOpen(view.state)
          || !!openCellEditor(view) || !!view.dom.querySelector("[aria-expanded=true]") || !!document.querySelector(".cm-link-menu");
      },
      selectText(text): boolean {
        const view = viewRef.current;
        if (!view) return false;
        const needle = text.trim();
        const from = needle ? view.state.doc.toString().indexOf(needle) : -1;
        if (from < 0) return false;
        view.dispatch({
          selection: { anchor: from, head: from + needle.length },
          effects: EditorView.scrollIntoView(from, { y: "center" }),
        });
        view.focus();
        return true;
      },
      fixTextNow(text): boolean {
        const view = viewRef.current;
        const needle = text.trim();
        if (!view || !needle) return false;
        // A box already open keeps its text, or its reason why it cannot run: the keys go back to it.
        const openNote = view.dom.querySelector<HTMLElement>(".cm-fix-now-note, .cm-fix-now--unavailable");
        if (openNote) { openNote.focus(); return true; }
        // The same words can stand twice on a page: the ones the cursor is in
        // are meant, else the nearest.
        const doc = view.state.doc.toString();
        const head = view.state.selection.main.head;
        let from = -1;
        for (let at = doc.indexOf(needle); at >= 0; at = doc.indexOf(needle, at + 1)) {
          if (at <= head && head <= at + needle.length) { from = at; break; }
          if (from < 0 || Math.abs(at - head) < Math.abs(from - head)) from = at;
        }
        if (from < 0) return false;
        view.dispatch({
          selection: { anchor: from, head: from + needle.length },
          effects: EditorView.scrollIntoView(from, { y: "center" }),
          // Counts as the person's own selection, which Fix now opens on.
          userEvent: "select",
        });
        const action = fixNowAction(view.state);
        if (!action) return false;
        action.run(view);
        return true;
      },
      revealHeading(text): boolean {
        const view = viewRef.current;
        if (!view) return false;
        const want = headingKey(text);
        if (!want) return false;
        const doc = view.state.doc;
        let fenced = false;
        for (let n = 1; n <= doc.lines; n++) {
          const line = doc.line(n);
          if (/^ {0,3}(```|~~~)/.test(line.text)) {
            fenced = !fenced;
            continue;
          }
          if (fenced) continue;
          const shown = /^ {0,3}#{1,6}[ \t]/.test(line.text) ? line.text : cardSectionOf(line.text);
          if (shown === null || headingKey(shown) !== want) continue;
          view.dispatch({ effects: EditorView.scrollIntoView(line.from, { y: "start", yMargin: 24 }) });
          return true;
        }
        return false;
      },
      requestSave,
      requestCancel,
    }),
    [],
  );

  useLayoutEffect(() => {
    slashLabelsRef.current = { label: t("slashEditing.label"), ...Object.fromEntries(slashItems.map((item) => [item.id, t(`slashEditing.${item.id}`)])) } as SlashLabels;
    linkLabelsRef.current = linkCompletionLabels(t);
    sourcePasteLabelsRef.current = sourcePasteLabels(t);
    tableLabelsRef.current = tableLabels(t);
    selectionLabelsRef.current = selectionMenuLabels(t);
    dispatchToOpenCell(viewRef.current, refreshLinkCompletion.of(null));
    viewRef.current?.dispatch({ effects: [
      refreshSlashLabels.of(null),
      refreshLinkCompletion.of(null),
      searchPhrasesCompartmentRef.current.reconfigure(EditorState.phrases.of(searchPhrases(t))),
    ] });
  }, [t]);

  useLayoutEffect(() => {
    if (props.sourceLinks) viewRef.current?.dispatch({ effects: setSourceLinkUrls.of(props.sourceLinks) });
  }, [props.sourceLinks]);

  useLayoutEffect(() => {
    viewRef.current?.dispatch({ effects: setPageLayers.of(props.pageLayers ?? null) });
  }, [props.pageLayers]);

  useLayoutEffect(() => {
    viewRef.current?.dispatch({ effects: setSentenceProposals.of(props.sentenceProposals ?? null) });
  }, [props.sentenceProposals]);

  useLayoutEffect(() => {
    viewRef.current?.dispatch({ effects: setFixNow.of(props.fixNow ?? null) });
  }, [props.fixNow]);

  useLayoutEffect(() => {
    viewRef.current?.dispatch({ effects: setAiChangeMarks.of(props.aiChangeMarks ?? null) });
  }, [props.aiChangeMarks]);

  useLayoutEffect(() => {
    viewRef.current?.dispatch({ effects: setSentenceAuthorship.of(props.sentenceAuthorship ?? null) });
  }, [props.sentenceAuthorship]);

  useLayoutEffect(() => {
    linkNotesRef.current = props.linkNotes ?? null;
    viewRef.current?.dispatch({ effects: refreshLinkCompletion.of(null) });
    dispatchToOpenCell(viewRef.current, refreshLinkCompletion.of(null));
  }, [props.linkNotes]);

  useLayoutEffect(() => {
    callbacksRef.current = {
      sessionId: props.sessionId,
      onDocumentChange: props.onDocumentChange,
      onSelectionChange: props.onSelectionChange,
      onSave: props.onSave,
      onCancel: props.onCancel,
      onConstructionFailure: props.onConstructionFailure,
      onStatusChange: props.onStatusChange,
      onReferenceActivate: props.onReferenceActivate,
      onReferencePreview: props.onReferencePreview,
      onWikiPageActivate: props.onWikiPageActivate,
      onWikiLinkPreview: props.onWikiLinkPreview,
      onWikiLinkPreviewLeave: props.onWikiLinkPreviewLeave,
      onLinkPick: props.onLinkPick,
      onLinkMenuChange: props.onLinkMenuChange,
      onLinkBracket: props.onLinkBracket,
      onSavePastedSource: props.onSavePastedSource,
      mountSourceIcon: props.mountSourceIcon,
      mountSourceCard: props.mountSourceCard,
    };
  }, [
    props.onCancel,
    props.onConstructionFailure,
    props.onDocumentChange,
    props.onSelectionChange,
    props.onSave,
    props.onStatusChange,
    props.onReferenceActivate,
    props.onReferencePreview,
    props.onWikiPageActivate,
    props.onWikiLinkPreview,
    props.onWikiLinkPreviewLeave,
    props.onLinkPick,
    props.onLinkMenuChange,
    props.onLinkBracket,
    props.onSavePastedSource,
    props.mountSourceIcon,
    props.mountSourceCard,
    props.sessionId,
  ]);

  useLayoutEffect(() => {
    const mount = mountRef.current;
    if (!mount) return;

    let view: EditorView;
    compositionActiveRef.current = false;
    externalEditsRef.current = [];
    lastStatusRef.current = null;
    const linkCompletion = () => props.linkNotes !== undefined ? createLinkCompletion({
      notes: () => linkNotesRef.current,
      labels: () => linkLabelsRef.current,
      blocked: actionsBlocked,
      onPick: (note, asSource) => callbacksRef.current.onLinkPick?.(note, asSource),
      onOpenChange: (open) => callbacksRef.current.onLinkMenuChange?.(open),
      onBracket: () => callbacksRef.current.onLinkBracket?.(),
    }).extension : [];
    const selectionMenu = (page?: EditorView) => createSelectionMenu({
      inCell: !!page,
      action: (view) => {
        const target = page ?? view;
        const action = fixNowAction(target.state);
        return action && { ...action, run: () => action.run(target) };
      },
      labels: () => selectionLabelsRef.current,
      blocked: actionsBlocked,
      notes: () => props.linkNotes === undefined ? undefined : linkNotesRef.current,
      onLinkField: () => callbacksRef.current.onLinkMenuChange?.(true),
      onPick: (note) => callbacksRef.current.onLinkPick?.(note, false),
    });
    const wikiLinks = (context: typeof props.referenceContext) => createWikiLinkEditing(latestLinksRef.current.targets ?? new Map(), {
      onActivate: (pageId, anchor) => callbacksRef.current.onWikiPageActivate?.(pageId, anchor),
      onPreview: (pageId, anchor, keyboard) => callbacksRef.current.onWikiLinkPreview?.(pageId, anchor, keyboard),
      onPreviewLeave: () => callbacksRef.current.onWikiLinkPreviewLeave?.(),
      onReferenceActivate: (target, anchor) => callbacksRef.current.onReferenceActivate?.(target, anchor),
      onReferencePreview: (target, anchor, keyboard) => callbacksRef.current.onReferencePreview?.(target, anchor, keyboard),
    }, context);
    /** For the page's editor, and for a table cell's own editor in it. */
    const compositionHandlers = (page?: EditorView) => {
      const setComposing = (currentView: EditorView, active: boolean): void => {
        compositionActiveRef.current = active;
        for (const target of page ? [currentView, page] : [currentView]) {
          target.dispatch({ effects: setWritingCompositionActive.of(active) });
        }
        publishStatus(page ?? currentView);
      };
      const isCurrent = (currentView: EditorView) => viewRef.current === (page ?? currentView);
      return EditorView.domEventHandlers({
        compositionstart: (_event, currentView) => {
          if (isCurrent(currentView)) setComposing(currentView, true);
          return false;
        },
        compositionend: (_event, currentView) => {
          if (!isCurrent(currentView)) return false;
          Promise.resolve().then(() => {
            if (!isCurrent(currentView) || currentView.compositionStarted) return;
            setComposing(currentView, false);
          });
          return false;
        },
        // Focus loss ends a composition in WebView2 and WebKit, even
        // when compositionend is not delivered; keep the preedit as text.
        blur: (_event, currentView) => {
          if (isCurrent(currentView) && compositionActiveRef.current) setComposing(currentView, false);
          return false;
        },
      });
    };
    try {
      view = new EditorView({
        parent: mount,
        // Text that undo or redo brings back can predate an outside edit (a
        // deleted paragraph that still names a renamed page). The edit is
        // replayed inside that same transaction, so history keeps the pair
        // as one step and redo takes back exactly what undo restored. Undo
        // transactions skip transaction filters, hence this seam.
        dispatchTransactions: (transactions, target) => {
          target.update(transactions.map(withExternalEditsReplayed));
        },
        state: withSettledCaret(startState(props.initialHistory, {
          doc: props.initialDocument,
          selection: props.initialSelection && {
            anchor: Math.max(0, Math.min(Math.trunc(props.initialSelection.anchor) || 0, props.initialDocument.length)),
            head: Math.max(0, Math.min(Math.trunc(props.initialSelection.head) || 0, props.initialDocument.length)),
          },
          extensions: [
            history(),
            search({ top: true }),
            pageLayersEditing(props.pageLayers ?? null),
            sentenceProposals(props.sentenceProposals ?? null),
            fixNow(props.fixNow ?? null),
            writingPageId.of(props.pageId ?? null),
            aiChangeMarks(props.aiChangeMarks ?? null),
            sentenceAuthorship(props.sentenceAuthorship ?? null),
            searchPhrasesCompartmentRef.current.of(EditorState.phrases.of(searchPhrases(t))),
            drawSelection(),
            caretStays,
            dropCursor(),
            highlightSpecialChars(),
            EditorView.lineWrapping,
            // The caret never scrolls to under a save notice pinned above the text.
            EditorView.scrollMargins.of((view) => {
              const notices = view.dom.closest(".page-editor-stack, .page-draft-editor-axis")
                ?.querySelector<HTMLElement>(".page-editor-notices, .page-draft-notices");
              return notices?.offsetHeight ? { top: notices.offsetHeight + 16 } : null;
            }),
            markdown({
              base: markdownLanguage,
              pasteURLAsLink: false,
              completeHTMLTags: false,
            }),
            markdownHighlighting,
            EditorView.theme({
              // Tooltip wrappers inherit theme classes; keep editor layout off that portal.
              "&.cm-editor": {
                boxSizing: "border-box",
                width: "100%",
                minHeight: `${minHeight}px`,
                // Clip, not hidden: a hidden overflow makes the editor its own
                // scroll container, which pins the sticky find panel to the
                // top of the document instead of the visible pane.
                overflow: "clip",
                color: "var(--mem-text)",
                backgroundColor: props.seamless ? "transparent" : "var(--mem-detail-surface)",
                border: props.seamless ? "none" : "1px solid var(--mem-border)",
                borderRadius: props.seamless ? "0" : "var(--mem-radius-md)",
                fontSize: "var(--mem-text-md)",
              },
              "&.cm-focused": {
                outline: "none",
                borderColor: props.seamless ? "transparent" : "var(--mem-accent-page)",
              },
              ".cm-scroller": {
                minHeight: `${minHeight}px`,
                height: "auto",
                overflow: "visible",
                fontFamily:
                  "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace",
              },
              ".cm-content": {
                minHeight: `${minHeight}px`,
                padding: props.seamless ? "0" : "0.75rem",
                caretColor: "var(--mem-accent-indigo)",
              },
              ".cm-cursor": {
                borderLeftColor: "var(--mem-accent-indigo)",
              },
              ".cm-wiki-page-link": {
                color: "var(--mem-link)",
                textDecoration: "underline",
                textDecorationColor: "color-mix(in srgb, currentColor 45%, transparent)",
                textUnderlineOffset: "2px",
                cursor: "pointer",
              },
              ".cm-wiki-page-link:hover": {
                color: "var(--mem-link-hover)",
              },
              // Syntax highlighting wraps the marker text (the "1" of [1]) in
              // its own link-coloured span; let the reference decide.
              ".cm-wiki-page-link *": {
                color: "inherit",
              },
              // Citation markers are footnotes, as in reading mode: grey
              // until pointed at, so they never outrank the links.
              ".cm-wiki-page-link.cm-citation-link": {
                color: "var(--mem-text-tertiary)",
              },
              ".cm-wiki-page-link.cm-citation-link:not(.reference-link--unverified):not(.reference-link--unevaluated):is(:hover, :focus-visible)": {
                color: "var(--mem-link)",
              },
              ".cm-wiki-page-link:focus-visible": {
                outline: "2px solid var(--mem-accent-indigo)",
                outlineOffset: "1px",
                borderRadius: "var(--mem-r-2)",
              },
              ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection": {
                backgroundColor: "var(--mem-indigo-bg)",
              },
              // Find and replace panel in the app's own controls instead of
              // the package's grey bar. "&.cm-editor" outranks its base theme.
              // The package's markup is kept as is (one row of find controls
              // and options, a <br>, then the replace row); flex order lays
              // it out as find, replace, then options, so no label wraps.
              // The bar itself is opaque, so the page scrolling under the
              // pinned panel never shows through; its container stays clear
              // and matches whatever pane the editor sits in.
              "&.cm-editor .cm-panels": {
                backgroundColor: "transparent",
                color: "var(--mem-text)",
              },
              "&.cm-editor .cm-panels-top": {
                borderBottom: "none",
                marginBottom: "12px",
              },
              "&.cm-editor .cm-panel.cm-search": {
                display: "flex",
                flexWrap: "wrap",
                alignItems: "center",
                columnGap: "6px",
                padding: "6px 40px 6px 8px",
                fontFamily: "var(--mem-font-body)",
                fontSize: "var(--mem-text-control)",
                backgroundColor: "var(--mem-detail-surface-raised)",
                borderRadius: "var(--mem-radius-md)",
              },
              // Row breaks: full-width, zero-height flex items.
              "&.cm-editor .cm-panel.cm-search::before, &.cm-editor .cm-panel.cm-search::after": {
                content: '""',
                flexBasis: "100%",
                height: "0",
              },
              "&.cm-editor .cm-panel.cm-search::before": { order: "2" },
              "&.cm-editor .cm-panel.cm-search::after": { order: "4" },
              "&.cm-editor .cm-search br": { display: "none" },
              "&.cm-editor .cm-search :is([name=search], [name=next], [name=prev], [name=select])": { order: "1" },
              "&.cm-editor .cm-search :is([name=replace], [name=replaceAll])": { order: "3" },
              "&.cm-editor .cm-search input, &.cm-editor .cm-search button, &.cm-editor .cm-search label": {
                margin: "3px 0",
              },
              "&.cm-editor .cm-search .cm-textfield": {
                boxSizing: "border-box",
                flex: "0 1 15em",
                minWidth: "8em",
                height: "28px",
                marginInlineEnd: "2px",
                padding: "0 10px",
                font: "400 var(--mem-text-control)/1 var(--mem-font-body)",
                color: "var(--mem-text)",
                backgroundColor: "var(--mem-surface)",
                border: "1px solid var(--mem-border)",
                borderRadius: "var(--mem-control-radius)",
                outline: "none",
                transition: "border-color 150ms, box-shadow 150ms",
              },
              "&.cm-editor .cm-search .cm-textfield::placeholder": {
                color: "var(--mem-text-tertiary)",
              },
              "&.cm-editor .cm-search .cm-textfield:focus": {
                borderColor: "var(--mem-accent-page)",
                boxShadow: "0 0 0 2px var(--mem-focus-ring)",
              },
              "&.cm-editor .cm-search .cm-button": {
                boxSizing: "border-box",
                height: "28px",
                padding: "0 10px",
                whiteSpace: "nowrap",
                font: "500 var(--mem-text-control)/1 var(--mem-font-body)",
                color: "var(--mem-text-secondary)",
                backgroundImage: "none",
                backgroundColor: "transparent",
                border: "1px solid var(--mem-border)",
                borderRadius: "var(--mem-control-radius)",
                cursor: "pointer",
                transition: "color 150ms, background-color 150ms, border-color 150ms",
              },
              "&.cm-editor .cm-search .cm-button:hover": {
                color: "var(--mem-text)",
                backgroundColor: "var(--mem-hover)",
              },
              "&.cm-editor .cm-search .cm-button:active": {
                backgroundColor: "var(--mem-hover-strong)",
              },
              "&.cm-editor .cm-search :is(.cm-button, [name=close]):focus-visible": {
                outline: "2px solid var(--mem-focus-ring)",
                outlineOffset: "1px",
              },
              "&.cm-editor .cm-search label": {
                order: "5",
                display: "inline-flex",
                alignItems: "center",
                gap: "5px",
                marginInlineEnd: "10px",
                fontSize: "var(--mem-text-xs)",
                color: "var(--mem-text-secondary)",
                whiteSpace: "nowrap",
                cursor: "pointer",
              },
              "&.cm-editor .cm-search input[type=checkbox]": {
                width: "14px",
                height: "14px",
                margin: "0",
                accentColor: "var(--mem-accent-page)",
                cursor: "pointer",
              },
              "&.cm-editor .cm-search [name=close]": {
                top: "8px",
                right: "8px",
                width: "24px",
                height: "24px",
                display: "inline-flex",
                alignItems: "center",
                justifyContent: "center",
                fontSize: "18px",
                lineHeight: "1",
                color: "var(--mem-text-tertiary)",
                cursor: "pointer",
                borderRadius: "var(--mem-control-radius)",
              },
              "&.cm-editor .cm-search [name=close]:hover": {
                color: "var(--mem-text)",
                backgroundColor: "var(--mem-hover)",
              },
              "&.cm-editor .cm-searchMatch": {
                backgroundColor: "color-mix(in srgb, var(--mem-accent-amber) 28%, transparent)",
                borderRadius: "var(--mem-r-2)",
              },
              "&.cm-editor .cm-searchMatch-selected": {
                backgroundColor: "color-mix(in srgb, var(--mem-accent-amber) 60%, transparent)",
                outline: "1px solid var(--mem-accent-amber)",
              },
            }),
            writingPresentation(props.textFiles),
            markdownBlocks({
              labels: () => tableLabelsRef.current,
              held: (page) => fixNowBusy(page.state),
              cellExtensions: (page) => [
                selectionMenu(page),
                linkCompletion(),
                wikiLinks(cellReferences(latestLinksRef.current.context)),
                markdownHighlighting,
                writingPresentation(props.textFiles),
                markdownBrackets(),
                compositionHandlers(page),
              ],
            }),
            materialCardsEditing(props.materialGrids),
            createSlashEditing({ labels: () => slashLabelsRef.current, blocked: actionsBlocked }).extension,
            mediaPaste({
              blocked: actionsBlocked,
              onError: (name) => toast.error(name
                ? t("pageAttachments.failed", { name })
                : t("pageAttachments.imageFailed")),
              pendingLabel: (name) => name ? t("pageAttachments.adding", { name }) : t("pageAttachments.addingImage"),
            }),
            sourceLinkUrls.init(() => props.sourceLinks ?? new Map()),
            sourceIconMount.of((container, url, place) => callbacksRef.current.mountSourceIcon?.(container, url, place) ?? (() => undefined)),
            sourceCardMount.of((container, url, title, place) => callbacksRef.current.mountSourceCard?.(container, url, title, place) ?? (() => undefined)),
            sourceLinkPreference.of(sourceLinkPreviewChoice),
            sourcePaste({
              blocked: actionsBlocked,
              enabled: () => Boolean(callbacksRef.current.onSavePastedSource),
              labels: () => sourcePasteLabelsRef.current,
              save: (url, label) => {
                const save = callbacksRef.current.onSavePastedSource;
                return save ? save(url, label) : Promise.reject(new Error("unavailable"));
              },
            }),
            selectionMenu(),
            linkCompletion(),
            wikiLinks(props.referenceContext),
            compositionHandlers(),
            keymap.of([
              ...([ ["Mod-b", "bold"], ["Mod-i", "italic"] ] as const).map(([key, command]) => ({
                key,
                run: (currentView: EditorView) => {
                  if (currentView.state.readOnly) return true;
                  if (actionsBlocked(currentView)) return false;
                  return runMarkdownCommand(currentView, command);
                },
              })),
              {
                key: "Mod-Enter",
                run: (currentView) => {
                  if (currentView.state.readOnly) return true;
                  if (actionsBlocked(currentView)) return false;
                  requestSave();
                  return true;
                },
              },
              {
                // Tab nests a list item, Shift+Tab moves it out; on other
                // lines Tab indents. Escape, then Tab, still leaves the editor.
                key: "Tab",
                run: (currentView) => {
                  if (actionsBlocked(currentView)) return false;
                  return indentMarkdown(currentView);
                },
                shift: (currentView) => {
                  if (actionsBlocked(currentView)) return false;
                  return outdentMarkdown(currentView);
                },
              },
              {
                key: "Escape",
                run: (currentView) => {
                  if (compositionActiveRef.current || currentView.compositionStarted) return false;
                  // CodeMirror's escape hatch: a Tab within two seconds of
                  // Escape moves focus instead of indenting. Bound keys do not
                  // reach the view's own Escape handler, so set it here.
                  currentView.setTabFocusMode(2000);
                  // An open find panel closes first; the next Escape leaves.
                  if (closeSearchPanel(currentView)) return true;
                  if (currentView.state.readOnly) return true;
                  requestCancel();
                  return true;
                },
              },
            ]),
            markdownBrackets(),
            keymap.of(sourcePreservingDefaultKeymap),
            keymap.of(historyKeymap),
            keymap.of(findKeymap),
            EditorView.updateListener.of((update) => {
              if (update.docChanged) {
                callbacksRef.current.onDocumentChange(update.state.doc.toString());
              }
              if (update.selectionSet || update.docChanged) {
                const { anchor, head } = update.state.selection.main;
                callbacksRef.current.onSelectionChange?.({ anchor, head });
              }
              publishStatus(update.view);
            }),
            disabledCompartmentRef.current.of(disabledExtensions(props.disabled)),
            attributesCompartmentRef.current.of(contentAttributes(props)),
          ],
        })),
      });
    } catch {
      mount.replaceChildren();
      callbacksRef.current.onConstructionFailure?.();
      return;
    }

    viewRef.current = view;
    const onNativeHistory = (event: Event): void => {
      const direction: unknown = (event as CustomEvent<unknown>).detail;
      if ((direction !== "undo" && direction !== "redo") || viewRef.current !== view || !(view.hasFocus || openCellEditor(view)?.hasFocus)) return;
      // Even an empty or blocked history belongs to this editor, never Cocoa.
      event.preventDefault();
      if (!actionsBlocked(view)) runOnPage(view, direction === "undo" ? undo : redo);
    };
    window.addEventListener("wenlan-native-history", onNativeHistory);
    publishStatus(view);
    if (focusRequestedRef.current) view.focus();
    return () => {
      window.removeEventListener("wenlan-native-history", onNativeHistory);
      if (viewRef.current === view) viewRef.current = null;
      compositionActiveRef.current = false;
      view.destroy();
      mount.replaceChildren();
    };
    // EditorView lifetime is intentionally keyed only by the edit session.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.sessionId]);

  useLayoutEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({ effects: [setResolvedWikiLinkTargets(props.wikiLinkTargets ?? new Map()), setEditorReferenceContext(props.referenceContext ?? {})] });
    dispatchToOpenCell(view, [setResolvedWikiLinkTargets(props.wikiLinkTargets ?? new Map()), setEditorReferenceContext(cellReferences(props.referenceContext))]);
    refreshTableLinks(view);
  }, [props.wikiLinkTargets, props.referenceContext, props.sessionId]);

  useLayoutEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({
      effects: disabledCompartmentRef.current.reconfigure(disabledExtensions(props.disabled)),
    });
  }, [props.disabled, props.sessionId]);

  useLayoutEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({
      effects: attributesCompartmentRef.current.reconfigure(contentAttributes(props)),
    });
  }, [props.ariaLabel, props.describedBy, props.disabled, props.placeholder, props.sessionId]);

  return (
    <div
      ref={mountRef}
      data-markdown-editor-engine="codemirror"
      style={{ width: "100%", minHeight: `${minHeight}px` }}
      onKeyDownCapture={(event) => {
        if (
          (compositionActiveRef.current || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229)
          && ["Enter", "Escape", "ArrowDown", "ArrowUp", "Tab"].includes(event.key)
        ) {
          // Leave the browser's IME default intact while keeping candidate
          // keys away from CodeMirror's ordinary Enter/Escape keymaps.
          event.stopPropagation();
          return;
        }
        if (
          (event.metaKey || event.ctrlKey) &&
          !event.shiftKey &&
          event.key.toLowerCase() === "s"
        ) {
          event.preventDefault();
          requestSave();
        }
      }}
    />
  );
});

/** Citations are numbered over the whole page, so a table cell leaves them as written. */
function cellReferences(context: MarkdownEditorProps["referenceContext"]) {
  return { ...context, citations: undefined, sourceMemories: undefined };
}

/** What the page's editor hears about links, the cell being typed in must too. */
function dispatchToOpenCell(view: EditorView | null, effects: TransactionSpec["effects"]): void {
  if (view) openCellEditor(view)?.dispatch({ effects });
}

/** The first caret, too, starts after a heading's hidden mark. */
/** A new editor state, with the undo steps another editor of the same text left. */
function startState(savedHistory: unknown, config: EditorStateConfig & { readonly doc: string }): EditorState {
  const fresh = EditorState.create(config);
  if (savedHistory === undefined) return fresh;
  return EditorState.fromJSON(
    { doc: config.doc, selection: fresh.selection.toJSON(), history: savedHistory },
    { extensions: config.extensions },
    { history: historyField },
  );
}

function withSettledCaret(state: EditorState): EditorState {
  return state.update({ selection: state.selection }).state;
}

function disabledExtensions(disabled: boolean) {
  return [EditorState.readOnly.of(disabled), EditorView.editable.of(!disabled)];
}

function contentAttributes(props: Pick<MarkdownEditorProps, "ariaLabel" | "describedBy" | "disabled" | "placeholder">) {
  return [
    EditorView.contentAttributes.of({
      "aria-label": props.ariaLabel,
      "aria-multiline": "true",
      "aria-disabled": String(props.disabled),
      ...(props.describedBy ? { "aria-describedby": props.describedBy } : {}),
    }),
    props.placeholder ? placeholder(props.placeholder) : [],
  ];
}

function linkCompletionLabels(t: TFunction): LinkCompletionLabels {
  return {
    label: t("linkCompletion.label"),
    empty: t("linkCompletion.empty"),
    useAsSource: t("noteBasis.useAsSource"),
    useAsSourceHint: t("noteBasis.useAsSourceHint"),
  };
}

function selectionMenuLabels(t: TFunction): SelectionMenuLabels {
  const own = ["label", "turnInto", "text", "bold", "italic", "strikethrough", "code", "link", "linkField", "addressField", "removeLink"] as const;
  const blocks = ["heading1", "heading2", "heading3", "bulletList", "numberedList", "taskList", "blockquote"] as const;
  return {
    ...Object.fromEntries(own.map((key) => [key, t(`selectionMenu.${key}`)])) as Record<typeof own[number], string>,
    ...Object.fromEntries(blocks.map((key) => [key, t(`slashEditing.${key}`)])) as Record<typeof blocks[number], string>,
    noPages: t("linkCompletion.empty"),
    linkTo: (address) => t("selectionMenu.linkTo", { address, interpolation: { escapeValue: false } }),
  };
}

function tableLabels(t: TFunction): TableLabels {
  const keys = ["addRow", "addColumn", "rowMenu", "columnMenu", "insertAbove", "insertBelow", "moveUp", "moveDown", "deleteRow",
    "insertLeft", "insertRight", "moveLeft", "moveRight", "deleteColumn", "deleteTable"] as const;
  return {
    ...Object.fromEntries(keys.map((key) => [key, t(`tableEditing.${key}`)])) as Omit<TableLabels, "cell">,
    cell: (row, column) => t("tableEditing.cell", { row, column }),
  };
}

/** @codemirror/search reads its labels and screen-reader announcements as phrases. */
function searchPhrases(t: TFunction): Record<string, string> {
  return {
    Find: t("editorSearch.find"),
    Replace: t("editorSearch.replace"),
    next: t("editorSearch.next"),
    previous: t("editorSearch.previous"),
    all: t("editorSearch.selectAll"),
    "match case": t("editorSearch.matchCase"),
    regexp: t("editorSearch.regexp"),
    "by word": t("editorSearch.wholeWord"),
    replace: t("editorSearch.replace"),
    "replace all": t("editorSearch.replaceAll"),
    close: t("common.close"),
    "current match": t("editorSearch.currentMatch"),
    "on line": t("editorSearch.onLine"),
    "replaced match on line $": t("editorSearch.replacedOne"),
    "replaced $ matches": t("editorSearch.replacedMany"),
  };
}

function sourcePasteLabels(t: TFunction): SourcePasteLabels {
  return {
    saving: t("sourcePaste.saving"),
    savedLinkOnly: t("sourcePaste.savedLinkOnly"),
    unreadable: t("sourcePaste.unreadable"),
    failed: t("sourcePaste.failed"),
    retry: t("sourcePaste.retry"),
  };
}
