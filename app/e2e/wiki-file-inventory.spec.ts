// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "@playwright/test";
import { docsTree, openDocsFolder, openMore, openSection, showWikiFolders } from "./helpers/wikiWorkspace";
import { expectEditorSource } from "./helpers/markdownEditor";
import { createReviewDecisionFixture } from "./fixtures/reviewDecisions";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
const labels = {
 en:{folderName:"Folder name",create:"Create",newPage:"New page"},
};
for (const locale of ["en"] as const) for (const width of [1280,375]) {
 test(`real directories and reading workspace/history agree ${locale} ${width}`,async({page})=>{
  const copy=labels[locale]; const errors=collectBrowserErrors(page);
  await page.setViewportSize({width,height:800});
  const runtime=await installTauriMock(page,{locale,rawActions:[],fixture:createReviewDecisionFixture("wiki-folders")});
  await page.goto("/");const tree=await showWikiFolders(page);await expect(page.locator(".wiki-workspace")).toBeVisible();
  // The tree is the one list of folders and pages (UX-FIND-4); a folder opens in place.
  const work=await openDocsFolder(page,"Work");
  await expect(work.getByRole("button",{name:"Research",exact:true})).toBeVisible();
  await expect(tree.getByRole("button",{name:"Open Fixture architecture",exact:true})).toBeVisible();
  await expect(tree.getByRole("button",{name:"Open Why fixtures stay deterministic",exact:true})).toHaveCount(0);
  if(width===1280){
   // The sidebar lists the pages, so the main area has no second list.
   await page.getByRole("button",{name:"All pages",exact:true}).click();
   await expect(page.locator(".section-list-start").getByRole("button",{name:copy.newPage,exact:true})).toBeVisible();
   await expect(page.locator(".section-list-folders")).toBeHidden();
  } else {
   // With the sidebar away, the main area lists them; an empty folder says so.
   await page.keyboard.press("Escape");
   await expect(tree).toBeHidden();
   await page.getByRole("button",{name:"All pages",exact:true}).click();
   await page.locator('.section-list-folders > li[data-folder-path="Empty"] > button').click();
   await expect(page.getByText("This folder has no pages yet.",{exact:true})).toBeVisible();
   await showWikiFolders(page);
  }
  await tree.getByRole("button",{name:"Open Fixture architecture",exact:true}).click();
  const editor=page.locator(".cm-content[contenteditable=true]");
  await expect(editor).toContainText("Fixture architecture");
  // The open page is lit in the list.
  if(width===1280) await expect(tree.locator('[aria-current="page"]')).toHaveText(/Fixture architecture/);
  if(width===375){
   // Opening a page puts the narrow window's sidebar away.
   await expect(tree).toBeHidden();
  }
  // Its tab waits while Rules is open.
  await openSection(page,"rules");
  await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
  await expect(editor).toContainText("Fixture architecture");
  // With its tab closed, the page read last is one click away under Recent.
  await page.getByRole("button",{name:"Close Fixture architecture",exact:true}).click();
  await showWikiFolders(page);
  await page.locator(".notes-rail-nav").getByRole("button",{name:"Fixture architecture",exact:true}).first().click();
  await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
  await openDocsFolder(page,"Empty");
  await tree.getByRole("button",{name:"Empty",exact:true}).hover();
  await tree.getByRole("button",{name:"More actions for Empty",exact:true}).click();
  await page.getByRole("menuitem",{name:"New folder inside",exact:true}).click();
  await expect(tree.getByRole("textbox",{name:copy.folderName,exact:true})).toBeFocused();
  await tree.getByRole("textbox",{name:copy.folderName,exact:true}).fill("New child");
  await tree.getByRole("button",{name:copy.create,exact:true}).click();
  await expect(tree.getByRole("button",{name:"New child",exact:true})).toBeVisible();
  expect(runtime.calls().filter(call=>call.command==="knowledge_folder_create")).toMatchObject([{args:{parentPath:"Empty",name:"New child"}}]);
  expect(errors.pageErrors).toEqual([]);expect(errors.consoleErrors).toEqual([]);
  expect(await page.locator("body").evaluate(el=>el.scrollWidth<=window.innerWidth)).toBe(true);
 });
}
test("an existing folder-and-Space draft survives reload, then auto-finalizes and moves safely",async({page})=>{
 const errors=collectBrowserErrors(page);
 const runtime=await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders")});
 await page.goto("/");await showWikiFolders(page);await expect(page.locator(".wiki-workspace")).toBeVisible();
 const sidebar=docsTree(page);
 // Seed a previously saved draft with both scopes. The current New-note form
 // inherits Space only from Space-origin creation and no longer edits Space.
 const draftId="page_10000000-0000-4000-8000-000000000001";
 const seeded=await page.evaluate(async id=>{
  const internals=window.__TAURI_INTERNALS__;
  if(!internals)throw new Error("Expected the installed Tauri mock before seeding the saved draft");
  return internals.invoke("create_page_draft",{clientDraftId:id,folderPath:"Work",title:"Folder draft",content:"Initial saved draft content.",space:"Research"});
 },draftId);
 expect(seeded).toMatchObject({id:draftId,status:"draft",folder_path:"Work",space:"Research"});
 await page.reload();await openDocsFolder(page,"Work");
 await sidebar.getByRole("button",{name:"Open Folder draft",exact:true}).click();
 await expect(page.getByRole("textbox",{name:"Title",exact:true})).toHaveValue("Folder draft");
 await expectEditorSource(page.getByRole("textbox",{name:"Content",exact:true}),"Initial saved draft content.");
 await page.getByRole("textbox",{name:"Title",exact:true}).fill("Folder draft after reload");
 await page.getByRole("textbox",{name:"Content",exact:true}).fill("Updated content survives reload and move.");
 await expect.poll(()=>runtime.calls().filter(call=>call.command==="update_page_draft").length).toBe(1);
 await expect.poll(async()=>page.evaluate(async id=>window.__TAURI_INTERNALS__!.invoke("get_page",{id}),draftId)).toMatchObject({id:draftId,status:"draft",version:2,title:"Folder draft after reload",content:"Updated content survives reload and move.",folder_path:"Work",space:"Research"});
 // A refresh reopens the screen it showed: the same draft, with its saved content.
 await page.reload();
 await expect(page.getByRole("textbox",{name:"Title",exact:true})).toHaveValue("Folder draft after reload");
 await expectEditorSource(page.getByRole("textbox",{name:"Content",exact:true}),"Updated content survives reload and move.");
 await openDocsFolder(page,"Work");
 await sidebar.getByRole("button",{name:"Open Fixture architecture",exact:true}).click();
 await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
 await page.getByRole("tab",{name:"Folder draft after reload",exact:true}).click();
 await expect(page.getByRole("heading",{level:1,name:"Folder draft after reload",exact:true})).toBeVisible();
 const published=runtime.calls().find(call=>call.command==="publish_page_draft");
 expect(published?.args).toEqual({id:draftId,expectedVersion:2});
 await expect(page.getByRole("button",{name:"Page actions",exact:true})).toBeVisible();
 await page.getByRole("button",{name:"Page actions",exact:true}).click();
 await page.getByRole("menuitem",{name:"Move to folder",exact:true}).click();
 const dialog=page.getByRole("dialog",{name:"Move to folder",exact:true});
 await dialog.getByRole("combobox",{name:"Destination folder",exact:true}).selectOption("Reading");
 runtime.failNext("page_move","destination collision");
 await dialog.getByRole("button",{name:"Move",exact:true}).click();
 await expect(dialog.getByRole("alert")).toBeVisible();
 await dialog.getByRole("button",{name:"Move",exact:true}).click();
 await expect(dialog).toBeHidden();
 await expect(page.locator(".cm-content[contenteditable=true]")).toContainText("Updated content survives reload and move.");
 await expect(page.locator(".page-detail")).toBeVisible();
 // The moved page is still the open one: its tab is selected and one sidebar row is lit.
 await expect(page.getByRole("tab",{name:"Folder draft after reload",exact:true})).toHaveAttribute("aria-selected","true");
 await expect(page.locator('.notes-rail-nav [aria-current="page"]')).toHaveCount(1);
 const moves=runtime.calls().filter(call=>call.command==="page_move");
 expect(moves).toHaveLength(2);
 expect(moves[0].args).toMatchObject({id:draftId,folderPath:"Reading"});
 expect(moves[1].args).toEqual(moves[0].args);
 const saved=await page.evaluate(async id=>window.__TAURI_INTERNALS__!.invoke("get_page",{id}),draftId);
 expect(saved).toMatchObject({id:draftId,status:"active",space:"Research",content:"Updated content survives reload and move.",storage_path:`Reading/${draftId}.md`});
 // The moved page is listed in its new folder and no longer in the old one.
 await openDocsFolder(page,"Reading");
 await expect(sidebar.getByRole("button",{name:"Open Folder draft after reload",exact:true})).toBeVisible();
 const work=await openDocsFolder(page,"Work");
 await expect(work.getByRole("button",{name:"Open Fixture architecture",exact:true})).toBeVisible();
 await expect(work.getByRole("button",{name:"Open Folder draft after reload",exact:true})).toHaveCount(0);
 expect(errors.pageErrors).toEqual([]);expect(errors.consoleErrors).toEqual([]);
});

