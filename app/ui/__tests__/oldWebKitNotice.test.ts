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

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const INDEX_HTML = readFileSync(path.join(ROOT, "index.html"), "utf-8");
const MESSAGE =
  "Wenlan needs a newer version of Safari. Update it with Software Update, then open Wenlan again.";

const parse = () => new DOMParser().parseFromString(INDEX_HTML, "text/html");

/** Run the page's inline scripts in the named window, then finish loading it. */
function load(label: string, globals: { RegExp?: (source: string) => void } = {}): Document {
  const document = parse();
  const window = {
    __TAURI_INTERNALS__: { metadata: { currentWindow: { label } } },
    location: { hash: "" },
  };
  const context = vm.createContext({ document, window, ...globals });
  for (const script of document.querySelectorAll("script:not([src])")) {
    vm.runInContext(script.textContent!, context);
  }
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
    const page = load("main", { RegExp: OldRegExp });
    expect(page.body.textContent).toBe(MESSAGE);
    expect(page.getElementById("root")).toBeNull();
  });

  it.each(["toast", "quick-capture"])("leaves the %s window transparent", (label) => {
    const page = load(label, { RegExp: OldRegExp });
    expect(page.body.textContent).not.toContain(MESSAGE);
    expect(page.body.getAttribute("style")).toBeNull();
  });

  it("leaves the page alone where lookbehind works", () => {
    const page = load("main");
    expect(page.body.textContent).not.toContain(MESSAGE);
    expect(page.getElementById("root")).not.toBeNull();
  });
});
