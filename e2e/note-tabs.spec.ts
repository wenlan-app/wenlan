// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page, type Locator } from "@playwright/test";
import { openWikiNote, sectionList, showWikiFolders } from "./helpers/wikiWorkspace";
import { createReviewDecisionFixture } from "./fixtures/reviewDecisions";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
async function start(page:Page,keepFirst=true) {
 await page.setViewportSize({width:1280,height:900});
 const errors=collectBrowserErrors(page);
 const runtime=await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders"),delays:{update_page:250}});
 await page.goto("/");await showWikiFolders(page);
  await openWikiNote(page,"Fixture architecture",{preview:!keepFirst});
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
 return {runtime,errors};
}
async function source(editor:Locator) { return editor.evaluate(el=>{const view=(el as any).cmTile?.root?.view;if(!view)throw new Error("Missing editor");return view.state.doc.toString() as string;}); }
async function append(page:Page,text:string) { const editor=page.getByRole("textbox",{name:"Page editor",exact:true});await editor.evaluate(el=>{const view=(el as any).cmTile.root.view;view.dispatch({selection:{anchor:view.state.doc.length}});view.focus();});await page.keyboard.insertText(text);return editor; }
test("files open distinct tabs, deduplicate, and retain saved text when switching",async({page})=>{
 const {runtime,errors}=await start(page);
 await append(page,"\nA saved tab edit.");
  await openWikiNote(page,"Why fixtures stay deterministic");
 await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(2);
 expect(runtime.calls().filter(c=>c.command==="update_page")).toHaveLength(1);
 await openWikiNote(page,"Fixture architecture");
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
 await expect.poll(()=>source(page.getByRole("textbox",{name:"Page editor",exact:true}))).toContain("A saved tab edit.");
 await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(2);
 const tab=page.getByRole("tab",{name:"Fixture architecture",exact:true});await tab.focus();await tab.press("End");await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toBeFocused();
 await page.keyboard.press("Enter");await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
 await page.getByRole("button",{name:"Close Fixture architecture",exact:true}).click();
 await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(1);
 await page.getByRole("button",{name:"Close Why fixtures stay deterministic",exact:true}).click();
 await expect(page.getByRole("tablist")).toHaveCount(0);await expect(page.locator(".wiki-overview")).toBeVisible();
 expect(errors.pageErrors).toEqual([]);expect(errors.consoleErrors).toEqual([]);
});
test("failed save prevents tab switch and closing, with the same live editor",async({page})=>{
 const {runtime}=await start(page);
 await openWikiNote(page,"Why fixtures stay deterministic");
 await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await expect(page.locator(".cm-content")).toContainText("Fixture architecture");
 const editor=await append(page,"\nKeep this unsaved text.");await editor.evaluate(el=>el.setAttribute("data-session","retained"));
 runtime.failNext("update_page","save refused");await page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await expect(page.locator(".page-detail").getByRole("alert")).toBeVisible();
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");await expect(editor).toHaveAttribute("data-session","retained");
 await page.getByRole("button",{name:"Close Fixture architecture",exact:true}).click();
 expect(runtime.calls().filter(c=>c.command==="update_page")).toHaveLength(1);
 await expect(editor).toHaveAttribute("data-session","retained");await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(2);
 await expect.poll(()=>source(editor)).toContain("Keep this unsaved text.");
 await page.getByRole("button",{name:"Retry",exact:true}).click();
 await expect(page.locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 expect(runtime.calls().filter(c=>c.command==="update_page")).toHaveLength(2);
 await page.getByRole("button",{name:"Close Fixture architecture",exact:true}).click();
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveCount(0);await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
});
test("draft tab keeps its identity and title through automatic finalization and switching",async({page})=>{
 const {runtime}=await start(page);
 await openWikiNote(page,"Next experiment");
 await expect(page.getByRole("textbox",{name:"Title",exact:true})).toHaveValue("Next experiment");
 await page.getByRole("textbox",{name:"Title",exact:true}).fill("Edited draft tab");
 await page.getByRole("textbox",{name:"Content",exact:true}).fill("Draft stays available.");
 await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
 await page.getByRole("tab",{name:"Edited draft tab",exact:true}).click();
 await expect(page.getByRole("heading",{level:1,name:"Edited draft tab",exact:true})).toBeVisible();
 const editor=page.getByRole("textbox",{name:"Page editor",exact:true});
 await expect.poll(()=>source(editor)).toContain("Draft stays available.");
 await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(2);
 const publishArgs=runtime.calls().find(call=>call.command==="publish_page_draft")?.args as {id:string;expectedVersion:number}|undefined;
 expect(publishArgs).toMatchObject({id:"page-writing-draft"});
 const saved=await page.evaluate(async id=>{
  const internals=window.__TAURI_INTERNALS__;
  if(!internals)throw new Error("Expected the installed Tauri mock before reading the saved Page");
  return internals.invoke("get_page",{id});
 },publishArgs!.id) as {id:string;version:number;status:string;title:string;content:string};
 expect(saved).toMatchObject({id:publishArgs!.id,status:"active",title:"Edited draft tab",content:"Draft stays available."});
 expect(saved.version).toBe(publishArgs!.expectedVersion+1);
 await expect(page.getByRole("tab",{name:"Edited draft tab",exact:true})).toHaveAttribute("aria-selected","true");
});

test("closing a pending destination does not reopen it after the current save finishes",async({page})=>{
 await start(page);
 await openWikiNote(page,"Why fixtures stay deterministic");
 await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
 const editor=await append(page,"\nSaved while another tab closes.");
 await page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click();
 await page.getByRole("button",{name:"Close Why fixtures stay deterministic",exact:true}).click();
 await expect(page.locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveCount(0);
 await expect.poll(()=>source(editor)).toContain("Saved while another tab closes.");
});


test("Docs keeps its folder tree beside the list and the page, and Home has none (UX-FIND-4)",async({page})=>{
 await page.setViewportSize({width:1280,height:900});
 const errors=collectBrowserErrors(page);
 const runtime=await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders"),localStorage:{"wenlan-wiki-view-mode":"cards"}});
 await page.goto("/");await showWikiFolders(page);
 const reading=page.locator(".wiki-workspace-reading"), tree=sectionList(page,"docs");
 await expect(tree.getByRole("button",{name:"Work",exact:true})).toBeVisible();
 await expect(reading.getByRole("table")).toHaveCount(0);
 await expect(reading.locator(".asset-card, .wiki-folder-lenses")).toHaveCount(0);
 // Docs shows its folder tree beside the list, as in Obsidian.
 const directory=page.locator(".wiki-workspace .wiki-workspace-directory");
 await expect(directory).toBeVisible();await expect(directory.getByText("Work",{exact:true})).toBeVisible();
 await tree.getByRole("button",{name:"Work",exact:true}).click();
 await expect(tree.getByRole("button",{name:"Open Fixture architecture",exact:true})).toBeVisible();
 // The left side itself never lists pages.
 await expect(page.locator(".notes-rail-nav")).not.toContainText("Fixture architecture");await expect(reading.getByTestId("wiki-new-pages")).toHaveCount(0);
 expect(runtime.calls().filter(c=>c.command==="get_page_explicit_browse")).toHaveLength(0);
 await tree.getByRole("button",{name:"Open Fixture architecture",exact:true}).click();
 await expect(reading.locator(".page-detail")).toBeVisible();
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(directory).toBeVisible();
 await page.getByRole("button",{name:"Close Fixture architecture",exact:true}).click();
 // Closing the last page goes Home: recent pages, and no directory beside them.
 await expect(reading.getByRole("heading",{name:"Open a page",exact:true})).toBeVisible();
 await expect(reading.getByRole("table")).toHaveCount(0);
 await expect(reading.locator(".asset-card, .wiki-folder-lenses")).toHaveCount(0);
 await expect(page.locator(".wiki-workspace .wiki-workspace-directory")).toBeHidden();
 await expect(reading.getByText("Fixture architecture",{exact:true})).toHaveCount(1);await expect(reading.getByTestId("wiki-new-pages").getByText("Fixture architecture",{exact:true})).toBeVisible();
 await expect(page.locator(".note-tab-create")).toBeVisible();
 await expect(page.locator(".note-tab-create")).toBeFocused();
 expect(errors.pageErrors).toEqual([]);expect(errors.consoleErrors).toEqual([]);
});


test("tab Plus waits for a successful save and preserves the selected folder", async ({ page }) => {
 const {runtime,errors} = await start(page);
 const editor=await append(page,"\nPreserve before creating a page.");
 await editor.evaluate(el=>el.setAttribute("data-session","plus-retained"));
 runtime.failNext("update_page","save refused");
 await page.locator(".note-tabs").getByRole("button",{name:"New page",exact:true}).click();
 await expect(page.locator(".page-detail").getByRole("alert")).toBeVisible();
 await expect(editor).toHaveAttribute("data-session","plus-retained");
 await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(1);
 await expect.poll(()=>source(editor)).toContain("Preserve before creating a page.");
 await page.getByRole("button",{name:"Retry",exact:true}).click();
 await expect(page.locator('.page-detail .sr-only[role="status"]')).toHaveText("Saved");
 await page.locator(".note-tabs").getByRole("button",{name:"New page",exact:true}).click();
 await expect(page.getByRole("textbox",{name:"Title",exact:true})).toBeFocused();
 await expect(page.getByRole("tablist").getByRole("tab")).toHaveCount(2);
 await page.getByRole("textbox",{name:"Title",exact:true}).fill("New tab page");
 await page.getByRole("textbox",{name:"Content",exact:true}).fill("New page in Work");
 await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 expect(runtime.calls().find(c=>c.command==="create_page_draft")?.args).toEqual(expect.objectContaining({folderPath:"Work"}));
 expect(errors.pageErrors).toEqual([]);expect(errors.consoleErrors).toEqual([]);
});
test("one click previews in a single tab; double-click or an edit keeps it; Back keeps the tree open",async({page})=>{
 const {errors}=await start(page,false);
 const tabs=page.getByRole("tablist").getByRole("tab");
 await openWikiNote(page,"Why fixtures stay deterministic",{preview:true});
 await expect(tabs).toHaveCount(1);
 await expect(tabs.first()).toHaveAccessibleName("Why fixtures stay deterministic");
 await openWikiNote(page,"CJK layout",{preview:true});
 await expect(tabs).toHaveCount(1);
 await expect(tabs.first()).toHaveAccessibleName("CJK layout");
 await tabs.first().dblclick();
 await openWikiNote(page,"Ada Lovelace",{preview:true});
 await expect(tabs).toHaveCount(2);
 await expect(tabs.nth(1)).toHaveAttribute("aria-selected","true");
 // Only a click in the tree or a list previews: opening from search adds a tab and leaves the preview where it is.
 await page.evaluate(async()=>{await window.__TAURI_INTERNALS__?.invoke("plugin:event|emit",{event:"toggle-spotlight",payload:null});});
 const finder=page.getByRole("dialog",{name:"Search",exact:true});
 await expect(finder).toBeVisible();
 await finder.getByText("Fixture architecture",{exact:true}).first().click();
 await expect(tabs).toHaveCount(3);
 await expect(tabs.filter({hasText:"Ada Lovelace"})).toHaveCount(1);
 await page.getByRole("button",{name:"Close Fixture architecture",exact:true}).click();
 await expect(tabs).toHaveCount(2);
 // An edit keeps the preview tab: the next click opens a third tab instead of replacing it.
 await append(page,"\nEdited, so kept.");
 await openWikiNote(page,"Fixture architecture",{preview:true});
 await expect(tabs).toHaveCount(3);
 const before=await page.locator(".notes-list-scroll [aria-expanded=\"true\"]").count();
 await page.getByRole("button",{name:/^Expand /}).first().click();
 const expanded=await page.locator(".notes-list-scroll [aria-expanded=\"true\"]").count();
 expect(expanded).toBeGreaterThan(before);
 await page.getByRole("button",{name:"Back",exact:true}).click();
 await expect(page.locator(".notes-list-scroll [aria-expanded=\"true\"]")).toHaveCount(expanded);
 expect(errors.pageErrors).toEqual([]);
});
test("UX-HOME-8: a refresh reopens the screen, the page and the tabs this browser tab showed",async({page})=>{
 test.setTimeout(60_000);
 const {errors}=await start(page);
 const tabs=page.getByRole("tablist").getByRole("tab"), nav=page.locator(".notes-rail-nav");
 const refresh=async()=>{await page.reload();await expect(page.locator(".wiki-workspace, .notes-rail-nav").first()).toBeVisible();};
 const sameTabs=async(selected?:string)=>{
  await expect(tabs).toHaveCount(2);
  await expect(tabs.nth(0)).toHaveAccessibleName("Fixture architecture");await expect(tabs.nth(1)).toHaveAccessibleName("Why fixtures stay deterministic");
  if(selected)await expect(page.getByRole("tab",{name:selected,exact:true})).toHaveAttribute("aria-selected","true");
 };
 // Another page, in a second tab, then back to the first tab.
 await openWikiNote(page,"Why fixtures stay deterministic");
 await refresh();await sameTabs("Why fixtures stay deterministic");
 await expect(page.locator(".page-detail")).toContainText("Decision: keep review fixtures deterministic.");
 await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
 await refresh();await sameTabs("Fixture architecture");
 // Rules, Skills, Spaces and Settings: each comes back, with the tabs beside it.
 for(const [name,section] of [["Rules","rules"],["Skills","skills"]] as const){
  await nav.getByRole("button",{name,exact:true}).click();await expect(sectionList(page,section)).toBeVisible();
  await refresh();await expect(sectionList(page,section)).toBeVisible();
  await expect(nav.getByRole("button",{name,exact:true})).toHaveAttribute("aria-current","page");await sameTabs();
 }
 await nav.getByRole("button",{name:"Spaces",exact:true}).click();await expect(page.getByRole("heading",{level:1,name:"Spaces",exact:true})).toBeVisible();
 await refresh();await expect(page.getByRole("heading",{level:1,name:"Spaces",exact:true})).toBeVisible();
 await page.locator(".identity-menu-trigger").click();await page.getByRole("menuitem",{name:"Settings",exact:true}).click();const settingsHeading=page.locator("main h1").first();await expect(settingsHeading).toBeVisible();const settingsTitle=await settingsHeading.textContent();
 await refresh();await expect(page.locator("main h1").first()).toHaveText(settingsTitle!);
 // A new page being written: the same draft, not the page read last (the 2026-12-12 report).
 await page.getByRole("button",{name:"Back",exact:true}).click();await expect(tabs).toHaveCount(2);
 await page.locator(".note-tabs").getByRole("button",{name:"New page",exact:true}).click();
 await page.getByRole("textbox",{name:"Title",exact:true}).fill("Written before a refresh");
 await page.getByRole("textbox",{name:"Content",exact:true}).fill("Still here after it.");
 await expect.poll(()=>page.evaluate(()=>sessionStorage.getItem("wenlan:current-view:v1"))).toContain("draftId");
 await refresh();
 await expect(page.getByRole("textbox",{name:"Title",exact:true})).toHaveValue("Written before a refresh");
 await expect(tabs).toHaveCount(3);await expect(tabs.nth(2)).toHaveAttribute("aria-selected","true");
 expect(errors.pageErrors).toEqual([]);
});
