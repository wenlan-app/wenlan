// SPDX-License-Identifier: AGPL-3.0-only
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type { ComponentType, RefAttributes } from "react";
import { NativeMarkdownEditor } from "./NativeMarkdownEditor";
import type { MaterialGrids } from "./materialCardsEditing";
import type { TextFileStates } from "./writingPresentation";
import type { PageLayersSettings } from "./pageLayersEditing";
import type { SentenceProposalSettings } from "./sentenceProposals";
import type { FixNowSettings } from "./fixNow";
import type { AiChangeMarkSettings } from "./aiChangeMarks";
import type { SentenceAuthorshipSettings } from "./sentenceAuthorship";
import { loadCodeMirrorEditor, loadedCodeMirrorEditor } from "./loadCodeMirrorEditor";

import type { EditorReferenceContext } from "./wikiLinkEditing";
import type { LinkCompletionNote } from "./wikiLinkCompletion";
import type { PastedSourceSaved, SourceCardMount, SourceIconMount, SourceLinkInfo } from "./sourcePaste";
import type { ReferenceTarget } from "../links/referenceTypes";

export interface MarkdownEditorHandle {
  focus(): void;
  runCommand(command: MarkdownEditorCommand): boolean;
  requestSave(): boolean;
  requestCancel(): boolean;
  /**
   * Apply a change made outside this editor (a rename's link rewrite) to the
   * live document, keeping the cursor and the person's own undo steps.
   * `edits` reads the current document. False when the editor cannot take it
   * now (still loading, disabled, or mid composition).
   */
  applyExternalEdits(edits: (document: string) => readonly MarkdownEditorTextEdit[]): boolean;
  /** Select `text` where it first appears and put the cursor there, so the
   *  person can fix a sentence themselves. False when it is not in the page. */
  selectText(text: string): boolean;
  /** Selects the text and opens Fix now on it; false where neither can be done. */
  fixTextNow(text: string): boolean;
  /** Scroll so the heading whose words are `text` sits at the top, without
   *  moving the cursor. False when the page has no such heading. */
  revealHeading(text: string): boolean;
  /** The caret and undo steps, for another editor to go on with. */
  exportState(): MarkdownEditorState | null;
  /** A menu, the find panel, a table cell, selected text or an unfinished word
   *  would be lost if another editor took over now. */
  isBusy(): boolean;
}

export interface MarkdownEditorState {
  readonly selection: MarkdownEditorSelection;
  /** Undo steps of the document they were made in; absent in a plain text box. */
  readonly history?: unknown;
}

/** Replace `from`..`to` of the document with `insert`. */
export interface MarkdownEditorTextEdit {
  readonly from: number;
  readonly to: number;
  readonly insert: string;
  /**
   * The whole construct the edit belongs to (a link's `[[` to `]]`), when it
   * is wider than `from`..`to`. Replayed after undo or redo when the
   * restored text touches any of it. Defaults to `from`..`to`.
   */
  readonly scope?: readonly [from: number, to: number];
}

export type MarkdownEditorCommand =
  /** Open the find and replace panel (CodeMirror only; the native fallback returns false). */
  | "find"
  | "undo"
  | "redo"
  | "paragraph"
  | "heading1"
  | "heading2"
  | "heading3"
  | "bold"
  | "italic"
  | "strikethrough"
  | "inlineCode"
  | "link"
  | "blockquote"
  | "bulletList"
  | "numberedList";

