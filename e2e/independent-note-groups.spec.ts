// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page, type Locator } from "@playwright/test";
import { openDocsPage, openWikiNote, sectionList, showWikiFolders } from "./helpers/wikiWorkspace";
import { expectEditorSource } from "./helpers/markdownEditor";
import { createReviewDecisionFixture } from "./fixtures/reviewDecisions";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
const group = (page: Page, id: string) => page.locator(`[data-note-group-id="${id}"]`);
async function start(page: Page, theme = "light", width = 1440) {
 await page.setViewportSize({ width, height: 960 });
 const errors = collectBrowserErrors(page);
 const runtime = await installTauriMock(page, { locale: "en", rawActions: [], fixture: createReviewDecisionFixture("wiki-folders"), delays: { update_page: 250 }, localStorage: { "wenlan-theme": theme } });
 await page.goto("/"); await showWikiFolders(page);
  await openWikiNote(page,"Fixture architecture");
 await expect(group(page,"primary").getByRole("textbox",{name:"Page editor",exact:true})).toBeVisible();
  await openWikiNote(page,"Why fixtures stay deterministic");
 await expect(group(page,"primary").getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
 return { runtime, errors };
}
async function move(page:Page, from="primary") {
 const label=from==="primary"?"Move to right group":"Move to central group";
 await group(page,from).getByRole("tab",{selected:true}).click({button:"right"});
 await page.getByRole("menuitem",{name:label,exact:true}).click();
}
async function append(page:Page, id:string, text:string) {
 const editor=group(page,id).getByRole("textbox",{name:"Page editor",exact:true});
 await editor.evaluate(el=>{const view=(el as any).cmTile.root.view;view.dispatch({selection:{anchor:view.state.doc.length}});view.focus();});
 await page.keyboard.insertText(text);return editor;
}
async function source(editor:Locator) { return editor.evaluate(el=>(el as any).cmTile.root.view.state.doc.toString() as string); }
test("the shared inspector resizes in the active group and cancels without saving", async ({ page }) => {
 const { errors } = await start(page, "light", 2560);
 await move(page);
 const right = group(page, "secondary");
 await right.getByRole("tab", { selected: true }).click();
 await page.getByRole("button", { name: "Info", exact: true }).click();
 const panel = page.locator(".page-info-drawer");
 await expect(panel).toBeVisible();
 const paneWidth = () => panel.evaluate(el => el.getBoundingClientRect().width);
 const preference = (id: string) => page.evaluate(k => localStorage.getItem(k), `wenlan-right-sidebar-v1:${id}`);
 await page.getByTestId("right-sidebar-resize-handle").focus();
 await page.keyboard.press("End");
 await expect.poll(paneWidth).toBe(600);
 const beforeRight = await preference("secondary");
 const box = (await page.getByTestId("right-sidebar-resize-handle").boundingBox())!;
 const x = box.x + box.width / 2, y = box.y + box.height / 2;
 await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + 80, y, { steps: 8 });
 await expect.poll(paneWidth).toBe(520);
 expect(await preference("secondary")).toBe(beforeRight);
 await page.keyboard.press("Escape"); await page.mouse.up();
 await expect.poll(paneWidth).toBe(600);
 await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + 80, y, { steps: 8 }); await page.mouse.up();
 await expect.poll(paneWidth).toBe(520);
 await expect.poll(() => preference("secondary")).not.toBe(beforeRight);
 await page.getByRole("button", { name: "Info", exact: true }).click();
 await expect(panel).toHaveCount(0);
 await right.getByRole("tab", { selected: true }).click();
 await page.getByRole("button", { name: "Info", exact: true }).click();
 await expect.poll(paneWidth).toBe(520);
 expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});