test("old daemon keeps every page available and disables unsupported folder operations", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  await installTauriMock(page, { locale: "en", rawActions: [], fixture: createReviewDecisionFixture("wiki-folders"), failures: [{command:"knowledge_folders_list",message:"Unknown command",times:100}] });
  await page.goto("/");await showWikiFolders(page);await expect(page.locator(".wiki-workspace")).toBeVisible();
  const sidebar = docsTree(page);
  await expect(sidebar.getByText("Folder browsing is unavailable. All pages are still accessible.")).toBeVisible();
  await page.locator(".wiki-workspace-new").click();
  await expect(page.getByRole("menuitem",{name:/^New folder/})).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(sidebar.getByRole("button",{name:"Work",exact:true})).toHaveCount(0);
  await openMore(sidebar);
  await expect(sidebar.getByRole("button",{name:/Open Independent research/})).toBeVisible();
  await sidebar.getByRole("button",{name:/Open Fixture architecture/}).click();
  await page.getByRole("button",{name:"Page actions",exact:true}).click();
  await page.getByRole("menuitem",{name:"Move to folder",exact:true}).click();
  const dialog = page.getByRole("dialog",{name:"Move to folder",exact:true});
  await expect(dialog.getByRole("status")).toHaveText("Folder browsing is unavailable. All pages are still accessible.");
  await expect(dialog.getByRole("button",{name:"Move",exact:true})).toBeDisabled();
  await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
  await expect(page.locator(".cm-content[contenteditable=true]")).toContainText("Fixture architecture");
  expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});

