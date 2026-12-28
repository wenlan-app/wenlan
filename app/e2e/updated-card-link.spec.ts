import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";

// Wenlan's card inside an AI app, with this page as the app around it.
const CARD = readFileSync(
  new URL("../../crates/wenlan-mcp/src/updated_card.html", import.meta.url),
  "utf8",
);
const LINK = "http://127.0.0.1:7878/#/page/page_1";
const KEY = "a".repeat(32);

type Host = {
  capabilities: Record<string, unknown>;
  /** The key Wenlan gave this card's link, where it runs on this computer. */
  key?: string;
  answer: Record<string, unknown>;
  /** What the app itself answers when asked to open the link. */
  appAnswer?: Record<string, unknown>;
};

async function show(page: Page, host: Host) {
  await page.route("http://ai-app.test/", (route) =>
    route.fulfill({ contentType: "text/html", body: '<iframe sandbox="allow-scripts" style="width:400px;height:300px"></iframe>' }));
  await page.route("http://ai-app.test/card", (route) => route.fulfill({ contentType: "text/html", body: CARD }));
  await page.goto("http://ai-app.test/");
  await page.evaluate(
    ({ link, host }) => {
      const frame = document.querySelector("iframe")!;
      const asked: unknown[] = [];
      Object.assign(window, { asked });
      const send = (message: object) =>
        frame.contentWindow!.postMessage({ jsonrpc: "2.0", ...message }, "*");
      window.addEventListener("message", ({ data }) => {
        if (data.method === "ui/initialize") {
          send({ id: data.id, result: { hostCapabilities: host.capabilities } });
        } else if (data.method === "ui/notifications/initialized") {
          send({
            method: "ui/notifications/tool-result",
            params: {
              _meta: {
                "wenlan/updated": {
                  count: 1,
                  items: [{ kind: "page", title: "Spring launch plan", open_url: link, from: "Claude Code chat", sent_to: [] }],
                },
                ...(host.key ? { "wenlan/card-keys": { [link]: host.key } } : {}),
              },
            },
          });
        } else if (data.id !== undefined) {
          asked.push({ method: data.method, params: data.params });
          send({ id: data.id, result: (data.method === "ui/open-link" && host.appAnswer) || host.answer });
        }
      });
      frame.src = "/card";
    },
    { link: LINK, host },
  );
  const card = page.frameLocator("iframe");
  await expect(card.getByRole("link", { name: "Spring launch plan" })).toBeVisible();
  return card;
}

const asked = (page: Page) => page.evaluate(() => (window as unknown as { asked: unknown[] }).asked);

test("ux_chat_22 a click opens the page through Wenlan, and nothing opens without one", async ({ page }) => {
  const card = await show(page, { capabilities: { openLinks: {}, serverTools: {} }, key: KEY, answer: {} });
  const link = card.getByRole("link", { name: "Spring launch plan" });

  // Drawing the card, or a script pressing its link, opens nothing.
  await link.evaluate((element: HTMLElement) => element.click());
  expect(await asked(page)).toEqual([]);

  await link.click();
  await expect.poll(() => asked(page)).toEqual([
    { method: "tools/call", params: { name: "card_click", arguments: { key: KEY } } },
  ]);
  await expect(card.getByText("open this in your browser")).toHaveCount(0);
});

test("ux_chat_22 a refused click names the address and tries no other way", async ({ page }) => {
  for (const [host, method] of [
    [{ capabilities: { openLinks: {}, serverTools: {} }, key: KEY }, "tools/call"],
    [{ capabilities: { openLinks: {} } }, "ui/open-link"],
  ] as const) {
    const card = await show(page, { ...host, answer: { isError: true } });
    const link = card.getByRole("link", { name: "Spring launch plan" });
    await link.click();
    await link.click();
    await expect(card.getByText(`To see it, open this in your browser: ${LINK}`)).toHaveCount(1);
    expect((await asked(page)).map((call) => (call as { method: string }).method)).toEqual([method, method]);
  }
});

test("ux_chat_22 a card from before Wenlan last started still asks the app", async ({ page }) => {
  const card = await show(page, {
    capabilities: { openLinks: {}, serverTools: {} },
    key: KEY,
    answer: { isError: true, content: [{ type: "text", text: "This card is from an earlier connection. Nothing was opened." }] },
    appAnswer: {},
  });
  await card.getByRole("link", { name: "Spring launch plan" }).click();
  await expect
    .poll(async () => (await asked(page)).map((call) => (call as { method: string }).method))
    .toEqual(["tools/call", "ui/open-link"]);
  await expect(card.getByText("open this in your browser")).toHaveCount(0);
});
