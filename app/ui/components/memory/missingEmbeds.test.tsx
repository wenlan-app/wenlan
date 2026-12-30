// SPDX-License-Identifier: AGPL-3.0-only
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";

const resolvePageEmbed = vi.hoisted(() => vi.fn());
vi.mock("../../lib/tauri", async (original) => ({ ...await original<object>(), resolvePageEmbed }));

import { resetAttachmentsDirForTest, resetMediaEmbedsForTest } from "../../lib/pageAttachments";
import ContentRenderer from "./ContentRenderer";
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
