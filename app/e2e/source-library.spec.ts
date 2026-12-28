// SPDX-License-Identifier: AGPL-3.0-only
import { test, expect, type Page } from "@playwright/test";
import { installTauriMock, collectBrowserErrors } from "./tauriMock";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";
import type { IndexedFileInfo } from "../ui/lib/tauri";
import { openSourceLibrary, sourceLibraryLabels, openPrimaryDestination } from "./helpers/primaryNavigation";
import { openWikiNote } from "./helpers/wikiWorkspace";

async function capture(page: Page, filename: string) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await Promise.all(document.getAnimations()
      .filter(animation => Number.isFinite(animation.effect?.getComputedTiming().endTime))
      .map(animation => animation.finished.catch(() => undefined)));
  });
  await page.screenshot({ path: test.info().outputPath(filename) });
}

const examples: IndexedFileInfo[] = [
  { source: "file", source_id: "guide.pdf", title: "閱讀與研究指南.pdf", chunk_count: 1, last_modified: 1 },
  { source: "memory", source_agent: "folder", source_id: "notes::/fixture/notes/reading.md", title: "閱讀筆記.md", chunk_count: 1, last_modified: 1 },
  { source: "webpage", source_id: "https://example.org/article", url: "https://example.org/article", title: "知識如何累積", chunk_count: 1, last_modified: 1 },
  { source: "memory", source_agent: "codex", source_id: "agent-preference", title: "PRIVATE AGENT PREFERENCE", chunk_count: 1, last_modified: 1 },
];
async function setup(page: Page, empty = false, dark = false) {
  const errors = collectBrowserErrors(page);
  const fixture = createSpacesNavigationFixture();
  const history = fixture.pages.find(item => item.id === "page-history")!;
  history.content = "# History semantics\n\n" + Array.from({ length: 70 }, (_, i) => `Paragraph ${i}: A longer page for returning to the same reading position.\n\n`).join("");
  await installTauriMock(page, { fixture, locale: "zh-Hant", rawActions: [], localStorage: { "wenlan-theme": dark ? "dark" : "light" } });
  let files = empty ? [] : [...examples];
  const documents = new Map(examples.map(f => [f.source_id, `這是 ${f.title} 的已保存內容。`]));
  documents.set("guide.pdf", `${documents.get("guide.pdf")}\n\n![Reference diagram](https://tracker.invalid/pixel)`);
  const writes: unknown[] = [];
  const opens: unknown[] = [];
  const annotations = new Map<string, { notes: string; page_ids: string[]; version: number }>();
  const nativeDialogCalls: unknown[] = [];
  let unavailable = false;
  let concurrentCreate = false;
  let dialogPick: unknown = null;
  let uploadResult = { added: [] as string[], already: [] as string[], skipped: [] as { name: string; reason: string }[], chatExports: [] as string[], paths: [] as string[] };
  const uploads: string[][] = [];
  const deleted: string[] = [];
  const added: unknown[] = [];
  const pages = new Map<string, { title: string; content: string; sign_in?: boolean }>();
  await page.exposeBinding("__sourceFixtureInvoke", async (_source, command: string, args: Record<string, unknown> = {}) => {
    if (command === "list_registered_sources") return [];
    if (command === "list_indexed_files") {
      if (unavailable) throw new Error("Fixture unavailable");
      return files;
    }
    if (command === "get_chunks") return [{ id: "fixture-chunk", content: documents.get(String(args.sourceId)) ?? "", chunk_index: 0, chunk_type: null, language: null }];
    if (command === "get_source_annotation") {
      const sourceId = String(args.sourceId);
      const annotation = annotations.get(sourceId) ?? { notes: "", page_ids: [], version: 0 };
      return { source: "webpage", source_id: sourceId, ...annotation, updated_at: 1, pages: [] };
    }
    if (command === "update_source_annotation") {
      const req = args.req as { source_id: string; notes?: string; page_ids?: string[]; expected_version: number };
      const previous = annotations.get(req.source_id) ?? { notes: "", page_ids: [], version: 0 };
      const next = { notes: req.notes ?? previous.notes, page_ids: req.page_ids ?? previous.page_ids, version: req.expected_version + 1 };
      annotations.set(req.source_id, next);
      return { source: "webpage", source_id: req.source_id, ...next, updated_at: 2, pages: [] };
    }
    if (command === "plugin:dialog|open") { nativeDialogCalls.push(args); return dialogPick; }
    if (command === "fetch_webpage") {
      const fetched = pages.get(String(args.url));
      if (!fetched) throw new Error("Could not read this page");
      return { url: args.url, ...fetched };
    }
    if (command === "delete_file_chunks") {
      files = files.filter(file => !(file.source === args.source && file.source_id === args.sourceId));
      return null;
    }
    if (command === "check_folder") return { exists: true, is_dir: true, readable: true, path: args.path };
    if (command === "add_source") { added.push(args); return { id: "followed", source_type: args.sourceType, path: args.path, status: "active", file_count: 0, memory_count: 0 }; }
    if (command === "sync_registered_source") return { files_found: 1, ingested: 1, skipped: 0, errors: 0 };
    if (command === "list_zotero_collections") throw new Error("Zotero is not running");
    if (command === "uploads_folder") return "/Users/me/.wenlan/sources";
    if (command === "upload_source_files") {
      uploads.push(args.paths as string[]);
      files = [...files, ...uploadResult.added.map((name, i) => ({ source: "directory", source_id: `uploads::sources/${name}`, title: name, chunk_count: 1, last_modified: 1_794_500_000 + i * 60 }))];
      for (const name of uploadResult.added) documents.set(`uploads::sources/${name}`, `這是 ${name} 的已保存內容。`);
      return uploadResult;
    }
    if (command === "delete_uploaded_file") {
      deleted.push(String(args.path));
      files = files.filter(file => file.source_id !== `uploads::${String(args.path)}`);
      return null;
    }
    if (command === "ingest_webpage") {
      const req = args.req as { url: string; title: string; content: string; create_only?: boolean };
      if (req.create_only && concurrentCreate) {
        concurrentCreate = false;
        files.push({ source: "webpage", source_id: req.url, url: req.url, title: "另一個工具剛保存的摘錄", chunk_count: 1, last_modified: 3 });
        documents.set(req.url, "另一個工具剛保存的內容。");
      }
      if (req.create_only && files.some(file => file.source === "webpage" && file.source_id === req.url)) {
        throw new Error("WEBPAGE_ALREADY_EXISTS");
      }
      writes.push(req);
      files = [...files.filter(file => !(file.source === "webpage" && file.source_id === req.url)), { source: "webpage", source_id: req.url, url: req.url, title: req.title, chunk_count: 1, last_modified: 2 }];
      documents.set(req.url, req.content);
      return { chunks_created: 1, document_id: req.url };
    }
    if (command === "open_search_result") { opens.push(args); return null; }
    throw new Error(`Unexpected source fixture command: ${command}`);
  });
  await page.goto("/");
  await page.evaluate(() => {
    const bridge = window.__TAURI_INTERNALS__!;
    const original = bridge.invoke;
    bridge.invoke = (command, args) => {
      if (["list_registered_sources", "list_indexed_files", "get_chunks", "get_source_annotation", "update_source_annotation", "ingest_webpage", "fetch_webpage", "delete_file_chunks", "check_folder", "add_source", "sync_registered_source", "list_zotero_collections", "open_search_result", "plugin:dialog|open", "uploads_folder", "upload_source_files", "delete_uploaded_file"].includes(command)) {
        return (window as unknown as { __sourceFixtureInvoke: (name: string, args?: unknown) => Promise<unknown> }).__sourceFixtureInvoke(command, args) as ReturnType<typeof original>;
      }
      return original(command, args);
    };
  });
  await openSourceLibrary(page, HANT_SOURCE_LIBRARY);
  await expect(page.getByRole("heading", { name: "來源", exact: true })).toBeVisible();
  const pickFiles = (paths: string[], result: typeof uploadResult) => { dialogPick = paths; uploadResult = result; };
  return { errors, writes, added, pages, opens, nativeDialogCalls, uploads, deleted, pickFiles, fail: () => { unavailable = true; }, raceNextCreate: () => { concurrentCreate = true; }, savedText: (url: string) => documents.get(url) };
}

