// SPDX-License-Identifier: AGPL-3.0-only
import { runInNewContext } from "node:vm";
import { describe, expect, it, vi } from "vitest";
import type { LookData } from "../../../../lib/tauri";
import { INNER_HELPER_SCRIPT } from "./lookDocument";
import { LOOK_FILES_WAIT_MS, LOOK_IMAGE_MAX_BYTES, withLookFiles, withLookImages, type LookImageReader } from "./lookImages";

const PNG = new Uint8Array([137, 80, 78, 71]);

const data = (images: { src: string; alt: string }[], html = ""): LookData => ({
  api: 1,
  page: {
    id: "pg_a", title: "A", space: "", created: "", modified: "", text: "", html,
    sections: [{ heading: "", level: 0, text: "", html, items: [], tables: [] }], links: [], images,
  },
  space: { name: "", pages: [], more: false },
  theme: { mode: "dark" },
});

const reader = (files: Record<string, Blob>): LookImageReader => ({
  locate: async (src) => (src in files ? `asset://${src}` : null),
  fetchBlob: async (url) => files[url.slice("asset://".length)],
});

describe("UX-LOOK-11 the original files a page names, inside its look", () => {
  const named = () => {
    const input = data([]);
    input.page.text = "- `/f/hall.png` Picked: calm\n- `/f/a.mp4`\n- `/f/old.png`";
    return input;
  };
  const files = {
    list: async () => [
      { card: "hall.png", path: "/f/hall.png", kind: "image" as const, state: "ok" as const, said: "Picked: calm" },
      { card: "a.mp4", path: "/f/a.mp4", kind: "video" as const, state: "changed" as const },
      { card: "old.png", path: "/f/old.png", kind: "image" as const, state: "missing" as const },
    ],
    show: async (_page: string, path: string) => path,
    fetchBlob: async () => new Blob([PNG], { type: "image/png" }),
  };

  it("hands in their names, state, words and pictures", async () => {
    const { page } = await withLookFiles(named(), true, files);
    expect(page.files).toEqual([
      { name: "hall.png", path: "/f/hall.png", kind: "image", state: "ok", said: "Picked: calm", url: "data:image/png;base64,iVBORw==" },
      { name: "a.mp4", path: "/f/a.mp4", kind: "video", state: "changed", said: "", url: "" },
      { name: "old.png", path: "/f/old.png", kind: "image", state: "missing", said: "", url: "" },
    ]);
  });

  it("gives nothing to a look that may not have them, and no picture past the limit", async () => {
    expect((await withLookFiles(named(), false, files)).page.files).toEqual([]);
    const full = named();
    full.page.images = [{ src: "a", alt: "", url: `data:image/png;base64,${"A".repeat(16 * 1024 * 1024)}` }];
    expect((await withLookFiles(full, true, files)).page.files?.[0].url).toBe("");
  });

  it("does not wait for a slow disk", async () => {
    vi.useFakeTimers();
    const never = () => new Promise<never>(() => {});
    const slowList = withLookFiles(named(), true, { ...files, list: never });
    const slowPicture = withLookFiles(named(), true, { ...files, fetchBlob: never });
    await vi.advanceTimersByTimeAsync(LOOK_FILES_WAIT_MS);
    vi.useRealTimers();
    expect((await slowList).page.files).toEqual([]);
    expect((await slowPicture).page.files?.map((file) => file.url)).toEqual(["", "", ""]);
  });

  it("asks about no file when the page names none, and shows the look when they cannot be read", async () => {
    const list = async () => { throw new Error("gone"); };
    expect((await withLookFiles(data([]), true, { ...files, list })).page.files).toEqual([]);
    expect((await withLookFiles(named(), true, { ...files, list })).page.files).toEqual([]);
  });
});

describe("UX-LOOK-8 a page's pictures inside its look", () => {
  it("hands each picture in as a data: URL, and an empty one when it cannot", async () => {
    const out = await withLookImages(
      data([
        { src: "_attachments/a.png", alt: "A" },
        { src: "missing.png", alt: "Gone" },
        { src: "notes.png", alt: "Not a picture" },
        { src: "huge.png", alt: "Too big" },
      ]),
      reader({
        "_attachments/a.png": new Blob([PNG], { type: "image/png" }),
        "notes.png": new Blob(["<script>"], { type: "text/html" }),
        "huge.png": new Blob([new Uint8Array(LOOK_IMAGE_MAX_BYTES + 1)], { type: "image/png" }),
      }),
    );
    expect(out.page.images?.map((image) => image.url)).toEqual(["data:image/png;base64,iVBORw==", "", "", ""]);
    expect(out.page.images?.[0].alt).toBe("A");
  });

  it("leaves a page without pictures as it was", async () => {
    const input = data([]);
    expect(await withLookImages(input, reader({}))).toBe(input);
  });

  it("puts each picture in its place in the page's html inside the frame", () => {
    const html = '<p><img data-wenlan-image="0" alt="A"> and <img data-wenlan-image="1" alt="B"></p>';
    const input = data([{ src: "a.png", alt: "A" }, { src: "b.png", alt: "B" }], html);
    input.page.images = [
      { src: "a.png", alt: "A", url: "data:image/png;base64,iVBORw==" },
      { src: "b.png", alt: "B", url: "javascript:alert(1)" },
    ];
    const context: Record<string, unknown> = {};
    context.window = context;
    context.parent = { postMessage: () => {} };
    context.addEventListener = () => {};
    context.document = { getElementById: () => ({ textContent: JSON.stringify(input) }), addEventListener: () => {} };
    for (const name of ["Window", "Document", "HTMLElement", "SVGElement", "EventTarget"]) context[name] = function () {};
    runInNewContext(INNER_HELPER_SCRIPT, context);
    const wenlan = context.wenlan as LookData;
    const expected = '<p><img src="data:image/png;base64,iVBORw==" data-wenlan-image="0" alt="A"> and <img data-wenlan-image="1" alt="B"></p>';
    expect(wenlan.page.html).toBe(expected);
    expect(wenlan.page.sections[0].html).toBe(expected);
  });
});
