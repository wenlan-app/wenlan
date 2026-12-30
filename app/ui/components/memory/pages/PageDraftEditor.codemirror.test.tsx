// SPDX-License-Identifier: AGPL-3.0-only
import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createRef, useState } from "react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { createPageDraft, getPage, listShares, publishPageDraft, renamePage, updatePage, updatePageDraft, type Page } from "../../../lib/tauri";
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
  listShares: vi.fn(),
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
  vi.mocked(listShares).mockReset().mockResolvedValue([]);
  vi.mocked(getPage).mockReset();
  vi.mocked(renamePage).mockReset();
  vi.mocked(updatePage).mockReset().mockResolvedValue({ outcome: "saved" });
  vi.mocked(updatePageDraft).mockReset().mockImplementation(async (input) => ({
    id: input.id, title: input.title, content: input.content, space: input.space,
    version: input.expectedVersion + 1, status: "draft", creation_kind: "authored",
  }) as Page);
  vi.mocked(publishPageDraft).mockReset().mockImplementation(async (input) => ({
    id: input.id, title: "", content: "", version: 2, status: "active", creation_kind: "authored",
  }) as Page);
});
afterEach(() => { vi.useRealTimers(); onlineManager.setOnline(true); });

async function renderEditor(space: string | null = null, folderPath?: string) {
  const ref = createRef<PageDraftEditorHandle>();
  const onBack = vi.fn();
  const onPublished = vi.fn();
  const client = new QueryClient();
  let swap = () => {};
  const Screen = () => {
    const [gone, setGone] = useState(false);
    swap = () => setGone(true);
    return gone ? null : <PageDraftEditor ref={ref} space={space} folderPath={folderPath} onBack={onBack} onOpenExisting={vi.fn()} onPublished={onPublished} />;
  };
  render(<QueryClientProvider client={client}><Screen /></QueryClientProvider>);
  // The first CodeMirror mount in a cold worker can take over a second when
  // the whole suite shares the CPU.
  const body = await screen.findByRole("textbox", { name: "Content" }, { timeout: 5_000 });
  return { ref, onBack, onPublished, client, body, swap: () => swap(), view: editorViewFromTextbox(body) };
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
  await renderEditor(null, "Rules");
  expect(document.querySelector(".page-draft-content .cm-placeholder"))
    .toHaveTextContent("Write each rule as a list item, like “- Use pnpm, not npm”. Your AI tools get each one.");
});

/** Lets the save, and then the pause after it, go by. */
const pause = async () => {
  for (let i = 0; i < 4; i++) await act(async () => { await vi.advanceTimersByTimeAsync(1600); });
};
const typeTitle = (title: string) => fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: title } });