test("actual file-save failure survives Main navigation and safely replays the same publish", async ({ page }) => {
  const runtime = await installTauriMock(page, { locale: "en", rawActions: [], fixture: createReviewDecisionFixture("wiki-folders"), pageScenario:{projectionPendingOnce:true} });
  await page.goto("/");await showWikiFolders(page);await expect(page.locator(".wiki-workspace")).toBeVisible();
  const sidebar=await openDocsFolder(page,"Work");
  await sidebar.getByRole("button",{name:"Open Fixture architecture",exact:true}).click();
  await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
  await page.locator(".note-tab-create").click();
  await page.getByRole("textbox",{name:"Title",exact:true}).fill("Saved even when folder is unavailable");
  await page.getByRole("textbox",{name:"Content",exact:true}).fill("This page is safely persisted before its file can be written.");
  await expect.poll(()=>runtime.calls().filter(call=>call.command==="create_page_draft").length).toBe(1);
  const created=runtime.calls().find(call=>call.command==="create_page_draft");
  expect(created?.args).toMatchObject({folderPath:"Work",title:"Saved even when folder is unavailable",content:"This page is safely persisted before its file can be written."});
  const draftId=(created?.args as {clientDraftId:string}).clientDraftId;
  await page.getByRole("tab",{name:"Fixture architecture",exact:true}).click();
  await page.getByRole("tab",{name:"Saved even when folder is unavailable",exact:true}).click();
  await expect(page.getByText("Your page is saved, but its file could not be saved in the chosen folder.",{exact:true})).toBeVisible();
  const initial = runtime.calls().find(call=>call.command==="publish_page_draft");
  expect(initial?.args).toMatchObject({id:draftId,expectedVersion:1});
  const args = initial?.args as { id:string;expectedVersion:number };
  const saved = await page.evaluate(async id => {
  const internals = window.__TAURI_INTERNALS__;
  if (!internals) throw new Error("Expected the installed Tauri mock before reading the saved Page");
  return internals.invoke("get_page",{id});
 },args.id);
  expect(saved).toMatchObject({id:args.id,status:"active",storage_path:null,content:"This page is safely persisted before its file can be written."});
  expect(saved).not.toHaveProperty("projection_error");
  await page.getByRole("button",{name:"Retry saving the file",exact:true}).click();
  await expect(page.getByText("Your page is saved, but its file could not be saved in the chosen folder.",{exact:true})).toHaveCount(0);
  const publishes = runtime.calls().filter(call=>call.command==="publish_page_draft");
  expect(publishes).toHaveLength(2); expect(publishes[1].args).toEqual(initial?.args);
  expect(await page.evaluate(async id => {
  const internals = window.__TAURI_INTERNALS__;
  if (!internals) throw new Error("Expected the installed Tauri mock before reading the saved Page");
  return internals.invoke("get_page",{id});
 },args.id)).toMatchObject({id:args.id,version:args.expectedVersion+1,storage_path:`Work/${args.id}.md`});
});

