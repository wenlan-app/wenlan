// SPDX-License-Identifier: AGPL-3.0-only
import { fileURLToPath } from "node:url";
import { normalizePath } from "vite";
import { viteStaticCopy } from "vite-plugin-static-copy";

const pdfjs = (path: string) =>
  normalizePath(fileURLToPath(new URL(`../node_modules/pdfjs-dist/${path}`, import.meta.url)));

/** PDF.js loads these by filename. Bundle them so local PDFs work offline.
 *  The QuickJS files are left out: only PDF.js's script sandbox loads them, and
 *  the reader never runs a PDF's scripts. */
export function pdfAssets() {
  return viteStaticCopy({
    targets: ["cmaps", "standard_fonts", "wasm"].map((name) => ({
      src: [pdfjs(name), `!${pdfjs("wasm/quickjs-eval.*")}`],
      dest: "pdfjs",
      // Without this the plugin keeps the source folders and the files land in
      // pdfjs/node_modules/pdfjs-dist/, where the reader does not look.
      rename: { stripBase: 2 },
    })),
  });
}