it("UX-SAVE-5 makes a named page with text an ordinary page in a pause, with the caret and undo steps", async () => {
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
  expect(handover?.base?.version).toBe(2);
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
  body.focus();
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

/** A new page about to become an ordinary one, with the publish call held open. */
async function publishing() {
  const editor = await renderEditor();
  let done!: (page: Page) => void;
  vi.mocked(publishPageDraft).mockImplementation(() => new Promise((resolve) => { done = resolve; }));
  vi.useFakeTimers();
  typeTitle("Garden plan");
  editor.body.focus();
  act(() => replaceDocument(editor.view, "Sow peas"));
  await pause();
  expect(publishPageDraft).toHaveBeenCalledTimes(1);
  const { id } = vi.mocked(publishPageDraft).mock.calls[0][0];
  const page = { id, title: "Garden plan", content: "Sow peas", version: 2, status: "active", creation_kind: "authored" } as Page;
  return { ...editor, id, page, publish: () => act(async () => { done(page); await vi.advanceTimersByTimeAsync(1); }) };
}

it("still saves words typed while the page becomes an ordinary page, and hands them over", async () => {
  const { id, onPublished, publish, view } = await publishing();
  act(() => replaceDocument(view, "Sow peas and beans"));
  await pause();
  expect(updatePageDraft).toHaveBeenCalledWith(expect.objectContaining({ content: "Sow peas and beans" }));
  await publish();
  expect(onPublished).toHaveBeenCalledWith(id, undefined, true);
  expect(takePageHandover(id)).toMatchObject({ document: "Sow peas and beans", base: { version: 2, content: "Sow peas" } });
});

it("lets a word being composed finish before the ordinary page opens", async () => {
  const { body, id, onPublished, publish, view } = await publishing();
  fireEvent.compositionStart(body);
  act(() => replaceDocument(view, "Sow peas ㄓㄨㄥ"));
  await publish();
  await pause();
  expect(onPublished).not.toHaveBeenCalled();
  act(() => replaceDocument(view, "Sow peas 中"));
  fireEvent.blur(body);
  await pause();
  expect(onPublished).toHaveBeenCalledTimes(1);
  expect(takePageHandover(id)).toMatchObject({ document: "Sow peas 中" });
});

it("saves the last words and a new name when the person leaves meanwhile", async () => {
  const { id, onPublished, page, publish, ref, view } = await publishing();
  act(() => replaceDocument(view, "Sow peas and beans"));
  typeTitle("Garden plan 2027");
  vi.mocked(renamePage).mockResolvedValue({ id, title: "Garden plan 2027", version: 3 });
  vi.mocked(getPage).mockResolvedValue({ ...page, title: "Garden plan 2027", version: 3 });
  let left: Promise<boolean>;
  act(() => { left = ref.current!.flush(); });
  await publish();
  await act(async () => { expect(await left).toBe(true); });
  expect(renamePage).toHaveBeenCalledWith(id, "Garden plan 2027", 2);
  expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({ content: "Sow peas and beans", expectedVersion: 3 }));
  expect(onPublished).not.toHaveBeenCalled();
});

it("opens the ordinary page when it changed elsewhere while the person was leaving", async () => {
  const { id, onPublished, publish, ref, view } = await publishing();
  act(() => replaceDocument(view, "Sow peas and beans"));
  vi.mocked(updatePage).mockResolvedValue({ outcome: "conflict", message: "changed" });
  let left: Promise<boolean>;
  act(() => { left = ref.current!.flush(); });
  await publish();
  await act(async () => { expect(await left).toBe(false); });
  expect(onPublished).toHaveBeenCalledWith(id, undefined, true);
  expect(takePageHandover(id)).toMatchObject({ document: "Sow peas and beans", base: { version: 2, content: "Sow peas" } });
});

it("tries a refused page again only after more is typed", async () => {
  const { body, view } = await renderEditor();
  vi.mocked(publishPageDraft).mockRejectedValue(Object.assign(new Error("no"), { code: "invalid_page_draft" }));
  vi.useFakeTimers();
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  await pause();
  expect(publishPageDraft).toHaveBeenCalledTimes(1);
  act(() => replaceDocument(view, "Sow peas and beans"));
  await pause();
  expect(publishPageDraft).toHaveBeenCalledTimes(2);
});

it("keeps a page in a shared Space to the person until they leave it", async () => {
  vi.mocked(listShares).mockResolvedValue([{ kind: "space", target: "Team" }] as never);
  const { body, view } = await renderEditor("Team");
  vi.useFakeTimers();
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  await pause();
  expect(createPageDraft).toHaveBeenCalled();
  expect(publishPageDraft).not.toHaveBeenCalled();
});

it("never saves over what another window wrote when leaving right after it", async () => {
  const { body, onPublished, ref, view } = await renderEditor();
  vi.useFakeTimers();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  const id = vi.mocked(createPageDraft).mock.calls[0][0].clientDraftId!;
  vi.mocked(updatePageDraft).mockRejectedValue(new Error("not a draft"));
  vi.mocked(getPage).mockResolvedValue({
    id, title: "Garden plan", content: "Sow peas\n\nTen more lines", version: 4, status: "active", creation_kind: "authored",
  } as Page);
  vi.mocked(updatePage).mockResolvedValue({ outcome: "conflict", message: "changed" });
  act(() => replaceDocument(view, "Sow peas and beans"));
  screen.getByRole("textbox", { name: "Title" }).focus();
  await pause();
  expect(onPublished).not.toHaveBeenCalled();
  await act(async () => { expect(await ref.current!.flush()).toBe(false); });
  // Version 1 is what the words here began from, not the page as it is now.
  expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({ content: "Sow peas and beans", expectedVersion: 1 }));
  body.focus();
  await pause();
  expect(takePageHandover(id)).toMatchObject({ document: "Sow peas and beans", base: { version: 1, content: "Sow peas" } });
});

