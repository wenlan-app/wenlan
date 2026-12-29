#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
// Walks the web screens of a scratch setup the way a person would and prints
// what a code check can decide, as JSON, for scripts/product_check.py:
//
//   PRODUCT_CHECK_URL=<address> node scripts/product_check_web.cjs --pages "<titles>" --shots DIR
//
// The address is the scratch daemon's own web build with a one-time pass
// (product_check.py makes it, for scratch copies only). It only navigates and
// opens items: it never presses a button that changes anything or answers a card.
"use strict";

const path = require("path");
const fs = require("fs");

function arg(name) {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
}

// What a line on a screen says about it: "waiting" while it is still loading, "failed" when
// the screen could not be shown, null for anything else. `own` is a line only Wenlan writes (a
// status or an alert); any other may be the person's own text, which can say anything.
function says(text, own) {
  if (/^(Loading|Laying out|Opening)\b[^\n]{0,60}(…|\.\.\.)$/.test(text)) return "waiting";
  if (/^Wenlan is (still )?busy\. /.test(text)) return "waiting";
  if (!own) return null;
  if (/^Loading\b[^\n]{0,60}$/.test(text) || /^(Checking|Reading)\b[^\n]{0,60}…$/.test(text)) return "waiting";
  return /^(Couldn['’]t|Could not) (load|open|read|check)\b/.test(text)
    || /^(\w+ )?\w+ could(n['’]t| not) be loaded\b/.test(text) ? "failed" : null;
}
// For product_check.test.py: one JSON list of [line, own] in, what each says out.
if (process.argv.includes("--says")) {
  process.stdout.write(JSON.stringify(JSON.parse(arg("--says")).map(([line, own]) => says(line, own))) + "\n");
  process.exit(0);
}

let chromium;
try {
  // Playwright lives in the checkout's node_modules (the working folder), not
  // next to this script, which the nightly run copies elsewhere.
  let found;
  for (const name of ["@playwright/test", "playwright"]) {
    try {
      found = require.resolve(name, { paths: [process.cwd()] });
      break;
    } catch (e) {
      // try the next name
    }
  }
  ({ chromium } = require(found || "playwright"));
} catch (e) {
  process.stdout.write(JSON.stringify({ error: "Playwright is not installed here" }) + "\n");
  process.exit(0);
}

// Visible controls named "Back" (or "Back to ..."), and visible headings or
// labels shown more than once in the main area.
async function look(page) {
  return page.evaluate(() => {
    const seen = (e) => !!(e.offsetParent || e.getClientRects().length);
    const name = (e) => (e.getAttribute("aria-label") || e.getAttribute("title") || e.innerText || "").trim();
    const backs = [...document.querySelectorAll("button,a,[role=button]")]
      .filter((e) => seen(e) && /^(go )?back\b/i.test(name(e))).length;
    const main = document.querySelector("main") || document.body;
    // A heading only screen readers get (1 px wide) is not on the screen.
    const labels = [...main.querySelectorAll("h1,h2,h3,h4,label,legend,[role=heading]")]
      .filter((e) => seen(e) && e.getBoundingClientRect().width > 1).map((e) => e.innerText.trim()).filter(Boolean);
    const repeated = [...new Set(labels.filter((t, i) => labels.indexOf(t) !== i))];
    return { backs, repeated };
  });
}

// Waits until the main area is no longer loading or busy for a moment, and throws if that
// never comes: a screen still loading was not looked at. Returns whether it then says that
// something couldn't be shown; only the walk that judges that screen fails on it (`mustShow`).
// Skills can load with no line that says so, so it also needs a tile or a line in their place.
// All waits share ten minutes, and a screen that ran out once gets a short wait, so a slow
// library cannot use up the night.
const stuck = new Set();
// Requests with no answer yet. A part of a screen can stay out until its answer is there, and
// "networkidle" is over after the first page load: it does not wait for a screen opened later.
const unanswered = new Set();
function follow(page) {
  page.on("request", (r) => {
    // A reload drops what the old page asked for, and nothing says so.
    if (r.isNavigationRequest() && r.frame() === page.mainFrame()) unanswered.clear();
    unanswered.add(r);
  });
  for (const end of ["requestfinished", "requestfailed"]) page.on(end, (r) => unanswered.delete(r));
}
// Screens whose requests were waited for. Later visits show what is kept and only refresh it.
const visited = new Set();
let patience = 600000;
async function settled(page, what) {
  const start = Date.now();
  const most = stuck.has(what) || patience <= 0 ? 3000 : 60000;
  let failed;
  for (let calm = 0; calm < 3;) {
    if (Date.now() - start > most) {
      stuck.add(what);
      visited.add(what);
      patience -= Date.now() - start;
      throw new Error("still loading");
    }
    await page.waitForTimeout(200);
    const seen = await page.evaluate((skills) => {
      const main = document.querySelector("main") || document.body;
      const busy = !!main.querySelector(".section-list[aria-busy=true]")
        || (skills && !main.querySelector("li.skills-list-tile, button[aria-label^='Open '], .bundled-skill, .section-list-state")
          && !/No skills yet/.test(main.innerText || ""));
      const lines = [...main.querySelectorAll("[role=status], [role=alert], p, span, .spaces-state, .atlas-laying-out")]
        .filter((e) => e.getClientRects().length && !e.closest("button, h1, h2, h3, .content-renderer, .rules-store-body"))
        .map((e) => ({ text: (e.innerText || "").trim(), own: e.matches("[role=status], [role=alert], .spaces-state") }));
      return { busy, lines };
    }, what === "Skills");
    const waiting = (unanswered.size > 0 && !visited.has(what)) || seen.busy || seen.lines.some((l) => says(l.text, l.own) === "waiting");
    failed = seen.lines.some((l) => says(l.text, l.own) === "failed");
    calm = waiting ? 0 : calm + 1;
  }
  patience -= Date.now() - start;
  visited.add(what);
  return failed;
}
function mustShow(failed) {
  if (failed) throw new Error("the screen says something couldn't be shown");
}

// The one list of Spaces, folders and pages stands in the sidebar; its last row, More, opens
// in place and holds the filter, the pages in no row and All Spaces (UX-FIND-4). It is there
// only once the pages are read, not while loading or after an error.
async function openMore(page) {
  const more = page.locator("nav .notes-inventory-more");
  await more.waitFor({ timeout: 20000 });
  if (await more.getAttribute("aria-expanded") !== "true") await more.click({ timeout: 20000 });
  const held = page.locator("nav [data-sidebar-more]");
  const filter = held.locator("input");
  // A page that failed to open can leave its title in the filter, which hides All Spaces.
  if (await filter.count()) await filter.fill("", { timeout: 20000 });
  await held.getByRole("button", { name: "All Spaces", exact: true }).waitFor({ timeout: 20000 });
  return held;
}

// Opens a page from the sidebar by its title, wherever it lies, through the filter.
async function openPage(page, title) {
  const more = await openMore(page);
  const filter = more.locator("input");
  await filter.fill(title, { timeout: 20000 });
  await more.getByText(title, { exact: true }).first().click({ timeout: 20000 });
  await page.getByRole("heading", { name: title, exact: true }).first().waitFor({ timeout: 20000 });
  await filter.fill("");
}

// Opens a screen from the sidebar and waits until it is really there: its row is
// the current one, the network is quiet and the main area shows text. Throws if
// not. Plugins and Connectors are tabs beside Skills, All Spaces is the last row
// under More, and Graph opens from the heading Pages, which is no screen of its own.
async function nav(page, label) {
  const tab = ["Plugins", "Skills", "Connectors"].includes(label);
  if (label === "Pages") {
    await openMore(page);
  } else if (label === "Graph") {
    await page.locator("nav .wiki-workspace-graph").click({ timeout: 20000 });
    // The drawn map: loading, empty and error screens carry the same test id without this class.
    await page.locator(".atlas-canvas[data-testid=atlas-view]").waitFor({ timeout: 20000 });
  } else {
    const row = label === "Spaces" ? (await openMore(page)).getByRole("button", { name: "All Spaces", exact: true })
      : page.locator("nav").getByRole("button", { name: tab ? "Skills" : label, exact: true }).first();
    await row.click({ timeout: 20000 });
    await row.and(page.locator("[aria-current=page]")).waitFor({ timeout: 20000 });
  }
  if (tab) await page.getByRole("tab", { name: label, exact: true }).click({ timeout: 20000 });
  await page.waitForLoadState("networkidle", { timeout: 20000 }).catch(() => {});
  await page.waitForFunction(() => ((document.querySelector("main") || document.body).innerText || "").trim().length > 0,
    null, { timeout: 20000 });
  return settled(page, label);
}

// Errors never carry the one-time pass.
const clean = (e) => String((e && e.message) || e).replace(/pass=[^&\s#"']+/g, "pass=…").split("\n")[0].slice(0, 200);

// The newest headless Chromium in Playwright's folder. Installing Playwright in another
// project can remove the version pinned here, and a night without screens finds nothing.
function anotherBrowser() {
  const root = process.env.PLAYWRIGHT_BROWSERS_PATH;
  if (!root || !fs.existsSync(root)) return undefined;
  const build = (d) => Number(d.split("-").pop());
  for (const dir of fs.readdirSync(root).filter((d) => /^chromium_headless_shell-\d+$/.test(d)).sort((a, b) => build(b) - build(a))) {
    for (const sub of fs.readdirSync(path.join(root, dir))) {
      for (const name of ["chrome-headless-shell", "headless_shell"]) {
        const exe = path.join(root, dir, sub, name);
        if (fs.existsSync(exe)) return exe;
      }
    }
  }
  return undefined;
}

(async () => {
  const url = process.env.PRODUCT_CHECK_URL;
  const shots = arg("--shots");
  const pages = (arg("--pages") || "").split("\n").filter(Boolean);
  if (shots) fs.mkdirSync(shots, { recursive: true });
  // PRODUCT_CHECK_BROWSER names a Chromium to use when Playwright's own is not installed.
  const exe = process.env.PRODUCT_CHECK_BROWSER;
  let browser;
  try {
    browser = await chromium.launch(exe ? { executablePath: exe } : {}).catch((e) => {
      const other = !exe && /Executable doesn't exist/.test(String(e)) && anotherBrowser();
      if (!other) throw e;
      return chromium.launch({ executablePath: other });
    });
  } catch (e) {
    process.stdout.write(JSON.stringify({ error: "no browser could start: " + clean(e) }) + "\n");
    process.exit(0);
  }
  const out = { screens: [], skills: null, recent: null };
  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    follow(page);
    await page.goto(url);
    await page.waitForLoadState("networkidle", { timeout: 30000 }).catch(() => {});
    const shot = async (n) => shots && page.screenshot({ path: path.join(shots, n + ".png") });
    for (const screen of ["Activity", "Pages", "Rules", "Skills", "Plugins", "Connectors", "Spaces", "Graph"]) {
      try {
        const failed = await nav(page, screen);
        await shot(screen.toLowerCase());
        // Pages opens in the sidebar and leaves the main area as it was: looked at already.
        if (screen === "Pages") continue;
        mustShow(failed);
        out.screens.push(Object.assign({ name: screen }, await look(page)));
      } catch (e) {
        out.screens.push({ name: screen, error: clean(e) });
      }
    }
    // Every skill's own screen. The "All · N" chip says how many there are.
    try {
      await nav(page, "Skills");
      const held = await page.evaluate(() => {
        // With plugin skills on the page too, "Personal · N" stands in its place.
        const own = document.querySelector('main [data-skill-source="personal"]');
        const chips = own ? [own] : [...document.querySelectorAll("main button")];
        const m = chips.map((b) => b.innerText.trim().match(own ? /(\d+)$/ : /^All\s*·\s*(\d+)$/)).find(Boolean);
        return m ? Number(m[1]) : null;
      });
      const tiles = "main button[aria-label^='Open ']";
      // Wait for the tiles even when the count is missing: a slow list must not look empty.
      await page.waitForSelector(tiles, { timeout: 20000 }).catch(() => {});
      const names = await page.$$eval(tiles, (els) => els.map((e) => e.getAttribute("aria-label").slice(5)));
      out.skills = { held, walked: 0, failed: [] };
      for (const s of names) {
        try {
          await nav(page, "Skills");
          await page.getByRole("button", { name: "Open " + s, exact: true }).first().click();
          await page.waitForLoadState("networkidle", { timeout: 20000 }).catch(() => {});
          // A team skill's tile reads "Open <name>, <team>"; its screen's heading is the name.
          await page.getByRole("heading", { name: s.split(", ")[0], exact: true }).first().waitFor({ timeout: 20000 });
          const failed = await settled(page, "a skill");
          await shot("skill-" + s.replace(/[^a-z0-9-]/gi, "_"));
          mustShow(failed);
          out.screens.push(Object.assign({ name: "skill " + s }, await look(page)));
          out.skills.walked += 1;
        } catch (e) {
          out.skills.failed.push(s);
          out.screens.push({ name: "skill " + s, error: clean(e) });
        }
      }
      // One skill, one tile: a tile's name is not a heading, so look() misses a second one. Not the
      // "Open" buttons: pages listed below, and teammates' offers, may share a name.
      const list = out.screens.find((x) => x.name === "Skills" && x.repeated);
      if (list) {
        await nav(page, "Skills");
        const own = "main li.skills-list-tile[data-skill]:not([data-team])";
        await page.waitForSelector(own, { timeout: 20000 }).catch(() => {});
        const shown = await page.$$eval(own, (els) => els.map((e) => e.getAttribute("data-skill")));
        // No tile seen is no proof that none is there twice.
        if (held && !shown.length) out.screens.push({ name: "skill tiles", error: "no skill tile was shown" });
        list.repeated.push(...new Set(shown.filter((n, i) => shown.indexOf(n) !== i)));
      }
    } catch (e) {
      out.skills = { error: clean(e) };
    }
    // Recent holds the last three pages opened (UX-FIND-4), without those still open in a tab.
    if (pages.length) {
      try {
        for (const t of pages) {
          await openPage(page, t);
          mustShow(await settled(page, "a page"));
        }
        await shot("recent");
        const listed = await page.evaluate(() => {
          const g = document.querySelector("[role=group].notes-recent-pages");
          return g ? [...g.querySelectorAll(".notes-recent-page")].map((b) => b.getAttribute("aria-label") || "") : null;
        });
        const closed = [];
        for (const t of pages) {
          if (!await page.getByRole("button", { name: "Close " + t, exact: true }).count()) closed.push(t);
        }
        if (closed.length < 3) throw new Error("fewer than three opened pages were closed again");
        out.recent = listed === null ? { found: false } :
          { found: true, opened: closed.length, rows: listed.length, shown: closed.slice(-3).filter((t) => listed.includes(t)).length };
      } catch (e) {
        out.recent = { error: clean(e) };
      }
    }
    // Skills and Rules tiles say each thing once: no tile explains how Wenlan
    // works, and no line on a tile repeats its own tag or set-by line.
    out.tiles = [];
    for (const screen of ["Skills", "Rules"]) {
      try {
        await nav(page, screen);
        await page.waitForSelector("main li.skills-list-tile", { timeout: 20000 }).catch(() => {});
        out.tiles.push(Object.assign({ screen }, await page.evaluate(() => {
          const explain = [/one of Wenlan's own skills/i, /\bkept in [^.]+ only\b/i, /\bis now in every tool\b/i,
            /\bWenlan (keeps|sends|puts|will|makes|copies|reads)\b/i];
          const found = [];
          const tiles = [...document.querySelectorAll("main li.skills-list-tile")];
          for (const t of tiles) {
            const title = ((t.querySelector(".skills-tile-title") || {}).innerText || "").trim();
            const tags = t.querySelector(".skills-tile-tags");
            // Only what shows: a logo's hover text ("Only in Codex") is not a line on the tile.
            const marks = tags ? [tags.innerText] : [];
            const by = t.querySelector(".skills-tile-set-by");
            const byText = by ? by.innerText.trim() : "";
            // "<who> · <date>" on Rules: the who is what a line could repeat.
            const said = [...new Set([...marks, byText, byText.split(" · ")[0]].map((m) => (m || "").trim()).filter((m) => m.length >= 3))];
            // Lines on the tile other than its title, description, tags and set-by line.
            const extra = [...t.querySelectorAll("p, .skills-tile-state, [role=status]")]
              .filter((e) => !(by && (by === e || by.contains(e) || e.contains(by))))
              .map((e) => e.innerText.trim()).filter(Boolean);
            const desc = ((t.querySelector(".skills-tile-description") || {}).innerText || "").trim();
            for (const line of [desc, byText, ...extra].filter(Boolean)) {
              const hit = explain.find((r) => r.test(line));
              if (hit) found.push({ tile: title, kind: "explains", text: line.split("\n")[0].slice(0, 120) });
            }
            for (const line of extra) {
              const rep = said.find((m) => line.toLowerCase().includes(m.toLowerCase()));
              if (rep) found.push({ tile: title, kind: "repeats", text: line.split("\n")[0].slice(0, 120), mark: rep });
            }
          }
          return { count: tiles.length, found };
        })));
      } catch (e) {
        out.tiles.push({ screen, error: clean(e) });
      }
    }
    // A refresh reopens the same screen: Skills, Rules, a doc and a Space.
    out.refresh = [];
    const current = (l) => page.evaluate((l) => [...document.querySelectorAll("nav [aria-current=page]")]
      .some((e) => e.getAttribute("aria-label") === l), l);
    const reload = async () => {
      await page.reload();
      await page.waitForLoadState("networkidle", { timeout: 30000 }).catch(() => {});
      await page.waitForTimeout(1500);
    };
    for (const screen of ["Plugins", "Skills", "Connectors", "Rules"]) {
      try {
        await nav(page, screen);
        await reload();
        const same = screen === "Rules" ? await current(screen)
          : await current("Skills") && await page.getByRole("tab", { name: screen, selected: true, exact: true }).isVisible();
        out.refresh.push({ what: screen, same });
      } catch (e) {
        out.refresh.push({ what: screen, error: clean(e) });
      }
    }
    const reopened = async (what, open, heading) => {
      try {
        await open();
        await page.getByRole("heading", { name: heading, exact: true }).first().waitFor({ timeout: 20000 });
        await reload();
        const same = await page.getByRole("heading", { name: heading, exact: true }).first()
          .waitFor({ timeout: 15000 }).then(() => true, () => false);
        out.refresh.push({ what, same });
      } catch (e) {
        out.refresh.push({ what, error: clean(e) });
      }
    };
    if (pages.length) {
      await reopened("a doc", () => openPage(page, pages[0]), pages[0]);
    }
    // A registered Space (named by the CLI), so a suggested one is never opened.
    const spaces = (arg("--spaces") || "").split("\n").filter(Boolean);
    try {
      await nav(page, "Spaces");
      let label = null;
      for (const name of spaces) {
        for (const l of ["Open " + name, name]) {
          if (await page.locator("main").getByRole("button", { name: l, exact: true }).count()) { label = l; break; }
        }
        if (label) break;
      }
      if (!label) throw new Error("no registered Space was shown on Spaces");
      const space = label.replace(/^Open /, "");
      await reopened("a Space", async () => {
        await nav(page, "Spaces");
        await page.locator("main").getByRole("button", { name: label, exact: true }).first().click();
      }, space);
    } catch (e) {
      out.refresh.push({ what: "a Space", error: clean(e) });
    }
    // Sidebar: icons drawn at one size (within 1 px on their longer side, as
    // notes-sidebar.css sizes them: a pulse line is wide and low), and a Recent row shows its
    // title with no type word (his 12-12 catch). Each icon's
    // ink is measured on a 2x picture of it, the way a person sees it.
    try {
      await page.evaluate(() => { document.documentElement.style.zoom = "2"; });
      // The dot for something waiting sits on Activity's corner; it isn't part of the drawing.
      await page.evaluate(() => document.querySelectorAll(".notes-new-sidebar-activity-icon i")
        .forEach((dot) => { dot.style.visibility = "hidden"; }));
      const icons = [];
      for (const b of await page.$$("nav > button")) {
        const svg = await b.$("svg");
        if (!svg) continue;
        const name = await b.getAttribute("aria-label");
        const png = (await svg.screenshot()).toString("base64");
        const size = await page.evaluate(async (data) => {
          const img = new Image();
          img.src = "data:image/png;base64," + data;
          await img.decode();
          const c = document.createElement("canvas");
          c.width = img.width; c.height = img.height;
          const g = c.getContext("2d");
          g.drawImage(img, 0, 0);
          const d = g.getImageData(0, 0, c.width, c.height).data;
          const bg = [d[0], d[1], d[2]];
          let top = -1, bottom = -1, left = c.width, right = -1;
          for (let y = 0; y < c.height; y++) {
            for (let x = 0; x < c.width; x++) {
              const i = (y * c.width + x) * 4;
              if (Math.abs(d[i] - bg[0]) + Math.abs(d[i + 1] - bg[1]) + Math.abs(d[i + 2] - bg[2]) > 60) {
                if (top < 0) top = y;
                bottom = y;
                left = Math.min(left, x);
                right = Math.max(right, x);
              }
            }
          }
          return top < 0 ? null : Math.max(bottom - top + 1, right - left + 1) / 2;
        }, png);
        icons.push({ name, size });
      }
      await page.evaluate(() => { document.documentElement.style.zoom = ""; });
      const rows = await page.evaluate(() => [...document.querySelectorAll(".notes-recent-pages .notes-recent-page")].map((b) => {
        const title = b.getAttribute("aria-label") || "";
        const text = b.innerText.trim();
        return { title, extra: text !== title ? text.replace(title, "").trim() : "" };
      }));
      out.sidebar = { icons, rows };
    } catch (e) {
      await page.evaluate(() => { document.documentElement.style.zoom = ""; }).catch(() => {});
      out.sidebar = { error: clean(e) };
    }
    // Counts shown once: the Skills and Rules titles carry no total (it is on the "All · N" chip).
    out.titles = [];
    for (const screen of ["Skills", "Rules"]) {
      try {
        await nav(page, screen);
        // The total lands in the title only once the list has loaded.
        await page.waitForSelector("main li.skills-list-tile", { timeout: 20000 }).catch(() => {});
        await page.waitForFunction(() => !document.querySelector("main [aria-busy=true]"), null, { timeout: 20000 }).catch(() => {});
        await page.waitForTimeout(500);
        const title = await page.evaluate(() => {
          const h = document.querySelector("main h1, main [role=heading][aria-level='1']");
          return h ? h.innerText.trim() : null;
        });
        out.titles.push({ screen, title });
      } catch (e) {
        out.titles.push({ screen, error: clean(e) });
      }
    }
    // Skills never says "No skills yet" while its lists are still loading: on
    // Skills, a fresh load (a refresh reopens Skills) is watched from its first
    // paint until the tiles show. Loading is "seen" when Skills is open with no tile yet.
    try {
      await nav(page, "Skills");
      await page.addInitScript(() => {
        window.__pcEmpty = false;
        window.__pcLoading = false;
        const watch = () => {
          const m = document.querySelector("main");
          if (!m) return;
          const onSkills = m.querySelector('[data-directory="skills"][aria-selected="true"]');
          if (!onSkills) return;
          if (/No skills yet/i.test(m.innerText || "")) window.__pcEmpty = true;
          if (!m.querySelector("li.skills-list-tile")) window.__pcLoading = true;
        };
        new MutationObserver(watch).observe(document, { subtree: true, childList: true, characterData: true, attributeFilter: ["aria-selected"] });
      });
      await page.reload();
      await page.waitForSelector("main li.skills-list-tile", { timeout: 30000 }).catch(() => {});
      out.skillsLoading = await page.evaluate(() => ({
        emptySeen: !!window.__pcEmpty, loadingSeen: !!window.__pcLoading,
        tiles: document.querySelectorAll("main li.skills-list-tile").length }));
    } catch (e) {
      out.skillsLoading = { error: clean(e) };
    }
  } catch (e) {
    out.error = clean(e);
  } finally {
    await browser.close();
  }
  process.stdout.write(JSON.stringify(out) + "\n");
})();
