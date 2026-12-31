// SPDX-License-Identifier: AGPL-3.0-only
import { StrictMode, createRef } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { EditorView } from "@codemirror/view";
import { isolateHistory, redo, undo, undoDepth } from "@codemirror/commands";
import { SearchQuery, replaceAll, setSearchQuery } from "@codemirror/search";
import { i18n } from "../../../i18n";
import { cardSection } from "../../../lib/materialCards";
import { CodeMirrorMarkdownEditor } from "./CodeMirrorMarkdownEditor";
import { renamedLinkEdits } from "../pages/renameLinkRewrite";
import type {
  MarkdownEditorHandle,
  MarkdownEditorProps,
  MarkdownEditorStatus,
} from "./MarkdownEditor";
import {
  editorViewFromTextbox,
  installCodeMirrorDomPolyfills,
  pasteText,
  pressKey,
  replaceDocument,
  selectRange,
  typeText,
} from "./editorTestUtils";

beforeAll(() => {
  installCodeMirrorDomPolyfills();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const baseProps = (overrides: Partial<MarkdownEditorProps> = {}): MarkdownEditorProps => ({
  initialDocument: "alpha\nbeta",
  sessionId: "page-1:1",
  disabled: false,
  ariaLabel: "Page source",
  onDocumentChange: vi.fn(),
  onSave: vi.fn(),
  onCancel: vi.fn(),
  onFallback: vi.fn(),
  ...overrides,
});

function lastStatus(callback: ReturnType<typeof vi.fn>): MarkdownEditorStatus {
  const calls = callback.mock.calls as Array<[MarkdownEditorStatus]>;
  const status = calls[calls.length - 1]?.[0];
  if (!status) throw new Error("Expected an editor status update");
  return status;
}

describe("CodeMirrorMarkdownEditor", () => {
  const fixNowSettings = () => ({
    labels: { note: "What should change?", to: "To Claude Code", fix: "Fix now", working: "Fixing…", undo: "Undo", fixed: "Fixed", waiting: "", close: "Close", tooLong: "" },
    phase: "idle" as const, pinned: null, error: null, unavailable: null, draft: "", done: null,
    onFix: vi.fn(), onUndo: vi.fn(), onClose: vi.fn(),
  });

  it("UX-WHO-3: fixTextNow opens Fix now on the sentence the cursor is in, also after typing and when asked twice", () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "Museum\n\nOpen daily.\n\nLibrary\n\nOpen daily.", fixNow: fixNowSettings() })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    const second = view.state.doc.toString().lastIndexOf("Open daily.");
    // Typed text, then the cursor put in the second "Open daily." without a selection of the person's own.
    act(() => { view.dispatch({ changes: { from: 0, insert: "x" } }); view.dispatch({ changes: { from: 0, to: 1 } }); view.dispatch({ selection: { anchor: second + 3 } }); });
    let opened = false;
    act(() => { opened = ref.current!.fixTextNow("Open daily."); });
    expect(opened).toBe(true);
    expect(view.state.selection.main).toMatchObject({ from: second, to: second + "Open daily.".length });
    expect(view.dom.querySelectorAll(".cm-fix-now-note")).toHaveLength(1);
    act(() => { opened = ref.current!.fixTextNow("Open daily."); });
    expect(opened).toBe(true);
    expect(view.dom.querySelectorAll(".cm-fix-now-note")).toHaveLength(1);
  });

  it("UX-WHO-3: fixTextNow asked twice where Fix now cannot run keeps the box that says why", () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ fixNow: { ...fixNowSettings(), unavailable: "This page is locked. Unlock it to fix it." } })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    const asked: boolean[] = [];
    act(() => { asked.push(ref.current!.fixTextNow("beta")); });
    act(() => { asked.push(ref.current!.fixTextNow("beta")); });
    expect(asked).toEqual([true, true]);
    expect(view.dom.querySelectorAll(".cm-fix-now--unavailable")).toHaveLength(1);
  });

  it("UX-WHO-3: fixTextNow says no when the words are not on the page", () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ fixNow: fixNowSettings() })} />);
    expect(ref.current!.fixTextNow("Not here.")).toBe(false);
  });

  it("restores directional selection and clamps it when a new session opens shorter text", () => {
    const props = baseProps({ initialSelection: { anchor: 8, head: 2 } });
    const { rerender } = render(<CodeMirrorMarkdownEditor {...props} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    expect(view.state.selection.main).toMatchObject({ anchor: 8, head: 2 });
    expect(props.onDocumentChange).not.toHaveBeenCalled();

    act(() => selectRange(view, 4, 1));
    rerender(<CodeMirrorMarkdownEditor {...props} initialSelection={{ anchor: 0, head: 0 }} />);
    expect(view.state.selection.main).toMatchObject({ anchor: 4, head: 1 });
    rerender(<CodeMirrorMarkdownEditor {...props} sessionId="page-1:2" initialDocument="xy"
      initialSelection={{ anchor: 8, head: -2 }} />);
    expect(editorViewFromTextbox(screen.getByRole("textbox")).state.selection.main)
      .toMatchObject({ anchor: 2, head: 0 });
    expect(props.onDocumentChange).not.toHaveBeenCalled();
  });

  it("goes to a material card by its title, and not to a heading of that name", () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "# Hall\n\n> [!material] Hall\n> `/f/hall.png`" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    const scroll = vi.spyOn(EditorView, "scrollIntoView");
    const went = () => view.state.doc.lineAt(scroll.mock.lastCall![0] as number).number;
    act(() => { expect(ref.current?.revealHeading(cardSection("Hall"))).toBe(true); });
    expect(went()).toBe(3);
    act(() => { expect(ref.current?.revealHeading("Hall")).toBe(true); });
    expect(went()).toBe(1);
    act(() => { expect(ref.current?.revealHeading(cardSection("Lake"))).toBe(false); });
    scroll.mockRestore();
  });

  it("replays an outside link rewrite on text that undo brings back", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    const onDocumentChange = vi.fn();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "See [[Old]].\nKeep.", onDocumentChange })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    // The person deletes the line naming the old title, then the page is renamed.
    act(() => { view.dispatch({ changes: { from: 0, to: 13 }, userEvent: "delete" }); });
    expect(view.state.doc.toString()).toBe("Keep.");
    const rewrite = (doc: string) => {
      const at = doc.indexOf("[[Old]]");
      return at < 0 ? [] : [{ from: at + 2, to: at + 5, insert: "New" }];
    };
    act(() => { expect(ref.current?.applyExternalEdits(rewrite)).toBe(true); });
    act(() => { undo(view); });
    await waitFor(() => expect(view.state.doc.toString()).toBe("See [[New]].\nKeep."));
    expect(onDocumentChange).toHaveBeenLastCalledWith("See [[New]].\nKeep.");
    // The replay is not a step of its own: one more undo has nothing left.
    expect(undoDepth(view.state)).toBe(0);
    act(() => { redo(view); });
    await waitFor(() => expect(view.state.doc.toString()).toBe("Keep."));
  });

  it("keeps an old-title link typed after the rename when undo restores other text", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "Intro.\nKeep." })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    const rewrite = (doc: string) => [...doc.matchAll(/\[\[Old\]\]/g)]
      .map((match) => ({ from: match.index + 2, to: match.index + 5, insert: "New" }));
    act(() => { expect(ref.current?.applyExternalEdits(rewrite)).toBe(true); });
    // A new page now carries the old title; the person links to it on purpose.
    act(() => { view.dispatch({ changes: { from: view.state.doc.length, insert: " See [[Old]]." }, userEvent: "input.type", annotations: isolateHistory.of("full") }); });
    // Then deletes an unrelated line, and takes that back.
    act(() => { view.dispatch({ changes: { from: 0, to: 7 }, userEvent: "delete", annotations: isolateHistory.of("full") }); });
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("Intro.\nKeep. See [[Old]].");
    // Negative control: text the undo itself restores is still rewritten.
    act(() => { view.dispatch({ changes: { from: 0, to: 7, insert: "[[Old]] " }, userEvent: "input.type", annotations: isolateHistory.of("full") }); });
    act(() => { view.dispatch({ changes: { from: 0, to: 8 }, userEvent: "delete", annotations: isolateHistory.of("full") }); });
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("[[New]] Keep. See [[Old]].");
  });

  it("starts after a heading's hidden mark, so typing keeps the heading", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "# Title" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => { view.focus(); typeText(view, "x"); });
    expect(view.state.doc.toString()).toBe("# xTitle");
  });

  it("rewrites a link that undo completes by restoring part of it", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "[[Old]] [[Old]]" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    // Delete only the "d" of the first link, then rename Old to New.
    act(() => { view.dispatch({ changes: { from: 4, to: 5 }, userEvent: "delete", annotations: isolateHistory.of("full") }); });
    act(() => { expect(ref.current?.applyExternalEdits((doc) => renamedLinkEdits(doc, "Old", "New"))).toBe(true); });
    expect(view.state.doc.toString()).toBe("[[Ol]] [[New]]");
    // Undo puts back one letter, inside the target: the link names Old again.
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("[[New]] [[New]]");
    // The old check wanted the whole target inside the restored text; here
    // the restored "d" (4..5) does not hold the target (2..5).
    const target = renamedLinkEdits("[[Old]] [[New]]", "Old", "New")[0];
    expect(target.from >= 4 && target.to <= 5).toBe(false);
  });

  it("rewrites a link that undo completes by restoring its closing bracket", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "[[Old]] x" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => { view.dispatch({ changes: { from: 6, to: 7 }, annotations: isolateHistory.of("full") }); });
    act(() => { expect(ref.current?.applyExternalEdits((doc) => renamedLinkEdits(doc, "Old", "New"))).toBe(true); });
    expect(view.state.doc.toString()).toBe("[[Old] x");
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("[[New]] x");
  });

  it("negative control: without the link's whole span, a restored bracket leaves the old title", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "[[Old]] x" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => { view.dispatch({ changes: { from: 6, to: 7 }, annotations: isolateHistory.of("full") }); });
    const targetOnly = (doc: string) => renamedLinkEdits(doc, "Old", "New").map(({ from, to, insert }) => ({ from, to, insert }));
    act(() => { expect(ref.current?.applyExternalEdits(targetOnly)).toBe(true); });
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("[[Old]] x");
  });

  it("leaves text undo brings back as it was when no outside rewrite applies", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "See [[Old]].\nKeep." })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => { view.dispatch({ changes: { from: 0, to: 13 }, userEvent: "delete" }); });
    // An expired rename rewrites nothing.
    act(() => { expect(ref.current?.applyExternalEdits(() => [])).toBe(true); });
    act(() => { undo(view); });
    await Promise.resolve();
    expect(view.state.doc.toString()).toBe("See [[Old]].\nKeep.");
  });

  it("reports selection-only changes through the latest callback without writing text", () => {
    const firstSelection = vi.fn();
    const latestSelection = vi.fn();
    const props = baseProps({ onSelectionChange: firstSelection });
    const { rerender } = render(<CodeMirrorMarkdownEditor {...props} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    rerender(<CodeMirrorMarkdownEditor {...props} onSelectionChange={latestSelection} />);
    act(() => selectRange(view, 7, 1));
    expect(firstSelection).not.toHaveBeenCalled();
    expect(latestSelection).toHaveBeenLastCalledWith({ anchor: 7, head: 1 });
    expect(props.onDocumentChange).not.toHaveBeenCalled();
    expect(props.onSave).not.toHaveBeenCalled();
  });

  it("reports the selection mapped into a changed document", () => {
    const onSelectionChange = vi.fn();
    const props = baseProps({ initialSelection: { anchor: 10, head: 10 }, onSelectionChange });
    render(<CodeMirrorMarkdownEditor {...props} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => replaceDocument(view, "xy"));
    expect(onSelectionChange).toHaveBeenLastCalledWith({ anchor: 2, head: 2 });
    expect(props.onDocumentChange).toHaveBeenCalledExactlyOnceWith("xy");
  });

  it("keeps slash navigation and dismissal in the same writing session without canceling", () => {
    const props = baseProps({ initialDocument: "" });
    render(<CodeMirrorMarkdownEditor {...props} />);
    const textbox = screen.getByRole("textbox", { name: "Page source" });
    const view = editorViewFromTextbox(textbox);
    act(() => {
      view.focus();
      view.dispatch({ changes: { from: 0, insert: "/" }, selection: { anchor: 1 }, userEvent: "input.type" });
    });
    expect(textbox).toHaveAttribute("aria-activedescendant", expect.stringContaining("heading1"));
    act(() => pressKey(textbox, "ArrowDown"));
    expect(textbox).toHaveAttribute("aria-activedescendant", expect.stringContaining("heading2"));
    act(() => pressKey(textbox, "Escape"));
    expect(textbox).not.toHaveAttribute("aria-activedescendant");
    expect(view.state.doc.toString()).toBe("/");
    expect(props.onCancel).not.toHaveBeenCalled();
    expect(props.onDocumentChange).toHaveBeenCalledTimes(1);
    expect(textbox).toHaveFocus();
  });

  it("closes slash before IME input and does not reopen on composition commit", async () => {
    const props = baseProps({ initialDocument: "" });
    render(<CodeMirrorMarkdownEditor {...props} />);
    const textbox = screen.getByRole("textbox", { name: "Page source" });
    const view = editorViewFromTextbox(textbox);
    act(() => {
      view.focus();
      view.dispatch({ changes: { from: 0, insert: "/" }, selection: { anchor: 1 }, userEvent: "input.type" });
      fireEvent.compositionStart(textbox);
    });
    expect(textbox).not.toHaveAttribute("aria-controls");
    act(() => {
      pressKey(textbox, "Enter", { isComposing: true, keyCode: 229 });
      pressKey(textbox, "Escape", { isComposing: true, keyCode: 229 });
      view.dispatch({ changes: { from: 1, insert: "中" }, selection: { anchor: 2 }, userEvent: "input.type.compose" });
    });
    await act(async () => { fireEvent.compositionEnd(textbox); await Promise.resolve(); });
    expect(view.state.doc.toString()).toBe("/中");
    expect(textbox).not.toHaveAttribute("aria-controls");
    expect(props.onCancel).not.toHaveBeenCalled();
    expect(props.onSave).not.toHaveBeenCalled();
  });

  it("accepts slash as exact source once and keeps readonly changes in the same editor", () => {
    const props = baseProps({ initialDocument: "" });
    const { rerender } = render(<CodeMirrorMarkdownEditor {...props} />);
    const textbox = screen.getByRole("textbox", { name: "Page source" });
    const view = editorViewFromTextbox(textbox);
    act(() => {
      view.focus();
      view.dispatch({ changes: { from: 0, insert: "/" }, selection: { anchor: 1 }, userEvent: "input.type" });
    });
    vi.mocked(props.onDocumentChange).mockClear();
    act(() => pressKey(textbox, "Enter"));
    expect(props.onDocumentChange).toHaveBeenCalledExactlyOnceWith("# ");
    act(() => { replaceDocument(view, ""); selectRange(view, 0); view.dispatch({ changes: { from: 0, insert: "/" }, selection: { anchor: 1 }, userEvent: "input.type" }); });
    rerender(<CodeMirrorMarkdownEditor {...props} disabled />);
    expect(editorViewFromTextbox(textbox)).toBe(view);
    expect(textbox).not.toHaveAttribute("aria-controls");
    act(() => pressKey(textbox, "Enter"));
    expect(view.state.doc.toString()).toBe("/");
  });

  it("constructs and destroys exactly one live view under StrictMode replay without emitting callbacks", () => {
    const destroy = vi.spyOn(EditorView.prototype, "destroy");
    const props = baseProps();
    const { container, unmount } = render(
      <StrictMode>
        <CodeMirrorMarkdownEditor {...props} />
      </StrictMode>,
    );

    expect(container.querySelectorAll(".cm-editor")).toHaveLength(1);
    expect(container.firstElementChild).toHaveStyle({ width: "100%", minHeight: "300px" });
    expect(destroy).toHaveBeenCalledTimes(1);
    expect(props.onDocumentChange).not.toHaveBeenCalled();
    expect(props.onSave).not.toHaveBeenCalled();
    expect(props.onCancel).not.toHaveBeenCalled();
    expect(props.onFallback).not.toHaveBeenCalled();

    unmount();
    expect(destroy).toHaveBeenCalledTimes(2);
    expect(container.querySelectorAll(".cm-editor")).toHaveLength(0);
  });

  it("grows with the Page shell instead of owning a nested vertical scroller", () => {
    const { container } = render(
      <CodeMirrorMarkdownEditor
        {...baseProps({
          initialDocument: Array.from(
            { length: 120 },
            (_, index) => `Long editor line ${index + 1}`,
          ).join("\n"),
        })}
      />,
    );
    const scroller = container.querySelector<HTMLElement>(".cm-scroller");

    expect(scroller).not.toBeNull();
    expect(scroller).toHaveStyle({
      height: "auto",
      overflow: "visible",
    });
  });

  it("keeps document, selection, and undo history when same-session props change", () => {
    const first = baseProps();
    const { rerender } = render(<CodeMirrorMarkdownEditor {...first} />);
    const textbox = screen.getByRole("textbox", { name: "Page source" });
    const view = editorViewFromTextbox(textbox);

    act(() => {
      replaceDocument(view, "draft");
      selectRange(view, 2);
    });

    rerender(
      <CodeMirrorMarkdownEditor
        {...baseProps({
          initialDocument: "remote refetch must be ignored",
          sessionId: first.sessionId,
        })}
      />,
    );

    expect(view.state.doc.toString()).toBe("draft");
    expect(view.state.selection.main.anchor).toBe(2);
    act(() => {
      expect(undo(view)).toBe(true);
    });
    expect(view.state.doc.toString()).toBe("alpha\nbeta");
  });

  it("keeps contextual presentation and canonical source across same-session rerenders", () => {
    const onDocumentChange = vi.fn();
    const onStatusChange = vi.fn();
    const props = baseProps({
      initialDocument: "# Heading\n\n**bold**",
      onDocumentChange,
      onStatusChange,
    });
    const { rerender } = render(<CodeMirrorMarkdownEditor {...props} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));

    act(() => {
      replaceDocument(view, "# Draft\n\n**bold**");
      selectRange(view, view.state.doc.length);
    });
    const selection = view.state.selection;
    const historyDepth = undoDepth(view.state);
    onDocumentChange.mockClear();

    rerender(
      <CodeMirrorMarkdownEditor
        {...props}
        initialDocument="remote refetch must be ignored"
      />,
    );

    const sameView = editorViewFromTextbox(screen.getByRole("textbox"));
    expect(sameView).toBe(view);
    expect(view.dom).toHaveAttribute("data-editor-presentation-mode", "writing");
    expect(view.state.doc.toString()).toBe("# Draft\n\n**bold**");
    expect(view.state.selection.eq(selection)).toBe(true);
    expect(undoDepth(view.state)).toBe(historyDepth);
    expect(onDocumentChange).not.toHaveBeenCalled();
    expect(lastStatus(onStatusChange)).toMatchObject({
      sessionId: props.sessionId,
      engine: "codemirror",
      ready: true,
    });
  });

  it("runs toolbar commands through the live handle and publishes history status", () => {
    const ref = createRef<MarkdownEditorHandle>();
    const onStatusChange = vi.fn();
    render(
      <CodeMirrorMarkdownEditor
        ref={ref}
        {...baseProps({
          initialDocument: "alpha",
          onStatusChange,
        })}
      />,
    );
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => selectRange(view, 0, view.state.doc.length));

    let formatted = false;
    act(() => {
      formatted = ref.current?.runCommand("bold") ?? false;
    });

    expect(formatted).toBe(true);
    expect(view.state.doc.toString()).toBe("**alpha**");
    expect(lastStatus(onStatusChange)).toMatchObject({ canUndo: true, canRedo: false });

    let undone = false;
    act(() => {
      undone = ref.current?.runCommand("undo") ?? false;
    });

    expect(undone).toBe(true);
    expect(view.state.doc.toString()).toBe("alpha");
    expect(lastStatus(onStatusChange)).toMatchObject({ canUndo: false, canRedo: true });
  });

  it("saves and cancels from the live handle with fresh callbacks", () => {
    const ref = createRef<MarkdownEditorHandle>();
    const firstSave = vi.fn();
    const firstCancel = vi.fn();
    const secondSave = vi.fn();
    const secondCancel = vi.fn();
    const { rerender } = render(
      <CodeMirrorMarkdownEditor
        ref={ref}
        {...baseProps({ onSave: firstSave, onCancel: firstCancel })}
      />,
    );
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => replaceDocument(view, "live document"));

    rerender(
      <CodeMirrorMarkdownEditor
        ref={ref}
        {...baseProps({ onSave: secondSave, onCancel: secondCancel })}
      />,
    );
    act(() => {
      expect(ref.current?.requestSave()).toBe(true);
      expect(ref.current?.requestCancel()).toBe(true);
    });

    expect(firstSave).not.toHaveBeenCalled();
    expect(firstCancel).not.toHaveBeenCalled();
    expect(secondSave).toHaveBeenCalledWith("live document");
    expect(secondCancel).toHaveBeenCalledOnce();
  });

  it("keeps the page formatted while composition blocks every imperative action", async () => {
    const ref = createRef<MarkdownEditorHandle>();
    const onSave = vi.fn();
    const onCancel = vi.fn();
    const onStatusChange = vi.fn();
    const props = baseProps({
      initialDocument: "**bold**\naway",
      onSave,
      onCancel,
      onStatusChange,
    });
    render(<CodeMirrorMarkdownEditor ref={ref} {...props} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, view.state.doc.length));
    expect(view.contentDOM.querySelector(".cm-line")?.textContent).toBe("bold");

    act(() => fireEvent.compositionStart(textbox));

    expect(lastStatus(onStatusChange)).toMatchObject({
      compositionActive: true,
    });
    expect(view.contentDOM.querySelector(".cm-line")?.textContent).toBe("bold");
    expect(ref.current?.runCommand("italic")).toBe(false);
    expect(ref.current?.requestSave()).toBe(false);
    expect(ref.current?.requestCancel()).toBe(false);

    expect(view.dom).toHaveAttribute("data-editor-presentation-mode", "writing");

    act(() => fireEvent.compositionEnd(textbox));
    await act(async () => {
      await Promise.resolve();
    });

    expect(view.dom).toHaveAttribute("data-editor-presentation-mode", "writing");
    expect(lastStatus(onStatusChange)).toMatchObject({
      compositionActive: false,
    });
    expect(view.contentDOM.querySelector(".cm-line")?.textContent).toBe("bold");
    expect(onSave).not.toHaveBeenCalled();
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("blocks every imperative action after read-only reconfiguration", () => {
    const ref = createRef<MarkdownEditorHandle>();
    const onSave = vi.fn();
    const onCancel = vi.fn();
    const props = baseProps({ onSave, onCancel });
    const { rerender } = render(<CodeMirrorMarkdownEditor ref={ref} {...props} />);

    rerender(<CodeMirrorMarkdownEditor ref={ref} {...props} disabled />);

    expect(ref.current?.runCommand("bold")).toBe(false);
    expect(ref.current?.requestSave()).toBe(false);
    expect(ref.current?.requestCancel()).toBe(false);
    expect(onSave).not.toHaveBeenCalled();
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("reconstructs only when sessionId changes", () => {
    const destroy = vi.spyOn(EditorView.prototype, "destroy");
    const { rerender } = render(<CodeMirrorMarkdownEditor {...baseProps()} />);
    const firstView = editorViewFromTextbox(screen.getByRole("textbox"));

    rerender(
      <CodeMirrorMarkdownEditor
        {...baseProps({ initialDocument: "next", sessionId: "page-1:2" })}
      />,
    );

    const nextView = editorViewFromTextbox(screen.getByRole("textbox"));
    expect(nextView).not.toBe(firstView);
    expect(nextView.state.doc.toString()).toBe("next");
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("uses fresh callbacks without reconstructing the view", () => {
    const firstChange = vi.fn();
    const secondChange = vi.fn();
    const firstSave = vi.fn();
    const secondSave = vi.fn();
    const { rerender } = render(
      <CodeMirrorMarkdownEditor
        {...baseProps({ onDocumentChange: firstChange, onSave: firstSave })}
      />,
    );
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);

    rerender(
      <CodeMirrorMarkdownEditor
        {...baseProps({ onDocumentChange: secondChange, onSave: secondSave })}
      />,
    );
    act(() => replaceDocument(view, "fresh CJK 中文 😀 e\u0301"));
    act(() => pressKey(textbox, "s", { ctrlKey: true }));

    expect(firstChange).not.toHaveBeenCalled();
    expect(secondChange).toHaveBeenLastCalledWith("fresh CJK 中文 😀 e\u0301");
    expect(firstSave).not.toHaveBeenCalled();
    expect(secondSave).toHaveBeenCalledWith("fresh CJK 中文 😀 e\u0301");
  });

  it("reconfigures disabled and accessibility attributes without reconstructing", () => {
    const { rerender } = render(<CodeMirrorMarkdownEditor {...baseProps()} />);
    const textbox = screen.getByRole("textbox", { name: "Page source" });
    const view = editorViewFromTextbox(textbox);

    rerender(
      <CodeMirrorMarkdownEditor
        {...baseProps({
          disabled: true,
          ariaLabel: "Readonly source",
          describedBy: "editor-help",
        })}
      />,
    );

    const reconfigured = screen.getByRole("textbox", { name: "Readonly source" });
    expect(editorViewFromTextbox(reconfigured)).toBe(view);
    expect(reconfigured).toHaveAttribute("aria-multiline", "true");
    expect(reconfigured).toHaveAttribute("aria-describedby", "editor-help");
    expect(reconfigured).toHaveAttribute("aria-disabled", "true");
    expect(reconfigured).toHaveAttribute("contenteditable", "false");
    expect(view.state.readOnly).toBe(true);

    rerender(<CodeMirrorMarkdownEditor {...baseProps({ ariaLabel: "Writable source" })} />);
    expect(screen.getByRole("textbox", { name: "Writable source" })).not.toHaveAttribute(
      "aria-describedby",
    );
    expect(view.state.readOnly).toBe(false);
  });

  it("focuses only through the imperative handle", () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps()} />);
    const textbox = screen.getByRole("textbox");
    const focus = vi.spyOn(editorViewFromTextbox(textbox), "focus");

    act(() => ref.current?.focus());

    expect(focus).toHaveBeenCalledOnce();
  });

  it.each([
    ["Enter", { ctrlKey: true }],
    ["s", { ctrlKey: true }],
  ] as const)("%s saves the current synchronous document", (key, options) => {
    const onSave = vi.fn();
    render(<CodeMirrorMarkdownEditor {...baseProps({ onSave })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => replaceDocument(view, "current\nsource"));

    let event!: KeyboardEvent;
    act(() => {
      event = pressKey(textbox, key, options);
    });

    expect(onSave).toHaveBeenCalledWith("current\nsource");
    expect(event.defaultPrevented).toBe(true);
  });

  it("commits browser-order composition input once and immediately saves the final snapshot", async () => {
    const onDocumentChange = vi.fn();
    const onSave = vi.fn();
    const onCancel = vi.fn();
    render(
      <CodeMirrorMarkdownEditor
        {...baseProps({ onDocumentChange, onSave, onCancel })}
      />,
    );
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => {
      view.focus();
      selectRange(view, view.state.doc.length);
    });

    act(() => {
      fireEvent.compositionStart(textbox, { data: "中" });
      fireEvent.compositionUpdate(textbox, { data: "中" });

      textbox.dispatchEvent(
        new InputEvent("beforeinput", {
          bubbles: true,
          cancelable: true,
          data: "中",
          inputType: "insertCompositionText",
          isComposing: true,
        }),
      );

      const finalLine = textbox.querySelectorAll(".cm-line").item(1);
      const composedText = document.createTextNode("中");
      finalLine.append(composedText);
      const range = document.createRange();
      range.setStartAfter(composedText);
      range.collapse(true);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);

      textbox.dispatchEvent(
        new InputEvent("input", {
          bubbles: true,
          data: "中",
          inputType: "insertCompositionText",
          isComposing: true,
        }),
      );
      fireEvent.compositionEnd(textbox, { data: "中" });
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(view.compositionStarted).toBe(false);
    expect(view.composing).toBe(false);

    let saveEvent!: KeyboardEvent;
    act(() => {
      saveEvent = pressKey(textbox, "s", { ctrlKey: true });
    });

    expect(view.state.doc.toString()).toBe("alpha\nbeta中");
    expect(onDocumentChange).toHaveBeenCalledOnce();
    expect(onDocumentChange).toHaveBeenCalledWith("alpha\nbeta中");
    expect(view.state.selection.main).toMatchObject({
      anchor: "alpha\nbeta中".length,
      head: "alpha\nbeta中".length,
    });
    expect(saveEvent.defaultPrevented).toBe(true);
    expect(onSave).toHaveBeenCalledOnce();
    expect(onSave).toHaveBeenCalledWith("alpha\nbeta中");
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("consumes custom shortcuts without action or mutation after disabled reconfiguration", () => {
    const onSave = vi.fn();
    const onCancel = vi.fn();
    const { rerender } = render(
      <CodeMirrorMarkdownEditor {...baseProps({ onSave, onCancel })} />,
    );
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    rerender(
      <CodeMirrorMarkdownEditor {...baseProps({ disabled: true, onSave, onCancel })} />,
    );
    const before = view.state.doc.toString();

    let saveEvent!: KeyboardEvent;
    let enterEvent!: KeyboardEvent;
    let escapeEvent!: KeyboardEvent;
    act(() => {
      saveEvent = pressKey(textbox, "s", { ctrlKey: true });
      enterEvent = pressKey(textbox, "Enter", { ctrlKey: true });
      escapeEvent = pressKey(textbox, "Escape");
    });

    expect(saveEvent.defaultPrevented).toBe(true);
    expect(enterEvent.defaultPrevented).toBe(true);
    expect(escapeEvent.defaultPrevented).toBe(true);
    expect(view.state.doc.toString()).toBe(before);
    expect(onSave).not.toHaveBeenCalled();
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("cancels on Escape outside composition and leaves the next Tab to move focus", () => {
    const onCancel = vi.fn();
    render(<CodeMirrorMarkdownEditor {...baseProps({ onCancel })} />);
    const textbox = screen.getByRole("textbox");

    let tab!: KeyboardEvent;
    act(() => {
      pressKey(textbox, "Escape", { keyCode: 27 } as KeyboardEventInit);
      tab = pressKey(textbox, "Tab", { keyCode: 9 } as KeyboardEventInit);
    });

    expect(onCancel).toHaveBeenCalledOnce();
    expect(tab.defaultPrevented).toBe(false);
  });

  it("pastes a URL literally over selected text", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "select me" })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, 0, view.state.doc.length));

    act(() => pasteText(textbox, "https://wenlan.app/path"));

    expect(view.state.doc.toString()).toBe("https://wenlan.app/path");
  });

  it.each([
    ["bullet list", "- item", "- item\n- "],
    ["ordered list", "1. item", "1. item\n2. "],
    ["task list", "- [ ] item", "- [ ] item\n- [ ] "],
    ["blockquote", "> quote", "> quote\n> "],
  ] as const)("continues a Markdown %s on Enter", (_name, source, expected) => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: source })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, view.state.doc.length));

    act(() => pressKey(textbox, "Enter"));

    expect(view.state.doc.toString()).toBe(expected);
  });

  it("opens find and replace, and one undo reverts a replace-all", () => {
    const ref = createRef<MarkdownEditorHandle>();
    render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps({ initialDocument: "alpha beta alpha" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => { expect(ref.current?.runCommand("find")).toBe(true); });
    expect(screen.getByRole("textbox", { name: "Find" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Replace" })).toBeInTheDocument();
    for (const name of ["Next", "Previous", "Select all", "Replace", "Replace all", "Close"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
    for (const name of ["Match case", "Regex", "Whole word"]) {
      expect(screen.getByRole("checkbox", { name })).toBeInTheDocument();
    }
    act(() => {
      view.dispatch({ effects: setSearchQuery.of(new SearchQuery({ search: "alpha", replace: "中文" })) });
      replaceAll(view);
    });
    expect(view.state.doc.toString()).toBe("中文 beta 中文");
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("alpha beta alpha");
  });

  it("routes native history events to the focused editor after replace-all", () => {
    const props = baseProps({ initialDocument: "alpha beta alpha" });
    const { rerender, unmount } = render(<CodeMirrorMarkdownEditor {...props} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => {
      view.focus();
      view.dispatch({ effects: setSearchQuery.of(new SearchQuery({ search: "alpha", replace: "changed" })) });
      replaceAll(view);
    });
    const send = (direction: string) => window.dispatchEvent(new CustomEvent("wenlan-native-history", { cancelable: true, detail: direction }));
    act(() => { expect(send("undo")).toBe(false); });
    expect(view.state.doc.toString()).toBe("alpha beta alpha");
    rerender(<CodeMirrorMarkdownEditor {...props} initialDocument="changed beta changed" />);
    act(() => { expect(send("redo")).toBe(false); });
    expect(view.state.doc.toString()).toBe("changed beta changed");
    const input = document.createElement("input");
    document.body.append(input);
    input.focus();
    expect(send("undo")).toBe(true);
    input.remove();
    unmount();
    expect(send("undo")).toBe(true);
  });

  it("consumes blocked or empty editor history without touching another editor", () => {
    const { rerender } = render(<><CodeMirrorMarkdownEditor {...baseProps({ sessionId: "one", ariaLabel: "First" })} /><CodeMirrorMarkdownEditor {...baseProps({ sessionId: "two", ariaLabel: "Second" })} /></>);
    const first = editorViewFromTextbox(screen.getByRole("textbox", { name: "First" }));
    const second = editorViewFromTextbox(screen.getByRole("textbox", { name: "Second" }));
    const send = () => window.dispatchEvent(new CustomEvent("wenlan-native-history", { cancelable: true, detail: "undo" }));
    act(() => { first.focus(); expect(send()).toBe(false); });
    act(() => { second.focus(); second.dispatch({ changes: { from: 0, insert: "new " }, userEvent: "input" }); });
    act(() => { expect(send()).toBe(false); });
    expect(first.state.doc.toString()).toBe("alpha\nbeta");
    expect(second.state.doc.toString()).toBe("alpha\nbeta");
    rerender(<><CodeMirrorMarkdownEditor {...baseProps({ sessionId: "one", ariaLabel: "First", disabled: true })} /><CodeMirrorMarkdownEditor {...baseProps({ sessionId: "two", ariaLabel: "Second" })} /></>);
    act(() => { first.focus(); expect(send()).toBe(false); });
    expect(first.state.doc.toString()).toBe("alpha\nbeta");
    act(() => { second.focus(); second.dispatch({ changes: { from: 0, insert: "composing " }, userEvent: "input" }); });
    fireEvent.compositionStart(second.contentDOM);
    act(() => { expect(send()).toBe(false); });
    expect(second.state.doc.toString()).toBe("composing alpha\nbeta");
    fireEvent.compositionEnd(second.contentDOM);
  });

  it("labels the find panel in the interface language", async () => {
    await act(async () => { await i18n.changeLanguage("zh-Hant"); });
    try {
      const ref = createRef<MarkdownEditorHandle>();
      render(<CodeMirrorMarkdownEditor ref={ref} {...baseProps()} />);
      act(() => { ref.current?.runCommand("find"); });
      expect(screen.getByRole("textbox", { name: "尋找" })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "全部取代" })).toBeInTheDocument();
      expect(screen.getByRole("checkbox", { name: "區分大小寫" })).toBeInTheDocument();
    } finally {
      await act(async () => { await i18n.changeLanguage("en"); });
    }
  });

  it("shows the placeholder only while the document is empty", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "", placeholder: "Start writing…" })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    expect(document.querySelector(".cm-placeholder")).toHaveTextContent("Start writing…");
    act(() => replaceDocument(view, "text"));
    expect(document.querySelector(".cm-placeholder")).toBeNull();
  });

  it("closes find on Escape before it cancels the editor", () => {
    const ref = createRef<MarkdownEditorHandle>();
    const props = baseProps();
    render(<CodeMirrorMarkdownEditor ref={ref} {...props} />);
    const textbox = screen.getByRole("textbox", { name: "Page source" });
    const view = editorViewFromTextbox(textbox);
    act(() => { ref.current?.runCommand("find"); view.focus(); pressKey(textbox, "Escape"); });
    expect(screen.queryByRole("textbox", { name: "Find" })).not.toBeInTheDocument();
    expect(props.onCancel).not.toHaveBeenCalled();
    act(() => { pressKey(textbox, "Escape"); });
    expect(props.onCancel).toHaveBeenCalledTimes(1);
  });

  it("leaves Cmd/Ctrl+K to the app's search", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "alpha" })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => { selectRange(view, 0, 5); });
    const event = pressKey(textbox, "k", { ctrlKey: true });
    expect(event.defaultPrevented).toBe(false);
    expect(view.state.doc.toString()).toBe("alpha");
  });

  it("releases its composition status when it loses focus without compositionend", () => {
    const onStatusChange = vi.fn();
    render(<CodeMirrorMarkdownEditor {...baseProps({ onStatusChange })} />);
    const textbox = screen.getByRole("textbox");
    fireEvent.compositionStart(textbox);
    expect(lastStatus(onStatusChange).compositionActive).toBe(true);
    fireEvent.blur(textbox);
    expect(lastStatus(onStatusChange).compositionActive).toBe(false);
  });

  it("nests a bullet on Tab and moves it back out on Shift+Tab, one undo step each", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "- a\n- b\n  - c" })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, 7));

    let tab!: KeyboardEvent;
    act(() => { tab = pressKey(textbox, "Tab"); });
    expect(tab.defaultPrevented).toBe(true);
    expect(view.state.doc.toString()).toBe("- a\n  - b\n    - c");

    act(() => { pressKey(textbox, "Tab", { shiftKey: true }); });
    expect(view.state.doc.toString()).toBe("- a\n- b\n  - c");
    act(() => { undo(view); });
    expect(view.state.doc.toString()).toBe("- a\n  - b\n    - c");
  });

  it("lets Tab leave the editor right after Escape, without indenting", () => {
    const props = baseProps({ initialDocument: "- a\n- b" });
    render(<CodeMirrorMarkdownEditor {...props} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, 7));
    let tab!: KeyboardEvent;
    act(() => {
      pressKey(textbox, "Escape", { keyCode: 27 } as KeyboardEventInit);
      tab = pressKey(textbox, "Tab", { keyCode: 9 } as KeyboardEventInit);
    });
    expect(tab.defaultPrevented).toBe(false);
    expect(view.state.doc.toString()).toBe("- a\n- b");
  });

  it("leaves Tab to the input method while composing", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "- a\n- b" })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, 7));
    fireEvent.compositionStart(textbox);
    const tab = pressKey(textbox, "Tab", { isComposing: true, keyCode: 229 } as KeyboardEventInit);
    expect(tab.defaultPrevented).toBe(false);
    expect(view.state.doc.toString()).toBe("- a\n- b");
  });

  it("closes brackets as they are typed and wraps a selection", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "word " })} />);
    const view = editorViewFromTextbox(screen.getByRole("textbox"));
    act(() => selectRange(view, 5));
    act(() => typeText(view, "("));
    expect(view.state.doc.toString()).toBe("word ()");
    act(() => typeText(view, "x)"));
    expect(view.state.doc.toString()).toBe("word (x)");
    act(() => selectRange(view, 0, 4));
    act(() => typeText(view, "**"));
    expect(view.state.doc.toString()).toBe("**word** (x)");
  });

  it("completes a page link from `[[` with exactly two closing brackets", () => {
    const onLinkPick = vi.fn();
    const linkNotes = [{ id: "p-roadmap", title: "Roadmap", canUseAsSource: false }];
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "see ", linkNotes, onLinkPick })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => { view.focus(); selectRange(view, 4); });
    act(() => typeText(view, "[["));
    expect(view.state.doc.toString()).toBe("see [[]]");
    act(() => typeText(view, "ro"));
    expect(textbox).toHaveAttribute("aria-activedescendant");
    act(() => { pressKey(textbox, "Enter"); });
    expect(view.state.doc.toString()).toBe("see [[Roadmap]]");
    expect(view.state.selection.main.head).toBe(view.state.doc.length);
    expect(onLinkPick).toHaveBeenCalledOnce();
  });

  it("closes the page-link menu on Tab without indenting the line", () => {
    const linkNotes = [{ id: "p-roadmap", title: "Roadmap", canUseAsSource: false }];
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "- a\n- ", linkNotes })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => { view.focus(); selectRange(view, 6); });
    act(() => typeText(view, "[["));
    expect(textbox).toHaveAttribute("aria-controls");
    act(() => { pressKey(textbox, "Tab"); });
    expect(textbox).not.toHaveAttribute("aria-controls");
    expect(view.state.doc.toString()).toBe("- a\n- [[]]");
  });

  it("removes an empty Markdown marker with markup-aware Backspace", () => {
    render(<CodeMirrorMarkdownEditor {...baseProps({ initialDocument: "- " })} />);
    const textbox = screen.getByRole("textbox");
    const view = editorViewFromTextbox(textbox);
    act(() => selectRange(view, view.state.doc.length));

    act(() => pressKey(textbox, "Backspace"));

    expect(view.state.doc.toString()).toBe("");
  });
});
