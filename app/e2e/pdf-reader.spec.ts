// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

test("bundled PDF.js reads, searches and navigates an original paper without external services", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const remoteRequests: string[] = [];
  page.on("request", request => { if (!new URL(request.url()).hostname.match(/^(127\.0\.0\.1|localhost)$/)) remoteRequests.push(request.url()); });
  const paper = readFileSync(resolve("crates/wenlan-core/tests/fixtures/pdf/bert_1810.04805.pdf"));
  await page.route("**/pdf-fixture.pdf", route => route.fulfill({ contentType: "application/pdf", body: paper }));
  await page.goto("/tooling/preview/pdf-reader.html");
  await expect(page.getByRole("button", { name: "Next page", exact: true })).toBeEnabled();
  await expect(page.locator(".textLayer").first()).toContainText("BERT");
  await page.getByRole("button", { name: "Next page", exact: true }).click();
  await expect(page.getByRole("spinbutton", { name: "Page", exact: true })).toHaveValue("2");
  await page.getByRole("button", { name: "Zoom in", exact: true }).click();
  await page.getByRole("button", { name: "Fit width", exact: true }).click();
  await page.getByRole("textbox", { name: "Find in PDF", exact: true }).fill("BERT");
  await page.getByRole("button", { name: "Find in PDF", exact: true }).click();
  await expect(page.getByRole("status")).toContainText("matches");
  await expect(page.locator(".textLayer .highlight").first()).toBeVisible();
  await page.getByRole("spinbutton", { name: "Page", exact: true }).fill("3");
  await expect(page.getByRole("spinbutton", { name: "Page", exact: true })).toHaveValue("3");
  await page.reload();
  await expect(page.getByRole("button", { name: "Next page", exact: true })).toBeEnabled();
  await expect(page.getByRole("spinbutton", { name: "Page", exact: true })).toHaveValue("3");
  expect(errors).toEqual([]);
  expect(remoteRequests).toEqual([]);
});

test("Zotero rectangle tracks the actual PDF viewport through zoom, rotation and reset", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const paper = readFileSync(resolve("crates/wenlan-core/tests/fixtures/pdf/bert_1810.04805.pdf"));
  await page.route("**/pdf-fixture.pdf", route => route.fulfill({ contentType: "application/pdf", body: paper }));
  await page.goto("/tooling/preview/pdf-reader.html?annotation=1&page=1");
  const mark = page.locator('.page[data-page-number="1"] .wenlan-pdf-annotation');
  await expect(mark).toBeVisible();
  const checkProjection = async () => {
    await expect.poll(async () => page.evaluate(() => {
      const viewer = (window as any).__pdfFixtureViewer;
      const view = viewer.getPageView(0);
      const el = view.div.querySelector(".wenlan-pdf-annotation") as HTMLElement | null;
      if (!el) return false;
      const a = view.viewport.convertToViewportPoint(70, 690);
      const b = view.viewport.convertToViewportPoint(300, 705);
      return Math.abs(parseFloat(el.style.left) - Math.min(a[0], b[0])) < .2 &&
        Math.abs(parseFloat(el.style.top) - Math.min(a[1], b[1])) < .2 &&
        Math.abs(parseFloat(el.style.width) - Math.abs(a[0] - b[0])) < .2 &&
        Math.abs(parseFloat(el.style.height) - Math.abs(a[1] - b[1])) < .2;
    })).toBe(true);
    await expect(mark).toHaveCount(1);
  };
  await checkProjection();
  if (process.env.PDF_UI_EVIDENCE_DIR) await page.screenshot({ path: resolve(process.env.PDF_UI_EVIDENCE_DIR, "annotation.png") });
  await page.getByRole("button", { name: "Zoom in", exact: true }).click();
  await checkProjection();
  await page.evaluate(() => { (window as any).__pdfFixtureViewer.pagesRotation = 90; });
  await checkProjection();
  await mark.scrollIntoViewIfNeeded();
  if (process.env.PDF_UI_EVIDENCE_DIR) await page.screenshot({ path: resolve(process.env.PDF_UI_EVIDENCE_DIR, "annotation-rotated.png") });
  await page.evaluate(() => { const viewer = (window as any).__pdfFixtureViewer; viewer.getPageView(0).reset(); viewer.update(); });
  await expect(mark).toBeVisible();
  await checkProjection();
  expect(errors).toEqual([]);
});