test("independent editors share one focused inspector without losing a moved page",async({page},info)=>{
 const {runtime,errors}=await start(page);
 await move(page);
 await expect(group(page,"secondary").getByRole("textbox",{name:"Page editor",exact:true})).toBeVisible();
 await expect(group(page,"primary").getByRole("tab",{name:"Fixture architecture",exact:true})).toBeVisible();
 const rightEditor=await append(page,"secondary","\nRight group edit remains.");
 await rightEditor.evaluate(el=>el.setAttribute("data-editor-instance","right"));
 await group(page,"primary").getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await page.getByRole("button",{name:"Info",exact:true}).click();
 await expect(page.locator(".page-info-drawer")).toHaveCount(1);
 await group(page,"secondary").getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await expect(page.locator(".page-info-drawer")).toHaveCount(0);
 await expect(page.locator(".page-info-drawer")).toHaveCount(0);
 await page.getByRole("button",{name:"Info",exact:true}).click();
 await expect(page.locator(".page-info-drawer")).toHaveCount(1);
 await expect(rightEditor).toHaveAttribute("data-editor-instance","right");
 await page.getByRole("button",{name:"Info",exact:true}).click();
 await expect.poll(()=>source(rightEditor)).toContain("Right group edit remains.");
 await expect(group(page,"secondary").locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 runtime.failNext("update_page","save refused");
 await append(page,"secondary","\nUnsaved on failed move.");
 await move(page,"secondary");
 await expect(group(page,"secondary").locator(".page-detail").getByRole("alert")).toBeVisible();
 await expect(rightEditor).toHaveAttribute("data-editor-instance","right");
 await expect.poll(()=>source(rightEditor)).toContain("Unsaved on failed move.");
 await group(page,"secondary").getByRole("button",{name:"Retry",exact:true}).click();
 await expect(group(page,"secondary").locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 await page.screenshot({path:info.outputPath("split-notes.png"),fullPage:true});
 await move(page,"secondary");
 await expect(group(page,"secondary")).toHaveCount(0);
 await expect(group(page,"primary").getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
 expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});
test("switching Wiki pages keeps inspector state with the same page and preserves the other editor",async({page},info)=>{
 const {errors}=await start(page,"light",2560);
 await move(page);
 const right=group(page,"secondary"), left=group(page,"primary");
 await right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await page.getByRole("button",{name:"Mind map",exact:true}).click();
 await expect(page.getByRole("region",{name:"Canvas for Why fixtures stay deterministic",exact:true})).toBeVisible();
 const editor=right.locator(".page-detail");
 await editor.evaluate(el=>el.setAttribute("data-editor-instance","right-stays"));
 // Focus the central group before choosing another note from the Docs list.
 await left.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await openWikiNote(page,"Next experiment");
 await expect(left.getByRole("textbox",{name:"Title",exact:true})).toHaveValue("Next experiment");
 await expect(editor).toHaveAttribute("data-editor-instance","right-stays");
 // Next experiment is opened as a draft editor, which has no Wiki inspector toolbar.
 await expect(page.getByRole("button",{name:"Info",exact:true})).toHaveCount(0);
 await left.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await expect(left.getByRole("textbox",{name:"Page editor",exact:true})).toBeVisible();
 await right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await expect(page.getByRole("region",{name:"Canvas for Why fixtures stay deterministic",exact:true})).toBeVisible();
 await page.screenshot({path:info.outputPath("independent-inspectors.png"),fullPage:true});
 expect(errors.pageErrors).toEqual([]);
});
test("a saved draft moves, auto-finalizes, and retains durable content in the right group",async({page})=>{
 await start(page);
 await openWikiNote(page,"Next experiment");
 const left=group(page,"primary");
 await left.getByRole("textbox",{name:"Content",exact:true}).fill("Draft transferred safely.");
 await move(page);
 const right=group(page,"secondary");
 const editor=right.getByRole("textbox",{name:"Page editor",exact:true});
 await expect(editor).toBeVisible();
 await expect(right.locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 await expect.poll(()=>source(editor)).toContain("Draft transferred safely.");
});

test("Back and Forward respect ownership and do not wait for the other group's failed save", async ({page}) => {
 const {runtime}=await start(page);
 await group(page,"primary").getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await move(page); // A now belongs exclusively to the right.
 await expect(group(page,"secondary").getByRole("tab",{name:"Fixture architecture",exact:true})).toBeVisible();
 runtime.failNext("update_page","right save unavailable",4);
 const rightEditor=await append(page,"secondary","\nKeep failed right edit.");
 await expect(group(page,"secondary").locator(".page-detail").getByRole("alert")).toBeVisible();
 // Open an additional central page, then use the shared history buttons.
 await group(page,"primary").getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await openDocsPage(page,null,"Independent research");
 await expect(group(page,"primary").getByRole("tab",{name:"Independent research",exact:true})).toHaveAttribute("aria-selected","true");
 // Back passes the Docs list the page was opened from, then the earlier page.
 await page.getByRole("button",{name:"Back",exact:true}).click();
 await expect(sectionList(page,"docs")).toBeVisible();
 await page.getByRole("button",{name:"Back",exact:true}).click();
 await expect(group(page,"primary").getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
 await page.getByRole("button",{name:"Forward",exact:true}).click();
 await page.getByRole("button",{name:"Forward",exact:true}).click();
 await expect(group(page,"primary").getByRole("tab",{name:"Independent research",exact:true})).toHaveAttribute("aria-selected","true");
 await page.getByRole("button",{name:"Back",exact:true}).click();
 await page.getByRole("button",{name:"Back",exact:true}).click();
 await page.getByRole("button",{name:"Back",exact:true}).click();
 await expect(group(page,"primary").getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveCount(0);
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveCount(1);
 await expect.poll(()=>source(rightEditor)).toContain("Keep failed right edit.");
});

test("Escape in a right draft cannot close or navigate a central draft", async ({page}) => {
 await start(page);
 await openWikiNote(page,"Next experiment");
 await move(page);
 const left=group(page,"primary"),right=group(page,"secondary");
 await left.getByRole("button",{name:"New page",exact:true}).click();
 const title=left.getByRole("textbox",{name:"Title",exact:true});
 await title.fill("Central draft stays");
 await right.getByRole("button",{name:"New page",exact:true}).click();
 const rightTitle=right.getByRole("textbox",{name:"Title",exact:true});
 await rightTitle.fill("Right draft on Escape");
 await right.getByRole("textbox",{name:"Content",exact:true}).fill("Right draft content.");
 await right.getByRole("textbox",{name:"Content",exact:true}).press("Escape");
 await expect(right.getByRole("tab",{name:"Right draft on Escape",exact:true})).toHaveCount(0);
 await expect(right.getByRole("tab",{name:"Next experiment",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(title).toHaveValue("Central draft stays");
 await expectEditorSource(left.getByRole("textbox",{name:"Content",exact:true}),"");
});

test("opening a page owned by the other group requires an explicit action", async ({page}) => {
 await start(page);
 await move(page);
 const left=group(page,"primary"),right=group(page,"secondary");
 // A page picked from the Docs list opens in the group that has focus: the right one.
 await right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await openWikiNote(page,"Independent research");
 await expect(right.getByRole("tab",{name:"Independent research",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(left.getByRole("tab",{name:"Independent research",exact:true})).toHaveCount(0);
 await left.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await openWikiNote(page,"Why fixtures stay deterministic",{preview:true});
 await expect(right.getByRole("tab",{name:"Independent research",exact:true})).toHaveAttribute("aria-selected","true");
 // The central group opened nothing: it still shows the list, with its own tab and no other.
 await expect(sectionList(page,"docs")).toBeVisible();
 await expect(left.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveCount(1);
 await expect(left.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveCount(0);
 await page.getByRole("button",{name:"Show page",exact:true}).click();
 await expect(right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveCount(1);
});

test("a newer right tab choice cancels a pending global graph navigation", async ({page}) => {
 await start(page,"light",2560);
 await move(page);
 const left=group(page,"primary"),right=group(page,"secondary");
 await right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await openWikiNote(page,"Independent research");
 await expect(right.getByRole("tab",{name:"Independent research",exact:true})).toHaveAttribute("aria-selected","true");
 // The central group shows the Docs list; bring its page back to edit it.
 await left.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await page.getByRole("button",{name:"Info",exact:true}).click();
 await append(page,"primary","\nSave before global graph navigation.");
 await right.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await page.locator(".page-info-drawer").getByRole("button",{name:"Open in graph",exact:true}).click();
 await right.getByRole("tab",{name:"Independent research",exact:true}).click();
 await expect(right.getByRole("tab",{name:"Independent research",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(left.locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 await expect(page.locator(".atlas-view")).toHaveCount(0);
});
