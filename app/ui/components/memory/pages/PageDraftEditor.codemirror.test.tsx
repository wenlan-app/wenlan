// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { createPageDraft, getPage, publishPageDraft, updatePageDraft, type Page } from "../../../lib/tauri";
import {
  editorViewFromTextbox,
  installCodeMirrorDomPolyfills,
  pressKey,
  replaceDocument,
} from "../editor/editorTestUtils";
import { takePageHandover } from "../editor/pageHandover";
import { PageDraftEditor, type PageDraftEditorHandle } from "./PageDraftEditor";

vi.mock("../../../lib/tauri", () => ({
  createPageDraft: vi.fn(),
  discardPageDraft: vi.fn(),
  getPage: vi.fn(),
  publishPageDraft: vi.fn(),
  renamePage: vi.fn(),
  updatePage: vi.fn(),
  updatePageDraft: vi.fn(),
}));
vi.mock("../editor/useEditorLinkNotes", () => ({ useEditorLinkNotes: () => [] }));

beforeAll(() => installCodeMirrorDomPolyfills());

beforeEach(() => {
  vi.mocked(createPageDraft).mockReset().mockImplementation(async (input) => ({
    id: input.clientDraftId, title: input.title, content: input.content, space: input.space,
    version: 1, status: "draft", creation_kind: "authored",
  }) as Page);
  vi.mocked(publishPageDraft).mockReset().mockImplementation(async (input) => ({
    id: input.id, title: "", content: "", version: 2, status: "active", creation_kind: "authored",
  }) as Page);
});
afterEach(() => vi.useRealTimers());

async function renderEditor(folderPath?: string) {
  const ref = createRef<PageDraftEditorHandle>();
  const onBack = vi.fn();
  const onPublished = vi.fn();
  const client = new QueryClient();
  render(
    <QueryClientProvider client={client}>
      <PageDraftEditor ref={ref} space={null} folderPath={folderPath} onBack={onBack} onOpenExisting={vi.fn()} onPublished={onPublished} />
    </QueryClientProvider>,
  );
  // The first CodeMirror mount in a cold worker can take over a second when
  // the whole suite shares the CPU.
  const body = await screen.findByRole("textbox", { name: "Content" }, { timeout: 5_000 });
  return { ref, onBack, onPublished, client, body, view: editorViewFromTextbox(body) };
}

it("writes the body in CodeMirror with the placeholder and autosaves it", async () => {
  const { body, view } = await renderEditor();
  expect(body).toHaveClass("cm-content");
  expect(body.closest(".page-draft-content")).not.toBeNull();
  expect(document.querySelector(".page-draft-content .cm-placeholder")).toHaveTextContent("Start writing…");

  act(() => replaceDocument(view, "First **paragraph**."));
  await waitFor(() => expect(createPageDraft).toHaveBeenCalledWith(
    expect.objectContaining({ content: "First **paragraph**." }),
  ));
});

it("moves from the title to the text on Enter, but not while a word is composed", async () => {
  const { body } = await renderEditor();
  const title = screen.getByRole("textbox", { name: "Title" });
  title.focus();
  fireEvent.compositionStart(title);
  fireEvent.keyDown(title, { key: "Enter", isComposing: true });
  expect(title).toHaveFocus();
  fireEvent.compositionEnd(title);
  fireEvent.keyDown(title, { key: "Enter" });
  expect(body).toHaveFocus();
});

it("saves a body change made in the same task as the flush, before React renders it", async () => {
  const { ref, view } = await renderEditor();
  await act(async () => {
    replaceDocument(view, "The last keystroke before the tab switch.");
    expect(await ref.current!.flush()).toBe(true);
  });
  expect(createPageDraft).toHaveBeenCalledWith(
    expect.objectContaining({ content: "The last keystroke before the tab switch." }),
  );
  expect(publishPageDraft).toHaveBeenCalledTimes(1);
});

it("holds autosave and finalize while the body composes, and releases on blur", async () => {
  const { ref, body, view } = await renderEditor();
  vi.useFakeTimers();
  fireEvent.compositionStart(body);
  act(() => replaceDocument(view, "ㄓㄨㄥ"));
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1000);
    expect(await ref.current!.flush()).toBe(false);
  });
  expect(createPageDraft).not.toHaveBeenCalled();

  // No compositionend: focus loss commits the preedit as typed text.
  act(() => replaceDocument(view, "中文內容"));
  fireEvent.blur(body);
  await act(async () => { expect(await ref.current!.flush()).toBe(true); });
  expect(createPageDraft).toHaveBeenCalledWith(expect.objectContaining({ content: "中文內容" }));
});

