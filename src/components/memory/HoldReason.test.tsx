// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { i18n } from "../../i18n";
import { HoldReason } from "./HoldReason";

afterEach(async () => { await i18n.changeLanguage("en"); });

function banner(reason: string) {
  const { container } = render(<p><HoldReason reason={reason} /></p>);
  return container.querySelector("p")!;
}

describe("HoldReason", () => {
  it("UX-MEM-7 says a tool's disagreement in zh-Hans with both versions around the tool's own words, code kept as code", async () => {
    await i18n.changeLanguage("zh-Hans");
    const p = banner("Codex remembers it differently: sccache lives in `.cargo/config.toml` now.");
    expect(p.querySelector("code")?.textContent).toBe(".cargo/config.toml");
    expect(p.textContent).toMatch(/^已搁置：Codex 记得不一样。文澜记的是下面这段；Codex 现在说：sccache lives in \.cargo\/config\.toml now。你决定之前/u);
    expect(p.textContent).not.toContain("remembers it differently");
  });

  it("UX-MEM-7 says a disagreement with no words from the tool in zh-Hant", async () => {
    await i18n.changeLanguage("zh-Hant");
    expect(banner("Claude Code remembers it differently.").textContent).toMatch(/^已擱置：Claude Code 記得不一樣。/u);
  });

  it("UX-MEM-7 names both versions in English, speaks to you, and keeps any other reason as it is", async () => {
    const text = banner("Codex remembers it differently: releases are manual.").textContent!;
    expect(text).toBe("On hold: Codex remembers it differently. Wenlan has what is written below; Codex now says: releases are manual. Your AI tools are not given it until you decide: confirm it to keep it, or correct or forget it.");
    expect(text).not.toMatch(/mem_|the person/u);
    await i18n.changeLanguage("zh-Hans");
    expect(banner("Held by hand.").textContent).toMatch(/^已搁置：Held by hand。/u);
  });
});