const HANT_SOURCE_LIBRARY = sourceLibraryLabels("zh-Hant");

test("imported documents remain browsable without any registered folder", async ({ page }) => {
  const remoteImages: string[] = [];
  await page.route("https://tracker.invalid/**", route => { remoteImages.push(route.request().url()); return route.abort(); });
  const state = await setup(page);
  const library = page.getByRole("list", { name: "來源庫" });
  await expect(library.locator(".source-library-row")).toHaveCount(3);
  await expect(page.getByText("PRIVATE AGENT PREFERENCE")).toHaveCount(0);
  await capture(page, "sources-after-library-light.png");
  await library.locator(".source-library-row", { hasText: /閱讀與研究指南/ }).click();
  const preview = page.locator(".source-document-page");
  await expect(preview.getByRole("heading", { name: "閱讀與研究指南.pdf", exact: true })).toBeVisible();
  await expect(preview.locator(".source-document-body")).toContainText("這是 閱讀與研究指南.pdf 的已保存內容。");
  await expect(preview.locator("img")).toHaveCount(0);
  expect(remoteImages).toEqual([]);
  await openSourceLibrary(page, HANT_SOURCE_LIBRARY);
  await expect(preview).toHaveCount(0);
  await expect(library.locator(".source-library-row", { hasText: /閱讀與研究指南/ })).toBeFocused();
  await page.getByRole("button", { name: "連結", exact: true }).click();
  await expect(library.locator(".source-library-row")).toHaveCount(1);
  await library.locator(".source-library-row", { hasText: /知識如何累積/ }).click();
  const webpage = page.locator(".source-document-page");
  await expect(webpage.getByRole("heading", { name: "知識如何累積", exact: true })).toBeVisible();
  await expect(webpage.locator(".source-document-reader-url")).toContainText("https://example.org/article");
  await expect(webpage.getByRole("alert")).toHaveCount(0);
  await page.getByRole("link", { name: "開啟原始網頁", exact: true }).click();
  expect(state.opens).toEqual([{ url: "https://example.org/article" }]);
  await openSourceLibrary(page, HANT_SOURCE_LIBRARY);
  await page.getByRole("searchbox", { name: "篩選來源", exact: true }).fill("找不到的項目");
  await expect(page.getByRole("heading", { name: "沒有符合的來源" })).toBeVisible();
  await page.getByRole("button", { name: "清除搜尋與篩選" }).click();
  await expect(library.locator(".source-library-row")).toHaveCount(3);
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});

