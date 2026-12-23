// @vitest-environment node
// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import type { Plugin } from "vite";
import { describe, expect, it } from "vitest";
import config from "../tooling/vite.web.config";

const INDEX_HTML = readFileSync(new URL("../index.html", import.meta.url), "utf-8");

describe("the web build's index.html", () => {
  // The daemon serves it with script-src 'self' (web_static.rs), which blocks
  // every inline script.
  it("carries no inline script", () => {
    const plugin = (config.plugins as Plugin[]).find((p) => p.name === "wenlan-web-bootstrap");
    const { handler } = plugin!.transformIndexHtml as { handler: (html: string) => string };
    expect(handler(INDEX_HTML).match(/<script\b(?![^>]*\ssrc=)[^>]*>/g)).toBeNull();
  });
});