test("citation quote uses unique real text geometry and otherwise stays page-only", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const paper = readFileSync(resolve("crates/wenlan-core/tests/fixtures/pdf/bert_1810.04805.pdf"));
  await page.route("**/pdf-fixture.pdf", route => route.fulfill({ contentType: "application/pdf", body: paper }));
  await page.goto("/tooling/preview/pdf-reader.html?page=1");
  const textLayer = page.locator('.page[data-page-number="1"] .textLayer');
  await expect(textLayer).toContainText("BERT");
  const quote = await textLayer.evaluate(layer => {
    const text = (layer.textContent ?? "").replace(/\s+/g, " ");
    return Array.from(layer.querySelectorAll("span"))
      .map(span => (span.textContent ?? "").replace(/\s+/g, " ").trim())
      .find(value => value.length > 30 && text.indexOf(value) === text.lastIndexOf(value));
  });
  expect(quote).toBeTruthy();
  const multiline = await textLayer.evaluate(layer => {
    const all = Array.from(layer.childNodes).map(node => node.nodeName === "BR" ? " " : node.textContent ?? "").join("").replace(/\s+/g, " ");
    return Array.from(layer.querySelectorAll("br")).map(br => {
      const before = br.previousElementSibling?.textContent?.trim() ?? "";
      const after = br.nextElementSibling?.textContent?.trim() ?? "";
      return `${before} ${after}`.trim().replace(/\s+/g, " ");
    }).find(value => value.length > 20 && value.includes(" ") && all.indexOf(value) >= 0 && all.indexOf(value) === all.lastIndexOf(value));
  });
  expect(multiline).toBeTruthy();
  await page.goto(`/tooling/preview/pdf-reader.html?page=1&quote=${encodeURIComponent(multiline!)}`);
  await expect(page.locator('.page[data-page-number="1"] .wenlan-pdf-quote')).toHaveCount(2);
  if (process.env.PDF_UI_EVIDENCE_DIR) await page.screenshot({ path: resolve(process.env.PDF_UI_EVIDENCE_DIR, "citation-multiline.png") });
  await page.goto(`/tooling/preview/pdf-reader.html?page=1&quote=${encodeURIComponent(quote!)}`);
  const mark = page.locator('.page[data-page-number="1"] .wenlan-pdf-quote');
  await expect(mark.first()).toBeVisible();
  const intersects = await page.evaluate(quote => {
    const layer = document.querySelector('.page[data-page-number="1"] .textLayer')!;
    const target = Array.from(layer.querySelectorAll("span")).find(span => (span.textContent ?? "").replace(/\s+/g, " ").trim() === quote);
    const mark = document.querySelector('.page[data-page-number="1"] .wenlan-pdf-quote');
    if (!target || !mark) return false;
    const a = target.getBoundingClientRect(), b = mark.getBoundingClientRect();
    return a.width > 0 && b.width > 0 && Math.min(a.right, b.right) > Math.max(a.left, b.left) && Math.min(a.bottom, b.bottom) > Math.max(a.top, b.top);
  }, quote!);
  expect(intersects).toBe(true);
  if (process.env.PDF_UI_EVIDENCE_DIR) await page.screenshot({ path: resolve(process.env.PDF_UI_EVIDENCE_DIR, "citation-quote.png") });
  const bertCount = await textLayer.evaluate(layer => ((layer.textContent ?? "").match(/BERT/g) ?? []).length);
  expect(bertCount).toBeGreaterThan(1);
  for (const absent of ["BERT", "this quote does not exist in the paper at all"]) {
    await page.goto(`/tooling/preview/pdf-reader.html?page=1&quote=${encodeURIComponent(absent)}`);
    await expect(page.locator('.page[data-page-number="1"] .textLayer')).toContainText("BERT");
    await expect(page.locator(".wenlan-pdf-quote")).toHaveCount(0);
    await expect(page.getByRole("spinbutton", { name: "Page", exact: true })).toHaveValue("1");
  }
  await page.goto("/tooling/preview/pdf-reader.html?page=9999&quote=anything");
  await expect(page.getByText("The cited PDF location is unavailable or has changed.")).toBeVisible();
  await expect(page.getByRole("spinbutton", { name: "Page", exact: true })).not.toHaveValue("9999");
  await expect(page.locator(".wenlan-pdf-quote")).toHaveCount(0);
  expect(errors).toEqual([]);
});

/** One line of Chinese in a font the file names but does not hold, as many
 * Chinese PDFs do: PDF.js can read it only with a bundled character map. */
function chinesePdf(): Buffer {
  const text = Buffer.from("中文資料", "utf16le").swap16().toString("hex");
  const draw = `BT /F1 48 Tf 72 700 Td <${text}> Tj ET`;
  const objects = [
    "<</Type/Catalog/Pages 2 0 R>>",
    "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Resources<</Font<</F1 4 0 R>>>>/Contents 7 0 R>>",
    "<</Type/Font/Subtype/Type0/BaseFont/MSung-Light/Encoding/UniCNS-UCS2-H/DescendantFonts[5 0 R]>>",
    "<</Type/Font/Subtype/CIDFontType0/BaseFont/MSung-Light/CIDSystemInfo<</Registry(Adobe)/Ordering(CNS1)/Supplement 0>>/FontDescriptor 6 0 R/DW 1000>>",
    "<</Type/FontDescriptor/FontName/MSung-Light/Flags 4/FontBBox[0 -200 1000 900]/ItalicAngle 0/Ascent 880/Descent -120/CapHeight 700/StemV 80>>",
    `<</Length ${draw.length}>>stream\n${draw}\nendstream`,
  ];
  let body = "%PDF-1.4\n";
  const offsets = objects.map((object, i) => {
    const at = body.length;
    body += `${i + 1} 0 obj${object}endobj\n`;
    return at;
  });
  const xref = body.length;
  body += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  body += offsets.map(at => `${String(at).padStart(10, "0")} 00000 n \n`).join("");
  return Buffer.from(`${body}trailer<</Size ${objects.length + 1}/Root 1 0 R>>\nstartxref\n${xref}\n%%EOF`);
}

test("a Chinese PDF without its own font is readable", async ({ page }) => {
  await page.route("**/pdf-fixture.pdf", route => route.fulfill({ contentType: "application/pdf", body: chinesePdf() }));
  await page.goto("/tooling/preview/pdf-reader.html?page=1");
  await expect(page.locator(".textLayer").first()).toContainText("中文資料");
  if (process.env.PDF_UI_EVIDENCE_DIR) await page.screenshot({ path: resolve(process.env.PDF_UI_EVIDENCE_DIR, "chinese.png") });
});