it("opens the ordinary page once a refused name is corrected", async () => {
  const { body, id, onPublished, page, publish } = await publishing();
  vi.mocked(renamePage).mockRejectedValueOnce(new Error("active page title already exists"))
    .mockResolvedValue({ id, title: "Garden plan 2027", version: 3 });
  vi.mocked(getPage).mockResolvedValue({ ...page, title: "Garden plan 2027", version: 3 });
  typeTitle("Taken");
  await publish();
  await pause();
  expect(onPublished).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Rename page" })).toBeVisible();
  typeTitle("Garden plan 2027");
  body.focus();
  await pause();
  expect(onPublished).toHaveBeenCalledTimes(1);
  expect(takePageHandover(id)).toMatchObject({ base: { version: 3 } });
});

it("still opens the ordinary page when the tab was put away in the middle of a word", async () => {
  const { body, id, onPublished, page, publish, view } = await publishing();
  vi.mocked(getPage).mockResolvedValue({ ...page, content: "Sow peas ㄓ", version: 3 });
  fireEvent.compositionStart(body);
  act(() => replaceDocument(view, "Sow peas ㄓ"));
  await publish();
  const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  fireEvent(document, new Event("visibilitychange"));
  await pause();
  expect(updatePage).toHaveBeenCalledTimes(1);
  hidden.mockRestore();
  act(() => replaceDocument(view, "Sow peas 中 and more"));
  fireEvent.blur(body);
  await pause();
  expect(onPublished).toHaveBeenCalledTimes(1);
  expect(takePageHandover(id)).toMatchObject({ document: "Sow peas 中 and more", base: { version: 3 } });
});

it("does not give AI tools a half-written rule", async () => {
  const { body, view } = await renderEditor(null, "Rules");
  vi.useFakeTimers();
  typeTitle("Writing");
  body.focus();
  act(() => replaceDocument(view, "- Never use"));
  await pause();
  await pause();
  expect(createPageDraft).toHaveBeenCalled();
  expect(publishPageDraft).not.toHaveBeenCalled();
});

it("UX-SAVE-5 saves words typed while the last save was on its way, and then leaves", async () => {
  const { page, publish, ref, view } = await publishing();
  act(() => replaceDocument(view, "Sow peas!"));
  let first!: () => void;
  vi.mocked(updatePage).mockImplementationOnce(() => new Promise((resolve) => { first = () => resolve({ outcome: "saved" }); }));
  vi.mocked(getPage).mockResolvedValueOnce({ ...page, content: "Sow peas!", version: 3 })
    .mockResolvedValue({ ...page, content: "Sow peas!!", version: 4 });
  let left: Promise<boolean>;
  act(() => { left = ref.current!.flush(); });
  await publish();
  act(() => replaceDocument(view, "Sow peas!!"));
  await act(async () => { first(); expect(await left).toBe(true); });
  expect(vi.mocked(updatePage).mock.calls.map(([save]) => [save.content, save.expectedVersion]))
    .toEqual([["Sow peas!", 2], ["Sow peas!!", 3]]);
});

it("UX-SAVE-5 keeps a name typed on while the last name was being saved", async () => {
  const { body, id, onPublished, page, publish } = await publishing();
  let first!: () => void;
  vi.mocked(renamePage).mockImplementationOnce((_id, title) => new Promise((resolve) => { first = () => resolve({ id, title, version: 3 }); }))
    .mockImplementation(async (_id, title) => ({ id, title, version: 4 }));
  vi.mocked(getPage).mockResolvedValueOnce({ ...page, title: "Plan", version: 3 }).mockResolvedValue({ ...page, title: "Plan 2027", version: 4 });
  typeTitle("Plan");
  await publish();
  act(() => screen.getByRole("textbox", { name: "Title" }).focus());
  typeTitle("Plan 2027");
  await act(async () => { first(); await vi.advanceTimersByTimeAsync(1); });
  await pause();
  expect(onPublished).not.toHaveBeenCalled();
  act(() => body.focus());
  await pause();
  expect(renamePage).toHaveBeenLastCalledWith(id, "Plan 2027", 3);
  expect(onPublished).toHaveBeenCalledTimes(1);
});

