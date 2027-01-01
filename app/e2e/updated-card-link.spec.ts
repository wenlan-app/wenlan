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
  /** The changes on the card. One updated page unless given. */
  items?: Record<string, unknown>[];
  headline?: string;
  /** How many of them the card's Undo takes back. */
  undo?: number;
  stay?: string[];
  /** Said in the place of an Undo the card can't offer. */
  noUndo?: { why?: string };
  /** What changed outside this chat, with an Undo of its own. */
  earlier?: { line: string; items: Record<string, unknown>[]; undo?: number };
  apart?: Record<string, unknown>[];
};
const EARLIER_KEY = "b".repeat(32);

const pageItem = (title: string, more: Record<string, unknown> = {}) =>
  ({ kind: "page", title, said: "Page updated", open_url: LINK, from: "Claude Code chat", sent_to: [], ...more });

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
                "wenlan/updated": { count: host.items!.length, headline: host.headline, items: host.items, earlier: host.earlier, apart: host.apart },
                ...(host.earlier?.undo ? { "wenlan/card-undo-earlier": { key: "b".repeat(32), count: host.earlier.undo, stay: [] } } : {}),
                ...Object.fromEntries((host.apart ?? []).map((_, i) => [`wenlan/card-undo-apart-${i}`, { key: String(i).repeat(32), count: 1, stay: [] }])),
                ...(host.undo ? { "wenlan/card-undo": { key: host.key, count: host.undo, stay: host.stay } } : {}),
                ...(host.noUndo ? { "wenlan/card-undo": { stay: [], ...host.noUndo } } : {}),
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
    { link: LINK, host: { ...host, items: host.items ?? [pageItem("Spring launch plan")] } },
  );
  const card = page.frameLocator("iframe");
  await expect(card.locator("#card")).toBeVisible();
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
    // The address comes with the first answer; the second request may still be on its way.
    await expect
      .poll(async () => (await asked(page)).map((call) => (call as { method: string }).method))
      .toEqual([method, method]);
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

const APP = { capabilities: { openLinks: {}, serverTools: {} }, key: KEY, answer: {} };
const height = (page: Page) => page.frameLocator("iframe").locator("#card").evaluate((card) => card.getBoundingClientRect().height);

test("ux_chat_29 one page shows two changes, the count of the rest, and one link", async ({ page }) => {
  const card = await show(page, {
    ...APP,
    undo: 1,
    items: [pageItem("Spring launch plan", {
      text: { count: 8, shown: [{ old: "We launch on March 3.", new: "We launch on April 14." }, { old: "It costs $12.", new: "It costs $9." }] },
      left_out: "1 change waits for your OK",
    })],
  });
  for (const words of ["Page updated", "We launch on March 3.", "We launch on April 14.", "It costs $9.", "and 6 more changes", "1 change waits for your OK"]) {
    await expect(card.getByText(words, { exact: true })).toBeVisible();
  }
  await expect(card.getByRole("link")).toHaveCount(1);
  await expect(card.getByText("Claude Code chat")).toHaveCount(0);
  await expect(card.locator("hr")).toHaveCount(0);
});

test("ux_chat_29 Undo works only from the person's press, and says when it did not", async ({ page }) => {
  const card = await show(page, { ...APP, undo: 1 });
  const undo = card.getByRole("button", { name: "Undo" });
  await undo.evaluate((button: HTMLElement) => button.click());
  expect(await asked(page)).toEqual([]);
  await undo.click();
  await expect(card.getByText("Undone.")).toBeVisible();
  await expect(undo).toHaveCount(0);
  expect(await asked(page)).toEqual([
    { method: "tools/call", params: { name: "card_undo", arguments: { key: KEY } } },
  ]);

  const why = "“Spring launch plan” changed again since, so it stayed.";
  const late = await show(page, { ...APP, undo: 1, answer: { isError: true, content: [{ type: "text", text: why }] } });
  await late.getByRole("button", { name: "Undo" }).click();
  await expect(late.getByText(why)).toBeVisible();
  await expect(late.getByText("Undone.")).toHaveCount(0);

  const lost = await show(page, { ...APP, undo: 1, answer: { isError: true } });
  await lost.getByRole("button", { name: "Undo" }).click();
  await expect(lost.getByText("No clear answer. Check in Wenlan whether it was undone.")).toBeVisible();

  const items = ["Budget", "Hiring", "Use Stripe"].map((title) => pageItem(title));
  const part = await show(page, { ...APP, undo: 2, stay: ["Use Stripe"], items });
  // Said before the press, not only after it.
  await expect(part.getByText("“Use Stripe” stays.")).toBeVisible();
  await part.getByRole("button", { name: "Undo 2 of 3" }).click();
  await expect(part.getByText("2 undone. “Use Stripe” stays.")).toBeVisible();
});