test("empty sources retains its library shell and offers clear localized add choices", async ({ page }) => {
  const state = await setup(page, true);
  await expect(page.getByRole("heading", { name: "把你的來源放在一起" })).toBeVisible();
  await expect(page.getByRole("searchbox", { name: "篩選來源" })).toBeVisible();
  await capture(page, "sources-after-empty-light.png");
  await page.getByRole("button", { name: "新增", exact: true }).first().click();
  const menu = page.getByRole("dialog", { name: "加進文瀾", exact: true });
  // One box, never a question about what kind of thing it is (UX-ADD-2).
  await expect(menu.getByTestId("source-add-input")).toBeFocused();
  await expect(menu.getByRole("button", { name: "檔案", exact: true })).toBeVisible();
  await capture(page, "sources-after-add-light.png");
  await menu.getByRole("button", { name: "資料夾", exact: true }).click();
  await expect.poll(() => state.nativeDialogCalls.length).toBe(1);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});

const pasteInto = (page: Page, text: string) => page.getByTestId("source-add-input").evaluate((input, value) => {
  const data = new DataTransfer();
  data.setData("text/plain", value);
  input.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
}, text);

test("UX-ADD-2 a pasted link is saved with its text, can be changed by hand, and reopens at 375px in dark mode", async ({ page }) => {
  const state = await setup(page, false, true);
  const url = "https://example.org/book?chapter=2";
  state.pages.set(url, { title: "書中的一段話", content: "# 摘錄\n\n知識需要被反覆閱讀。" });
  await page.setViewportSize({ width: 375, height: 812 });
  await page.getByRole("button", { name: "新增", exact: true }).click();
  await pasteInto(page, url);
  const row = page.getByTestId("source-added-row");
  await expect(row).toContainText("書中的一段話");
  await expect(row).toContainText("example.org，已連同文字保存。");
  await row.getByRole("button", { name: "改文字", exact: true }).click();
  await row.getByRole("textbox").fill("只留這一段。");
  await capture(page, "add-link-edit-dark-narrow.png");
  await row.getByRole("button", { name: "保存文字", exact: true }).click();
  await expect(row).toContainText("已用你寫的文字保存。");
  await capture(page, "add-link-dark-narrow.png");
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(375);
  await page.keyboard.press("Escape");
  await page.getByRole("list", { name: "來源庫" }).locator(".source-library-row", { hasText: "書中的一段話" }).click();
  await expect(page.locator(".source-document-page").getByRole("heading", { name: "書中的一段話", exact: true })).toBeVisible();
  expect(state.savedText(url)).toBe("只留這一段。");
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});