it("UX-SAVE-5 never takes another window's later version for its own save", async () => {
  const { page, publish, ref, view } = await publishing();
  act(() => replaceDocument(view, "Sow peas and beans"));
  vi.mocked(getPage).mockResolvedValue({ ...page, content: "Theirs", version: 7 });
  const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  await publish();
  await act(async () => { expect(await ref.current!.flush()).toBe(true); });
  hidden.mockRestore();
  vi.mocked(updatePage).mockResolvedValue({ outcome: "conflict", message: "changed" });
  act(() => replaceDocument(view, "Sow peas and beans too"));
  await act(async () => { await ref.current!.flush(); });
  expect(updatePage).toHaveBeenLastCalledWith(expect.objectContaining({ expectedVersion: 3 }));
});

it("UX-SAVE-5 asks again whether the Space is shared just before the page becomes an ordinary one", async () => {
  vi.mocked(listShares).mockResolvedValueOnce([]).mockResolvedValue([{ kind: "space", target: "Garden" }] as never);
  const { body, view } = await renderEditor("Garden");
  vi.useFakeTimers();
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
  await pause();
  expect(createPageDraft).toHaveBeenCalled();
  expect(publishPageDraft).not.toHaveBeenCalled();
});

it("UX-SAVE-5 never goes by its own answer about sharing when a newer one came meanwhile", async () => {
  const garden = [{ kind: "space", target: "Garden" }] as never;
  const { body, client, view } = await renderEditor("Garden");
  vi.useFakeTimers();
  let own!: (answer: never) => void;
  vi.mocked(listShares).mockImplementationOnce(() => new Promise((resolve) => { own = resolve; })).mockResolvedValue(garden);
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  act(() => { client.setQueryData(["shares"], garden); });
  await act(async () => { own([] as never); await vi.advanceTimersByTimeAsync(10); });
  expect(client.getQueryData(["shares"])).toEqual(garden);
  expect(publishPageDraft).not.toHaveBeenCalled();
});

it("UX-SAVE-5 shows the ordinary page in the same step as it takes the text over", async () => {
  const { body, onPublished, swap, view } = await renderEditor();
  vi.useFakeTimers();
  let still: boolean | null = null;
  onPublished.mockImplementation(() => {
    swap();
    // Runs before any key can arrive.
    queueMicrotask(() => { still = body.isConnected; });
  });
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  expect(still).toBe(false);
});

it("UX-SAVE-5 still leaves while the browser says it is offline", async () => {
  const { body, ref, view } = await renderEditor();
  vi.useFakeTimers();
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  onlineManager.setOnline(false);
  await pause();
  let left: Promise<boolean>;
  act(() => { left = ref.current!.flush(); });
  await act(async () => { expect(await left).toBe(true); });
  expect(publishPageDraft).toHaveBeenCalledTimes(1);
});

it("UX-SAVE-5 tries again by itself when Wenlan was away in the pause", async () => {
  const { body, onPublished, view } = await renderEditor();
  vi.useFakeTimers();
  vi.mocked(listShares).mockRejectedValueOnce(new Error("Failed to fetch"));
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  expect(publishPageDraft).not.toHaveBeenCalled();
  await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
  expect(publishPageDraft).toHaveBeenCalledTimes(1);
  expect(onPublished).toHaveBeenCalledTimes(1);
});

it.each(["a word is being composed", "the page was deleted"])("UX-SAVE-5 leaves the page as it is when %s while Wenlan is asked", async (what) => {
  const { body, swap, view } = await renderEditor();
  let answer!: (shares: never[]) => void;
  vi.useFakeTimers();
  vi.mocked(listShares).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
  typeTitle("Garden plan");
  body.focus();
  act(() => replaceDocument(view, "Sow peas"));
  await pause();
  if (what === "the page was deleted") act(swap);
  else fireEvent.compositionStart(body);
  await act(async () => { answer([]); await vi.advanceTimersByTimeAsync(0); });
  expect(publishPageDraft).not.toHaveBeenCalled();
});