test("the sidebar says it is loading, then lists the pages, with the open page kept", async ({ page }) => {
  await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders"),preserveLocalStorage:true});
  await page.goto("/");
  const work=await openDocsFolder(page,"Work");
  await work.getByRole("button",{name:"Open Fixture architecture",exact:true}).click();
  await expect(page.locator(".cm-content[contenteditable=true]")).toContainText("Fixture architecture");
  await page.addInitScript(()=>{
    // Hold the list of pages back until the test lets it go.
    const waiting=new Promise<void>(done=>{(window as any).__listPages=done;});
    const internals=window.__TAURI_INTERNALS__ as any,invoke=internals.invoke;
    internals.invoke=async(command:string,...rest:unknown[])=>{if(command==="list_pages") await waiting;return invoke(command,...rest);};
  });
  await page.reload();
  const tree=docsTree(page);
  await expect(tree.getByText("Loading pages…")).toBeVisible();
  await page.evaluate(()=>(window as any).__listPages());
  await expect(tree.getByRole("button",{name:"Open Fixture architecture",exact:true})).toBeVisible();
  await expect(page.getByRole("tab",{name:"Fixture architecture",exact:true})).toHaveAttribute("aria-selected","true");
});

test("browsing folders in the Docs tree keeps a page open beside it in the same editor session", async ({ page }) => {
  await page.setViewportSize({width:1440,height:900});
  await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders")});
  await page.goto("/");
  let list=await openDocsFolder(page,"Work");
  await list.getByRole("button",{name:"Open Fixture architecture",exact:true}).click();
  list=await openDocsFolder(page,"Work/Research");
  await list.getByRole("button",{name:"Open Why fixtures stay deterministic",exact:true}).click();
  await page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true}).click({button:"right"});
  await page.getByRole("menuitem",{name:"Move to right group",exact:true}).click();
  const right=page.locator('.note-group-frame[data-note-group-id="secondary"]');
  const editor=right.locator(".cm-content[contenteditable=true]");
  await expect(editor).toContainText("Decision: keep review fixtures deterministic.");
  await editor.evaluate(el=>el.setAttribute("data-session-proof","same"));
  // Going through folders in the tree never replaces the editor beside it.
  list=await openDocsFolder(page,"Work");
  await expect(list.getByRole("button",{name:"Open Fixture architecture",exact:true})).toBeVisible();
  await expect(editor).toHaveAttribute("data-session-proof","same");
});

test("Cmd-click adds a tab beside the open page, and the middle button closes one", async ({ page }) => {
  await page.setViewportSize({width:1280,height:900});
  await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders")});
  await page.goto("/");const tree=await showWikiFolders(page);
  await tree.getByRole("button",{name:"Work",exact:true}).click();
  const row=tree.getByRole("button",{name:"Open Fixture architecture",exact:true});
  // As close as in Notion and Obsidian; the row's hidden buttons open up for the keyboard.
  expect((await row.boundingBox())!.height).toBe(30);
  const research=tree.locator('li[data-folder-path="Work/Research"]');
  const actions=research.getByRole("button",{name:"More actions for Research",exact:true});
  expect((await actions.boundingBox())!.width).toBeLessThan(2);
  await research.getByRole("button",{name:"Research",exact:true}).focus();
  await page.keyboard.press("Tab");
  await expect(actions).toBeFocused();
  expect((await actions.boundingBox())!.width).toBe(24);
  await row.click();
  await tree.locator('li[data-folder-path="Work/Research"]').getByRole("button",{name:"Research",exact:true}).click();
  const architecture=page.getByRole("tab",{name:"Fixture architecture",exact:true});
  const why=page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true});
  await tree.getByRole("button",{name:"Open Why fixtures stay deterministic",exact:true}).click({modifiers:["Meta"]});
  await expect(why).toHaveAttribute("aria-selected","true");
  await expect(architecture).toBeVisible();
  // A kept tab: the next plain click does not take its place.
  await expect(page.locator('.note-tab[data-active="true"]')).not.toHaveAttribute("data-preview","true");
  await why.click({button:"middle"});
  await expect(why).toHaveCount(0);
  await expect(architecture).toHaveAttribute("aria-selected","true");
});

