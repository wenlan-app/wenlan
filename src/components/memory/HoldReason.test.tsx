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
  it("UX-MEM-7 says a disagreement with no words from the tool in zh-Hant", async () => {
    await i18n.changeLanguage("zh-Hant");
    expect(banner("Claude Code remembers it differently.").textContent).toMatch(/^已擱置：Claude Code 記得不一樣。/u);
  });

  it("UX-MEM-7 keeps the hold reason in the person's sentence", async () => {
    expect(banner("Held by hand.").textContent).toBe("On hold: Held by hand. Your AI tools are not given it until you decide.");
    await i18n.changeLanguage("zh-Hans");
    expect(banner("Held by hand.").textContent).toMatch(/^已搁置：Held by hand。/u);
  });
});