test("ux_chat_29 a change the card can't take back says so instead of a button", async ({ page }) => {
  const why = "No Undo here: it would take back your earlier save too.";
  for (const [noUndo, words] of [[{}, "No Undo here. Change it in Wenlan."], [{ why }, why]] as const) {
    const card = await show(page, { ...APP, noUndo });
    await expect(card.getByText(words)).toBeVisible();
    await expect(card.getByRole("button", { name: /^Undo/ })).toHaveCount(0);
  }
});

test("ux_chat_30 many pages make one short card, and the rest come on a press", async ({ page }) => {
  await show(page, {
    ...APP,
    undo: 1,
    items: [pageItem("Spring launch plan", {
      text: { count: 8, shown: [1, 2].map(() => ({ old: "We launch on March 3 with the whole team.", new: "We launch on April 14 with the whole team." })) },
    })],
  });
  const tallest = await height(page);
  const items = Array.from({ length: 30 }, (_, i) =>
    pageItem(`Page ${i + 1}`, { action: "updated", text: { count: 1, brief: "March → April" } }));
  const card = await show(page, { ...APP, undo: 30, headline: "30 pages updated", items });
  await expect(card.getByText("30 pages updated")).toBeVisible();
  await expect(card.getByRole("link")).toHaveCount(4);
  await expect(card.getByText("March → April").first()).toBeVisible();
  await expect(card.getByRole("button", { name: "Undo all 30" })).toBeVisible();
  expect(await height(page)).toBeLessThan(tallest + 1);
  await card.getByRole("button", { name: "Show 26 more" }).click();
  await expect(card.getByRole("link")).toHaveCount(30);
  // All of them scroll inside the card instead of filling the chat.
  expect(await height(page)).toBeLessThan(400);
});

test("ux_ask_6 what changed outside the chat is one line, with a list and an Undo of its own", async ({ page }) => {
  await show(page, { ...APP, undo: 1 });
  const alone = await height(page);
  const items = Array.from({ length: 6 }, (_, i) =>
    pageItem(`Page ${i + 1}`, { action: "updated", from: "Codex", text: { count: 1, brief: "March → April" } }));
  const card = await show(page, { ...APP, undo: 1, earlier: { line: "Meanwhile: 6 pages updated", items, undo: 6 } });
  await expect(card.getByText("Meanwhile: 6 pages updated")).toBeVisible();
  await expect(card.getByRole("link")).toHaveCount(1);
  expect(await height(page)).toBeLessThan(alone + 36);

  await card.getByRole("button", { name: "Show", exact: true }).click();
  await expect(card.getByRole("link", { name: "Page 1" })).toBeVisible();
  await expect(card.getByRole("button", { name: "Hide" })).toBeVisible();

  await card.getByRole("button", { name: "Undo all 6" }).click();
  await expect(card.getByText("Undone.")).toBeVisible();
  // This chat's own change keeps its Undo.
  await expect(card.getByRole("button", { name: "Undo", exact: true })).toBeVisible();
  expect(await asked(page)).toEqual([
    { method: "tools/call", params: { name: "card_undo", arguments: { key: EARLIER_KEY } } },
  ]);
});

test("ux_ask_5 a skill changed outside the chat shows its old and new words and has its own Undo", async ({ page }) => {
  const skill = (title: string) => ({ kind: "skill", title, action: "updated", said: "Skill updated meanwhile", from: "Claude Code", sent_to: [], open_url: LINK,
    text: { count: 1, shown: [{ old: "Say it in 80 words.", new: "Say it in 120 words." }] }, note: "Now the same in all your tools." });
  const card = await show(page, { ...APP, undo: 1, apart: [skill("eli5"), skill("fp")] });
  await expect(card.getByText("Say it in 80 words.").first()).toBeVisible();
  await expect(card.getByText("Say it in 120 words.").first()).toBeVisible();
  await expect(card.getByText("Now the same in all your tools.").first()).toBeVisible();
  // This chat's own, eli5's, fp's.
  await expect(card.getByRole("button", { name: "Undo", exact: true })).toHaveCount(3);
  await card.getByRole("button", { name: "Undo", exact: true }).last().click();
  await expect(card.getByText("Undone.")).toBeVisible();
  await expect(card.getByRole("button", { name: "Undo", exact: true })).toHaveCount(2);
  expect(await asked(page)).toEqual([
    { method: "tools/call", params: { name: "card_undo", arguments: { key: "1".repeat(32) } } },
  ]);
});