export interface MarkdownEditorStatus {
  sessionId: string;
  engine: "loading" | "codemirror" | "native";
  ready: boolean;
  compositionActive: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

export interface MarkdownEditorSelection {
  anchor: number;
  head: number;
}

export interface MarkdownEditorProps {
  initialDocument: string;
  initialSelection?: MarkdownEditorSelection;
  /** Undo steps from the editor this one goes on from; `initialDocument` must be its text. */
  initialHistory?: unknown;
  sessionId: string;
  seamless?: boolean;
  /** Smallest editor height in CSS pixels; defaults to 300. */
  minHeight?: number;
  /** Shown while the document is empty. */
  placeholder?: string;
  disabled: boolean;
  ariaLabel: string;
  describedBy?: string;
  onDocumentChange(document: string): void;
  onSelectionChange?(selection: MarkdownEditorSelection): void;
  onSave(document: string): void;
  onCancel(): void;
  onFallback(reason: "load" | "construction"): void;
  onStatusChange?(status: MarkdownEditorStatus): void;
  wikiLinkTargets?: ReadonlyMap<string, string>;
  referenceContext?: EditorReferenceContext;
  onReferenceActivate?(target: ReferenceTarget, anchor: HTMLAnchorElement): void;
  onReferencePreview?(target: ReferenceTarget, anchor: HTMLAnchorElement, keyboard: boolean): void;
  onWikiPageActivate?(pageId: string, anchor: HTMLAnchorElement): void;
  onWikiLinkPreview?(pageId: string, anchor: HTMLAnchorElement, keyboard: boolean): void;
  onWikiLinkPreviewLeave?(): void;
  /** Notes offered after typing `[[`. Leave unset to turn the menu off; null
   *  while they are still being read, so the menu waits for them. */
  linkNotes?: readonly LinkCompletionNote[] | null;
  /** The `[[` menu opened or closed. */
  onLinkMenuChange?(open: boolean): void;
  /** The caret is right after a `[`, so the link notes can be read ahead. */
  onLinkBracket?(): void;
  onLinkPick?(note: LinkCompletionNote, asSource: boolean): void;
  /** Links saved as this page's sources; they show their site's icon. */
  sourceLinks?: ReadonlyMap<string, SourceLinkInfo>;
  /** Save a pasted link as a source. Leave unset to paste links as plain text. */
  onSavePastedSource?(url: string, label?: string): Promise<PastedSourceSaved>;
  /** Draws a site icon; passed in so the editor chunk stays free of the icon set. */
  mountSourceIcon?: SourceIconMount;
  /** Draws a saved link as its source's preview card. */
  mountSourceCard?: SourceCardMount;
  /** Short or full and the folded part for AI (UX-VIEW-2, UX-VIEW-3). The
   *  plain-text fallback editor shows the whole text. */
  pageLayers?: PageLayersSettings;
  /** The AI's proposals for the person's sentences, each under its sentence
   *  (UX-WHO-2). The plain-text fallback editor does not draw them. */
  sentenceProposals?: SentenceProposalSettings;
  /** Fix now: a box under the selected text that sends it to the person's
   *  Claude Code. The plain-text fallback editor does not draw it. */
  fixNow?: FixNowSettings | null;
  /** The page being edited, so `![[name]]` embeds can be found anywhere in
   *  the pages folder. */
  pageId?: string | null;
  /** The sentences the AI's newest write changed, marked while the person
   *  asked to see them (UX-WHO-2). The plain-text fallback editor does not
   *  draw them. */
  aiChangeMarks?: AiChangeMarkSettings | null;
  /** Who said each sentence, and the ones that can't be backed up (UX-WHO-1,
   *  UX-WHO-4). The plain-text fallback editor does not draw them. */
  sentenceAuthorship?: SentenceAuthorshipSettings | null;
  /** Draws a page's material cards. The plain-text fallback editor shows
   *  their Markdown. */
  materialGrids?: MaterialGrids | null;
  /** Says what is up with a file the text names, after its name. */
  textFiles?: TextFileStates | null;
}

export const MarkdownEditor = forwardRef<MarkdownEditorHandle, MarkdownEditorProps>(
  function MarkdownEditor(props, ref) {
    return <MarkdownEditorSession key={props.sessionId} ref={ref} {...props} />;
  },
);

const MarkdownEditorSession = forwardRef<MarkdownEditorHandle, MarkdownEditorProps>(
  function MarkdownEditorSession(props, ref) {
    const editorRef = useRef<MarkdownEditorHandle>(null);
    const pendingFocusRef = useRef(false);
    const focusRequestedRef = useRef(false);
    const layoutLifetimeRef = useRef(false);
    const callbacksRef = useRef({
      onFallback: props.onFallback,
      onCancel: props.onCancel,
      onStatusChange: props.onStatusChange,
    });
    const originalDocumentRef = useRef(props.initialDocument);
    const originalSelectionRef = useRef(props.initialSelection);
    const originalHistoryRef = useRef(props.initialHistory);
    const fallbackEmittedRef = useRef(false);
    const [loadState, setLoadState] = useState<LoadState>(() => {
      const Editor = loadedCodeMirrorEditor()?.CodeMirrorMarkdownEditor;
      return Editor
        ? { sessionId: props.sessionId, status: "loaded", Editor }
        : { sessionId: props.sessionId, status: "loading" };
    });

    useImperativeHandle(
      ref,
      () => ({
        focus(): void {
          focusRequestedRef.current = true;
          if (editorRef.current) {
            editorRef.current.focus();
          } else {
            pendingFocusRef.current = true;
          }
        },
        runCommand(command): boolean {
          return editorRef.current?.runCommand(command) ?? false;
        },
        requestSave(): boolean {
          return editorRef.current?.requestSave() ?? false;
        },
        applyExternalEdits(edits): boolean {
          return editorRef.current?.applyExternalEdits(edits) ?? false;
        },
        fixTextNow(text): boolean {
          return editorRef.current?.fixTextNow(text) ?? false;
        },
        selectText(text): boolean {
          return editorRef.current?.selectText(text) ?? false;
        },
        revealHeading(text): boolean {
          return editorRef.current?.revealHeading(text) ?? false;
        },
        exportState(): MarkdownEditorState | null {
          return editorRef.current?.exportState() ?? null;
        },
        isBusy(): boolean {
          return editorRef.current?.isBusy() ?? true;
        },
        requestCancel(): boolean {
          if (editorRef.current) return editorRef.current.requestCancel();
          callbacksRef.current.onCancel();
          return true;
        },
      }),
      [],
    );

    useLayoutEffect(() => {
      layoutLifetimeRef.current = true;
      return () => {
        layoutLifetimeRef.current = false;
      };
    }, []);

    useLayoutEffect(() => {
      callbacksRef.current = {
        onFallback: props.onFallback,
        onCancel: props.onCancel,
        onStatusChange: props.onStatusChange,
      };
    }, [props.onCancel, props.onFallback, props.onStatusChange]);

    useLayoutEffect(() => {
      // An editor drawn at once has already reported that it is ready.
      if (loadState.status === "loaded") return;
      callbacksRef.current.onStatusChange?.({
        sessionId: props.sessionId,
        engine: "loading",
        ready: false,
        compositionActive: false,
        canUndo: false,
        canRedo: false,
      });
      // Loading belongs to the keyed edit session.
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [props.sessionId]);

    const setEditorRef = useCallback((editor: MarkdownEditorHandle | null) => {
      editorRef.current = editor;
      if (editor && pendingFocusRef.current) {
        pendingFocusRef.current = false;
        editor.focus();
      }
    }, []);

    const activateFallback = useCallback(
      (sessionId: string, reason: "load" | "construction") => {
        if (sessionId !== props.sessionId) return;
        setLoadState({ sessionId, status: "fallback" });
        if (!fallbackEmittedRef.current) {
          fallbackEmittedRef.current = true;
          callbacksRef.current.onFallback(reason);
        }
      },
      [props.sessionId],
    );

    useEffect(() => {
      if (loadState.status === "loaded") return;
      let active = true;
      setLoadState({ sessionId: props.sessionId, status: "loading" });

      loadCodeMirrorEditor().then(
        (module) => {
          if (!active || !layoutLifetimeRef.current) return;
          if (!module.CodeMirrorMarkdownEditor) {
            activateFallback(props.sessionId, "load");
            return;
          }
          setLoadState({
            sessionId: props.sessionId,
            status: "loaded",
            Editor: module.CodeMirrorMarkdownEditor,
          });
        },
        () => {
          if (active && layoutLifetimeRef.current) {
            activateFallback(props.sessionId, "load");
          }
        },
      );

      return () => {
        active = false;
      };
      // Loading belongs to the keyed edit session.
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [activateFallback, props.sessionId]);

    if (loadState.sessionId !== props.sessionId || loadState.status === "loading") {
      return null;
    }

    const sessionProps = {
      ...props,
      initialDocument: originalDocumentRef.current,
      initialSelection: originalSelectionRef.current,
      initialHistory: originalHistoryRef.current,
    };

    if (loadState.status === "fallback") {
      return (
        <>
          <span
            data-testid="markdown-editor-fallback"
            data-markdown-editor-fallback="true"
            aria-hidden="true"
          />
          <NativeMarkdownEditor ref={setEditorRef} {...sessionProps} />
        </>
      );
    }

    const LoadedEditor = loadState.Editor;
    return (
      <LoadedEditor
        ref={setEditorRef}
        {...sessionProps}
        onConstructionFailure={() => {
          if (focusRequestedRef.current) pendingFocusRef.current = true;
          activateFallback(props.sessionId, "construction");
        }}
      />
    );
  },
);

type LoadedEditor = ComponentType<
  MarkdownEditorProps &
    RefAttributes<MarkdownEditorHandle> & {
      onConstructionFailure?(): void;
    }
>;

type LoadState =
  | { sessionId: string; status: "loading" }
  | { sessionId: string; status: "fallback" }
  | { sessionId: string; status: "loaded"; Editor: LoadedEditor };