test("a link saved before, or saved by another tool at the same moment, keeps the text it has", async ({ page }) => {
  const state = await setup(page);
  const url = "https://example.org/concurrent";
  state.pages.set("https://example.org/article", { title: "新的標題", content: "新的文字。" });
  state.pages.set(url, { title: "我的", content: "這一版。" });
  await page.getByRole("button", { name: "新增", exact: true }).click();
  await pasteInto(page, "https://example.org/article");
  await expect(page.getByTestId("source-added-row").first()).toContainText("已經在文瀾裡了");
  state.raceNextCreate();
  await pasteInto(page, url);
  await expect(page.getByTestId("source-added-row")).toHaveCount(2);
  await expect(page.getByTestId("source-added-row").first()).toContainText("已經在文瀾裡了");
  await expect(page.getByRole("button", { name: "復原", exact: true })).toHaveCount(0);
  expect(state.writes).toEqual([]);
  expect(state.savedText(url)).toBe("另一個工具剛保存的內容。");
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});

test("UX-ADD-2 a link, a folder's path and a page behind a sign-in go in one after another, and Undo takes one back", async ({ page }) => {
  const state = await setup(page);
  state.pages.set("https://example.org/plan", { title: "計畫", content: "三個步驟。" });
  state.pages.set("https://example.org/board", { title: "登入", content: "密碼", sign_in: true });
  await page.getByRole("button", { name: "新增", exact: true }).click();
  const rows = page.getByTestId("source-added-row");
  await pasteInto(page, "https://example.org/plan\nhttps://example.org/board");
  await expect(rows).toHaveCount(2);
  await expect(rows.filter({ hasText: "這個網頁要登入" })).toHaveCount(1);
  await pasteInto(page, "/Users/me/Research");
  await expect(rows.first()).toContainText("已連接資料夾");
  expect(state.added).toEqual([{ sourceType: "directory", path: "/Users/me/Research", followChanges: true }]);
  await capture(page, "add-three-light.png");
  await rows.filter({ hasText: "計畫" }).getByRole("button", { name: "復原", exact: true }).click();
  await expect(rows).toHaveCount(2);
  await page.keyboard.press("Escape");
  const library = page.getByRole("list", { name: "來源庫" });
  await expect(library.locator(".source-library-row", { hasText: "example.org/board" })).toBeVisible();
  await expect(library.locator(".source-library-row", { hasText: "計畫" })).toHaveCount(0);
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});