test("a folder opens from the keyboard and lists its pages in place", async ({ page }) => {
  await page.setViewportSize({width:1280,height:900});
  await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders")});
  await page.goto("/");const tree=await showWikiFolders(page);
  const work=tree.getByRole("button",{name:"Work",exact:true});await work.focus();await work.press("Enter");
  await expect(tree.getByRole("button",{name:"Open Fixture architecture",exact:true})).toBeVisible();
  await tree.locator('li[data-folder-path="Work/Research"]').getByRole("button",{name:"Research",exact:true}).click();
  await tree.getByRole("button",{name:"Open Why fixtures stay deterministic",exact:true}).click();
  await expect(page.getByRole("tab",{name:"Why fixtures stay deterministic",exact:true})).toHaveAttribute("aria-selected","true");
  await expect(page.locator(".cm-content")).toContainText("Decision: keep review fixtures deterministic.");
});
test("a folder is renamed and deleted, a page dragged into it and back, and the column made wider",async({page})=>{
 const errors=collectBrowserErrors(page);
 await page.setViewportSize({width:1280,height:800});
 const runtime=await installTauriMock(page,{locale:"en",rawActions:[],fixture:createReviewDecisionFixture("wiki-folders")});
 await page.goto("/");const tree=await showWikiFolders(page);
 await openDocsFolder(page,"Work");
 const folder=(name:string)=>tree.getByRole("button",{name,exact:true});
 const row=tree.getByRole("button",{name:"Open Fixture architecture",exact:true});
 // Drag onto a folder, then Undo.
 await row.dragTo(folder("Empty"));
 await expect(page.getByText("Moved to Empty",{exact:true})).toBeVisible();
 await expect(tree.locator('li[data-folder-path="Work"] ul').getByRole("button",{name:"Open Fixture architecture",exact:true})).toHaveCount(0);
 await page.getByRole("button",{name:"Undo",exact:true}).click();
 await expect(row).toBeVisible();
 expect(runtime.calls().filter(call=>call.command==="page_move")).toMatchObject([{args:{folderPath:"Empty"}},{args:{folderPath:"Work"}}]);
 // Rename in the row; the open folder stays open with its page.
 await row.click();
 await folder("Work").click({button:"right"});
 await page.getByRole("menuitem",{name:"Rename",exact:true}).click();
 const name=tree.getByRole("textbox",{name:"Folder name",exact:true});
 await name.fill("Empty");await name.press("Enter");
 await expect(tree.getByRole("alert")).toHaveText("“Empty” is already there. Pick another name.");
 await name.fill("Projects");await name.press("Enter");
 await expect(folder("Projects")).toBeFocused();
 await expect(row).toBeVisible();
 // An empty folder goes at once; one with pages asks, and its pages are archived.
 await folder("Empty").click({button:"right"});
 await page.getByRole("menuitem",{name:"Delete folder",exact:true}).click();
 await expect(folder("Empty")).toHaveCount(0);
 await folder("Projects").click({button:"right"});
 await page.getByRole("menuitem",{name:"Delete folder",exact:true}).click();
 const ask=page.getByRole("alertdialog").or(page.getByRole("dialog"));
 await expect(ask).toContainText("Delete “Projects”?");
 await ask.getByRole("button",{name:"Delete folder",exact:true}).click();
 await expect(folder("Projects")).toHaveCount(0);
 await expect(row).toHaveCount(0);
 // The sidebar follows the mouse and keeps its width.
 const column=page.locator(".notes-workspace-sidebar");
 const edge=page.getByRole("separator",{name:"Resize sidebar",exact:true});
 const before=(await column.boundingBox())!.width;
 const box=(await edge.boundingBox())!;
 await page.mouse.move(box.x+box.width/2,box.y+box.height/2);await page.mouse.down();
 await page.mouse.move(box.x+box.width/2+80,box.y+box.height/2,{steps:4});await page.mouse.up();
 expect((await column.boundingBox())!.width).toBeCloseTo(before+80,0);
 expect(errors.pageErrors).toEqual([]);expect(errors.consoleErrors).toEqual([]);
});
