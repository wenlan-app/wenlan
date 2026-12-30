// SPDX-License-Identifier: AGPL-3.0-only
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";

const resolvePageEmbed = vi.hoisted(() => vi.fn());
vi.mock("../../lib/tauri", async (original) => ({ ...await original<object>(), resolvePageEmbed }));

import { resetAttachmentsDirForTest, resetMediaEmbedsForTest } from "../../lib/pageAttachments";
import ContentRenderer, { EmbedPageContext } from "./ContentRenderer";
import { installCodeMirrorDomPolyfills } from "./editor/editorTestUtils";
import { writingPresentation } from "./editor/writingPresentation";

const PAGE = "We walked.\n\n![[img/bay.png]]\n\nThen home.";
const LINE = "bay can't be shown on this computer";

beforeAll(() => installCodeMirrorDomPolyfills());
beforeEach(() => resetAttachmentsDirForTest("/pages/_attachments"));
afterEach(() => { cleanup(); resetAttachmentsDirForTest(null); resetMediaEmbedsForTest(); resolvePageEmbed.mockReset(); });

const write = () => {
  const view = new EditorView({
    doc: PAGE, parent: document.body,
    extensions: [markdown({ base: markdownLanguage }), writingPresentation()],
  });
  return { container: view.dom, close: () => view.destroy() };
};
const read = () => {
  const { container, unmount } = render(<ContentRenderer content={PAGE} variant="detail" preserveMarkdown />);
  return { container, close: unmount };
};

it.each([["while writing", write], ["while reading", read]])(
  "UX-VIEW-10: names an embedded picture found in no folder %s, and shows it once it is there", async (_, open) => {
    resolvePageEmbed.mockResolvedValue(null);
    const before = open();
    await waitFor(() => expect(before.container.querySelector(".page-attachment-unshown")?.textContent).toBe(LINE));
    expect(before.container.textContent).not.toContain("![[");
    expect(resolvePageEmbed).toHaveBeenCalledTimes(1);
    before.close();

    resolvePageEmbed.mockResolvedValue("/pages/img/bay.png");
    const after = open();
    await waitFor(() => expect(after.container.querySelector("img[alt]")?.getAttribute("src")).toBe("asset://localhost//pages/img/bay.png"));
    expect(after.container.querySelector(".page-attachment-unshown")).toBeNull();
    after.close();
  });

it("UX-VIEW-10: names an embedded picture that did not load while reading", async () => {
  resolvePageEmbed.mockResolvedValue("/pages/img/bay.png");
  const { container } = read();
  await waitFor(() => expect(container.querySelector("img[alt]")).not.toBeNull());
  fireEvent.error(container.querySelector("img[alt]")!);
  expect(container.querySelector(".page-attachment-unshown")?.textContent).toBe(LINE);
});

it("UX-VIEW-10: opening another page does not look for this page's missing pictures again", async () => {
  resolvePageEmbed.mockResolvedValue(null);
  const show = (id: string) => render(<EmbedPageContext.Provider value={id}><ContentRenderer content={PAGE} variant="detail" preserveMarkdown /></EmbedPageContext.Provider>);
  const first = show("one");
  await waitFor(() => expect(first.container.querySelector(".page-attachment-unshown")).not.toBeNull());
  const second = show("two");
  await waitFor(() => expect(second.container.querySelector(".page-attachment-unshown")).not.toBeNull());
  expect(resolvePageEmbed.mock.calls.map(([, id]) => id)).toEqual(["one", "two"]);
});

it.each([["while writing", write], ["while reading", read]])(
  "UX-VIEW-10: finds an embedded picture that was moved to another folder %s, when the page is opened again", async (_, open) => {
    resolvePageEmbed.mockResolvedValue("/pages/img/bay.png");
    const before = open();
    await waitFor(() => expect(before.container.querySelector("img[alt]")).not.toBeNull());
    fireEvent.error(before.container.querySelector("img[alt]")!);
    await waitFor(() => expect(before.container.querySelector(".page-attachment-unshown")?.textContent).toBe(LINE));
    before.close();

    resolvePageEmbed.mockResolvedValue("/pages/2026/bay.png");
    const after = open();
    await waitFor(() => expect(after.container.querySelector("img[alt]")?.getAttribute("src")).toBe("asset://localhost//pages/2026/bay.png"));
    after.close();
  });