it("opens find with Ctrl/Cmd+F, and Escape closes it before it leaves the draft", async () => {
  const { body, onBack } = await renderEditor();
  pressKey(body, "f", { ctrlKey: true, metaKey: navigator.platform.includes("Mac") });
  const find = await screen.findByRole("textbox", { name: "Find" });
  expect(screen.getByRole("textbox", { name: "Replace" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Replace all" })).toBeInTheDocument();

  // Escape in the find field closes the panel only.
  act(() => { pressKey(find, "Escape"); });
  expect(screen.queryByRole("textbox", { name: "Find" })).not.toBeInTheDocument();
  expect(onBack).not.toHaveBeenCalled();

  // Escape in the body with the panel open also closes the panel first.
  pressKey(body, "f", { ctrlKey: true, metaKey: navigator.platform.includes("Mac") });
  await screen.findByRole("textbox", { name: "Find" });
  act(() => { pressKey(body, "Escape"); });
  expect(screen.queryByRole("textbox", { name: "Find" })).not.toBeInTheDocument();
  expect(onBack).not.toHaveBeenCalled();

  // The next Escape leaves the (empty) draft.
  await act(async () => { pressKey(body, "Escape"); });
  await waitFor(() => expect(onBack).toHaveBeenCalledTimes(1));
});

it("says on a new rule that its text is what AI tools get", async () => {
  await renderEditor("Rules");
  expect(document.querySelector(".page-draft-content .cm-placeholder"))
    .toHaveTextContent("Write each rule as a list item, like “- Use pnpm, not npm”. Your AI tools get each one.");
});

/** Lets the save, and then the pause after it, go by. */
const pause = async () => {
  for (let i = 0; i < 4; i++) await act(async () => { await vi.advanceTimersByTimeAsync(1600); });
};
const typeTitle = (title: string) => fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: title } });

it("makes a named page with text an ordinary page in a pause, with the caret and undo steps", async () => {
  const { body, client, onPublished, view } = await renderEditor();
  client.setQueryData(["pages", "active"], []);
  vi.useFakeTimers();
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  act(() => view.dispatch({ selection: { anchor: 3 } }));
  await pause();

  expect(publishPageDraft).toHaveBeenCalledTimes(1);
  const { id } = vi.mocked(publishPageDraft).mock.calls[0][0];
  expect(onPublished).toHaveBeenCalledWith(id, undefined, true);
  // It never leaves the sidebar while the lists are read again.
  expect(client.getQueryData<Page[]>(["pages", "active"])?.map((page) => page.id)).toEqual([id]);
  const handover = takePageHandover(id);
  expect(handover).toMatchObject({ document: "Sow peas", focused: true, editor: { selection: { anchor: 3, head: 3 } } });
  expect(handover?.editor?.history).toMatchObject({ done: expect.arrayContaining([expect.anything()]) });
  expect(handover?.base).toBeUndefined();
  expect(takePageHandover(id)).toBeNull();
});

it("stays a page being started without a name, without text, or while the name is typed", async () => {
  const { body, view } = await renderEditor();
  vi.useFakeTimers();
  act(() => replaceDocument(view, "No name yet"));
  await pause();
  typeTitle("Half a na");
  screen.getByRole("textbox", { name: "Title" }).focus();
  await pause();
  expect(publishPageDraft).not.toHaveBeenCalled();

  body.focus();
  act(() => replaceDocument(view, ""));
  await pause();
  expect(publishPageDraft).not.toHaveBeenCalled();
});

it("waits while the find panel is open", async () => {
  const { body, view } = await renderEditor();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  typeTitle("Garden plan");
  act(() => replaceDocument(view, "Sow peas"));
  pressKey(body, "f", { ctrlKey: true, metaKey: navigator.platform.includes("Mac") });
  const find = await screen.findByRole("textbox", { name: "Find" });
  await pause();
  expect(publishPageDraft).not.toHaveBeenCalled();
  act(() => { pressKey(find, "Escape"); });
  await pause();
  expect(publishPageDraft).toHaveBeenCalledTimes(1);
});

it("goes on in the ordinary page when another window made it one", async () => {
  const { body, onPublished, view } = await renderEditor();
  vi.useFakeTimers();
  act(() => replaceDocument(view, "Sow peas"));
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  const id = vi.mocked(createPageDraft).mock.calls[0][0].clientDraftId!;
  vi.mocked(updatePageDraft).mockRejectedValue(new Error("not a draft"));
  vi.mocked(getPage).mockResolvedValue({
    id, title: "Garden plan", content: "Sow peas\n\nWater them", version: 4, status: "active", creation_kind: "authored",
  } as Page);
  body.focus();
  act(() => replaceDocument(view, "Sow peas and beans"));
  await act(async () => { await vi.advanceTimersByTimeAsync(1500); });

  expect(onPublished).toHaveBeenCalledWith(id, undefined, true);
  expect(takePageHandover(id)).toMatchObject({
    document: "Sow peas and beans", base: { version: 1, content: "Sow peas" }, focused: true,
  });
});
