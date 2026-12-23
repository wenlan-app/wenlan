// SPDX-License-Identifier: AGPL-3.0-only
/**
 * The old-WebKit notice in index.html.
 *
 * The bundle uses regex lookbehind, which WebKit has only from Safari 16.4. A
 * classic script ahead of the module entry says what to update, instead of
 * leaving a blank window.
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import vm from "node:vm";
import { describe, expect, it } from "vitest";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const INDEX_HTML = readFileSync(path.join(ROOT, "index.html"), "utf-8");
const MESSAGE =
  "Wenlan needs a newer macOS WebKit. Update Safari (Software Update), then open Wenlan again.";

const parse = () => new DOMParser().parseFromString(INDEX_HTML, "text/html");

/** Run the guard on a fresh copy of the page, then finish loading it. */
function load(globals: { RegExp?: (source: string) => void } = {}): Document {
  const document = parse();
  const guard = document.getElementById("webkit-guard");
  vm.runInNewContext(guard!.textContent!, { document, ...globals });
  document.dispatchEvent(new Event("DOMContentLoaded"));
  return document;
}

/** What WebKit before Safari 16.4 does with lookbehind. */
function OldRegExp(source: string) {
  if (/\(\?<[=!]/.test(source)) throw new SyntaxError("Invalid regular expression");
}

describe("the old-WebKit notice", () => {
  it("runs before the module script", () => {
    const scripts = [...parse().querySelectorAll("script")];
    const guardAt = scripts.findIndex((s) => s.id === "webkit-guard");
    const moduleAt = scripts.findIndex((s) => s.getAttribute("type") === "module");
    expect(guardAt).toBeGreaterThanOrEqual(0);
    expect(guardAt).toBeLessThan(moduleAt);
    // A plain classic script: nothing that would put it off until later.
    expect(scripts[guardAt].getAttributeNames()).toEqual(["id"]);
  });

  it("says what to update when lookbehind throws", () => {
    const page = load({ RegExp: OldRegExp });
    expect(page.body.textContent).toBe(MESSAGE);
    expect(page.getElementById("root")).toBeNull();
  });

  it("leaves the page alone where lookbehind works", () => {
    const page = load();
    expect(page.body.textContent).not.toContain(MESSAGE);
    expect(page.getElementById("root")).not.toBeNull();
  });
});