test("ux_chat_31 what did not happen comes with its reason, and nothing is never an empty card", async ({ page }) => {
  const card = await show(page, {
    ...APP,
    undo: 2,
    headline: "2 of 3 pages archived",
    items: [
      pageItem("Pricing", { action: "archived", said: "Not archived", not_done: "You edited it" }),
      pageItem("Office move", { action: "archived", said: "Page archived", open_url: undefined }),
      pageItem("Press list", { action: "archived", said: "Page archived", open_url: undefined }),
    ],
  });
  await expect(card.getByText("Not archived: you edited it")).toBeVisible();
  await expect(card.getByRole("link")).toHaveCount(1);
  await expect(card.getByRole("button", { name: "Undo both" })).toBeVisible();

  const quiet = await show(page, { ...APP, headline: "No change to show", items: [] });
  await expect(quiet.getByText("No change to show")).toBeVisible();
});

test("ux_chat_30 what waits stands beside what was made, and Undo leaves it out", async ({ page }) => {
  const card = await show(page, {
    ...APP,
    undo: 1,
    headline: "2 of 3 changes made",
    items: [
      { kind: "skill", title: "refund-check", action: "created", waiting: true, said: "Waits for your OK", open_url: LINK, sent_to: [] },
      pageItem("Billing", { action: "updated", text: { count: 1, brief: "Paddle → Stripe" } }),
      { kind: "rule", title: "New payment code uses Stripe.", action: "created", said: "Rule added", sent_to: [] },
    ],
  });
  await expect(card.getByText("Waits for your OK")).toBeVisible();
  await expect(card.getByText("Paddle → Stripe")).toBeVisible();
  await expect(card.getByText("Rule added")).toBeVisible();
  await expect(card.getByRole("button", { name: "Undo 1 of 2" })).toBeVisible();

  // One changed rule among others is named by its words, not by its list, and
  // one taken out never reads as if it still stood.
  const words = "Name the file in every answer.";
  const beside = (change: object, more: object = {}) =>
    show(page, {
      ...APP,
      items: [
        pageItem("Billing"),
        { kind: "rule", title: "Shared rules", action: "updated", said: "Rule updated", text: { count: 1, shown: [change] }, sent_to: [], ...more },
      ],
    });
  for (const [change, said] of [
    [{ new: words }, "Rule added"],
    [{ old: words }, "Rule removed"],
    [{ old: "Name files.", new: words }, "Rule updated"],
  ] as const) {
    const mix = await beside(change);
    await expect(mix.getByText(words)).toBeVisible();
    await expect(mix.getByText(said)).toBeVisible();
    await expect(mix.getByText("Shared rules")).toHaveCount(0);
  }
  // A removal that waits, or that one tool still has to take, says it is one.
  const gone = { title: "Never deploy on Fridays.", action: "removed", said: "Rule removed", text: undefined };
  const asks = await beside({}, { ...gone, waiting: true, said: "Waits for your OK" });
  await expect(asks.getByText("Remove Never deploy on Fridays.")).toBeVisible();
  const review = await beside({}, { ...gone, sent_to: [{ tool: "Cursor", state: "needs_review" }] });
  await expect(review.getByText("Removed Never deploy on Fridays.")).toBeVisible();
  // Also where every line is a changed rule.
  const rule = (title: string, change: object) =>
    ({ kind: "rule", title, action: "updated", said: "Rule updated", text: { count: 1, shown: [change] }, sent_to: [] });
  const rules = await show(page, { ...APP, items: [rule("Shared rules", { old: words }), rule("Codex rules", { new: "Be brief." })] });
  await expect(rules.getByText("Rule removed")).toBeVisible();
  await expect(rules.getByText("Rule added")).toBeVisible();
  const waits = await beside({ old: words }, { waiting: true, said: "Waits for your OK" });
  await expect(waits.getByText("Shared rules")).toBeVisible();
  await expect(waits.getByText(words)).toHaveCount(0);
});

test("ux_chat_17 Turn on shows all that Wenlan says came of it, and only Wenlan's own words count", async ({ page }) => {
  const turnedOn = "Turned on. Your rules now go to your tools and stay in sync.";
  const notice = "Codex keeps its own key for the server deploys.";
  for (const [reply, shown] of [
    [`${turnedOn}\n${notice}`, `${turnedOn}\n${notice}`],
    [turnedOn, turnedOn],
    [`Not yet. ${turnedOn}`, "Still waiting. Please answer it in Wenlan."],
  ]) {
    await page.goto("about:blank");
    await page.evaluate((text) => {
      Object.assign(window, {
        openai: {
          toolResponseMetadata: { "wenlan/updated": { waiting_plan: { question: "Send your rules?", answer_tool: "answer_rule_plan", plan_id: "p", fingerprint: "f" } } },
          callTool: async () => ({ content: [{ type: "text", text }] }),
        },
      });
    }, reply);
    await page.setContent(CARD);
    await page.getByRole("button", { name: "Turn on" }).click();
    await expect(page.locator(".outcome")).toHaveText(shown!, { useInnerText: true });
  }
});