test("navigation destinations keep one primary workspace and restore page context", async ({ page }) => {
  const state = await setup(page);
  const sidebar = page.locator(".notes-workspace-sidebar");
  await expect(sidebar).toHaveCSS("width", "240px");
  // The list of added files and links has no navigation item: it opens from Settings.
  await expect(page.getByRole("navigation", { name: "主要導覽" }).locator('[aria-current="page"]')).toHaveCount(0);
  await expect(page.locator("#workspace-context-browser")).toHaveCount(0);
  await page.getByRole("button", { name: "連結", exact: true }).click();
  await page.getByRole("searchbox", { name: "篩選來源", exact: true }).fill("知識");
  await capture(page, "navigation-sources-light.png");

  await openPrimaryDestination(page, "文件");
  await openWikiNote(page, "History semantics");
  const editor = page.locator(".cm-content[contenteditable=true]");
  await expect(editor).toBeVisible();
  await editor.evaluate(element => {
    const view = (element as any).cmTile.root.view;
    view.dispatch({ selection: { anchor: 300, head: 315 } });
  });
  const main = page.locator(".wiki-workspace-content");
  await expect(main).toHaveCSS("overflow-y", "auto");
  await main.evaluate(element => { element.scrollTop = 600; });
  await expect.poll(() => main.evaluate(element => element.scrollTop)).toBe(600);
  await openSourceLibrary(page, HANT_SOURCE_LIBRARY);
  await expect(page.getByRole("searchbox", { name: "篩選來源", exact: true })).toHaveValue("知識");
  await expect(page.getByRole("button", { name: "連結", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(sidebar).toHaveCSS("width", "240px");

  // Docs opens the page read last, as it was left (UX-FIND-4).
  await openPrimaryDestination(page, "文件");
  await expect(page.getByRole("tab", { name: "History semantics", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(editor).toBeVisible();
  await expect.poll(() => editor.evaluate(element => {
    const selection = (element as any).cmTile.root.view.state.selection.main;
    return { anchor: selection.anchor, head: selection.head };
  })).toEqual({ anchor: 300, head: 315 });
  await expect.poll(() => main.evaluate(element => element.scrollTop)).toBe(600);
  await capture(page, "navigation-note-restored-light.png");

  await openPrimaryDestination(page, "空間");
  await expect(page.locator("#workspace-context-browser")).toHaveCount(0);
  await expect(sidebar).toHaveCSS("width", "240px");
  await capture(page, "navigation-spaces-light.png");
  await openSourceLibrary(page, HANT_SOURCE_LIBRARY);
  await expect(page.getByRole("searchbox", { name: "篩選來源", exact: true })).toHaveValue("知識");
  // The global toggle hides navigation, while page context remains independent.
  await page.locator("[data-sidebar-toggle]").click();
  await expect(sidebar).toHaveCSS("width", "0px");
  await page.locator("[data-sidebar-toggle]").click();
  await openPrimaryDestination(page, "文件");
  await page.getByRole("tab", { name: "History semantics", exact: true }).click();
  await expect(editor).toBeVisible();
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});


test("the graph opens from the page list on a narrow dark workspace, with no More, Topics or Sources (UX-FIND-4)", async ({ page }) => {
  const state = await setup(page, false, true);
  await page.setViewportSize({ width: 375, height: 812 });
  await page.locator("[data-sidebar-toggle]").click();
  const nav = page.getByRole("navigation", { name: "主要導覽", exact: true });
  await expect(nav.getByRole("button", { name: "頁面", exact: true })).toBeVisible();
  for (const name of ["圖譜", "主題", "來源", "更多"]) await expect(nav.getByRole("button", { name, exact: true })).toHaveCount(0);
  await capture(page, "navigation-dark-narrow.png");
  await openPrimaryDestination(page, "圖譜");
  await page.getByRole("button", { name: "所有主題", exact: true }).click();
  await expect(page.getByRole("heading", { name: "主題", exact: true })).toHaveClass(/sr-only/);
  const topicsToolbar = page.locator(".entities-toolbar");
  await expect(topicsToolbar).toBeVisible();
  await expect(topicsToolbar.getByRole("searchbox", { name: "篩選主題", exact: true })).toBeVisible();
  await expect(page.getByText("Ada Lovelace", { exact: true })).toBeVisible();
  await capture(page, "people-topics-dark-narrow.png");
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(page.locator(".notes-workspace-sidebar")).toHaveCSS("width", "240px");
  await expect(nav.getByRole("button", { name: "頁面", exact: true })).toBeVisible();
  await capture(page, "people-topics-dark.png");
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});


test("a newly saved draft waits in its tab after browsing sources", async ({ page }) => {
  const state = await setup(page);
  await openPrimaryDestination(page, "文件");
  await page.locator(".note-tab-create").click();
  await page.locator(".page-draft-title").fill("A page to return to");
  await page.locator(".page-draft-content").getByRole("textbox").fill("Keep this draft when I look at sources.");
  // Leave before the debounce: navigation must flush and remember the assigned id.
  await openSourceLibrary(page, HANT_SOURCE_LIBRARY);
  await expect(page.getByRole("heading", { name: "來源", exact: true })).toBeVisible();
  await openPrimaryDestination(page, "文件");
  await expect(page.getByRole("tab", { name: "A page to return to", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("heading", { name: "A page to return to", exact: true })).toBeVisible();
  await expect(page.locator(".cm-content[contenteditable=true]")).toContainText("Keep this draft when I look at sources.");
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});

test("several PDFs, a Word file and a zip come in from one pick; one that cannot be read is named, and an uploaded file can be deleted", async ({ page }) => {
  const state = await setup(page, true);
  state.pickFiles(["/Users/me/a.pdf", "/Users/me/b.pdf", "/Users/me/掃描.pdf", "/Users/me/報告.docx", "/Users/me/課堂筆記.zip"], {
    added: ["a.pdf", "b.pdf", "報告.docx", "課堂筆記/第一週.md"],
    already: [],
    skipped: [{ name: "掃描.pdf", reason: "noText" }],
    chatExports: [],
    paths: ["a.pdf", "b.pdf", "報告.docx", "課堂筆記/第一週.md"],
  });
  await page.getByRole("button", { name: "新增", exact: true }).first().click();
  const menu = page.getByRole("dialog", { name: "加進文瀾", exact: true });
  await capture(page, "upload-menu.png");
  await menu.getByRole("button", { name: "檔案", exact: true }).click();
  const report = menu.getByTestId("source-added-row");
  await expect(report).toContainText("這 1 個沒收：");
  await expect(report).toContainText("掃描.pdf · 讀不到文字，可能是掃描檔");
  expect(state.uploads).toEqual([["/Users/me/a.pdf", "/Users/me/b.pdf", "/Users/me/掃描.pdf", "/Users/me/報告.docx", "/Users/me/課堂筆記.zip"]]);
  expect(state.nativeDialogCalls).toEqual([expect.objectContaining({ options: expect.objectContaining({ multiple: true }) })]);
  await capture(page, "upload-report.png");
  await page.keyboard.press("Escape");

  const library = page.getByRole("list", { name: "來源庫" });
  await expect(library.locator(".source-library-row", { hasText: /b\.pdf/ })).toBeVisible();
  await capture(page, "upload-library.png");
  await library.locator(".source-library-row", { hasText: /b\.pdf/ }).click();
  const remove = page.getByTestId("source-delete-upload");
  await expect(remove).toHaveText("刪除這個檔案");
  await capture(page, "upload-delete-offer.png");
  await remove.click();
  await capture(page, "upload-delete-confirm.png");
  await page.getByRole("alertdialog").getByRole("button", { name: "刪除這個檔案" }).click();
  await expect.poll(() => state.deleted).toEqual(["sources/b.pdf"]);
  await capture(page, "upload-after-delete.png");
  expect(state.errors.pageErrors).toEqual([]); expect(state.errors.consoleErrors).toEqual([]);
});
