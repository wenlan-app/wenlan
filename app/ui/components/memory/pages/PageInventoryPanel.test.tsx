import { setExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { readPinnedPages } from "../navigation/pinnedPages";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Toaster } from "sonner";
import { i18n } from "../../../i18n";
import { archivePage, deletePage, discardPageDraft, getPage, knowledgeFoldersList, knowledgeFolderCreate, knowledgeFolderRename, knowledgeFolderDelete, pageMove, pageSetSpace, type KnowledgeFolder, type Page, type SharedStatus } from "../../../lib/tauri";
import { PageInventoryPanel, clearTreePlaces } from "./PageInventoryPanel";
import { canDragBetween, undoPageMove } from "./movePage";
import { WikiWorkspace } from "./WikiWorkspace";
import { SectionListPage } from "./SectionListPage";
import { TeamAccessProvider, teamAccessFor } from "../../../web/teamAccess";
const { active, drafts } = vi.hoisted(() => ({ active:vi.fn(), drafts:vi.fn() }));
vi.mock("./listAllPages", async original => ({ ...await original<typeof import("./listAllPages")>(), EXPLICIT_BROWSE_QUERY_POLICY:{},listAllActivePages:active,listAllDraftPages:drafts,listAllActivePagesExplicitBrowse:active,listAllDraftPagesExplicitBrowse:drafts,listAllArchivedPagesExplicitBrowse:vi.fn().mockResolvedValue([]) }));
vi.mock("../../../lib/tauri", async original => ({...await original<typeof import("../../../lib/tauri")>(),getSpaceFolders:vi.fn().mockResolvedValue(null),listSpaces:vi.fn().mockResolvedValue([{name:"Work",suggested:false}]),knowledgeFoldersList:vi.fn(),knowledgeFolderCreate:vi.fn(),knowledgeFolderRename:vi.fn(),knowledgeFolderDelete:vi.fn(),pageMove:vi.fn(),pageSetSpace:vi.fn(),listShares:vi.fn().mockResolvedValue([]),archivePage:vi.fn(),deletePage:vi.fn(),discardPageDraft:vi.fn(),getPage:vi.fn()}));
const page = (id:string, overrides:Partial<Page>={}):Page => ({id,title:id,summary:null,content:"",entity_id:null,domain:null,source_memory_ids:[],version:1,status:"active",created_at:"2026-07-16",last_modified:"2026-07-16",last_compiled:"2026-07-16",...overrides});
function setup(props:Partial<React.ComponentProps<typeof PageInventoryPanel>>={}) { const client=new QueryClient({defaultOptions:{queries:{retry:false}}});return render(<QueryClientProvider client={client}><PageInventoryPanel onBrowse={vi.fn()} onOpenPage={vi.fn()} onOpenDraft={vi.fn()} {...props}/></QueryClientProvider>); }
beforeEach(async () => { clearTreePlaces();await i18n.changeLanguage("en");active.mockReset().mockResolvedValue([page("Direct",{storage_path:"Work/direct.md"}),page("Nested",{storage_path:"Work/Research/nested.md"}),page("Legacy")]);drafts.mockReset().mockResolvedValue([]);vi.mocked(knowledgeFoldersList).mockReset().mockResolvedValue({folders:[{path:"Work",name:"Work",parent_path:""},{path:"Work/Research",name:"Research",parent_path:"Work"},{path:"Empty",name:"Empty",parent_path:""}],truncated:false});vi.mocked(knowledgeFolderCreate).mockReset();vi.mocked(archivePage).mockReset().mockResolvedValue();vi.mocked(deletePage).mockReset().mockResolvedValue();vi.mocked(discardPageDraft).mockReset().mockResolvedValue();vi.mocked(getPage).mockReset();});
describe("folder tree",()=>{
 it("keeps the Space prompt in the main area and lists loose pages in the tree", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const handlers = { onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn() };
  render(<QueryClientProvider client={client}>
    <WikiWorkspace browsing onBrowse={vi.fn()} {...handlers}>
      <SectionListPage section="docs" onBrowseFolder={vi.fn()} onOpenPageId={vi.fn()} {...handlers} />
    </WikiWorkspace>
  </QueryClientProvider>);
  const docs = screen.getByTestId("section-list");
  const tree = screen.getByRole("group", { name: "Folders" });
  await within(tree).findByRole("button", { name: "Work" });
  expect(docs).toContainElement(await screen.findByRole("group", { name: "Organize pages by Space?" }));
  expect(within(tree).getByRole("button", { name: "Open Legacy" })).toBeInTheDocument();
  const filter = screen.getByRole("searchbox", { name: "Filter pages" });
  fireEvent.change(filter, { target: { value: "Legacy" } });
  expect(within(tree).getByRole("button", { name: "Open Legacy" })).toBeInTheDocument();
  fireEvent.change(filter, { target: { value: "" } });
  expect(within(tree).getByRole("button", { name: "Open Legacy" })).toBeInTheDocument();
 });
 it("expands files from folder names without navigating the reading pane",async()=>{const onBrowse=vi.fn(),onOpenPage=vi.fn();setup({fileTree:true,browsing:true,onBrowse,onOpenPage});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"Work"}));expect(screen.getByRole("button",{name:"Open Direct"})).toBeInTheDocument();expect(screen.queryByRole("button",{name:"Open Nested"})).not.toBeInTheDocument();expect(screen.queryByRole("button",{name:"All pages"})).not.toBeInTheDocument();await user.click(screen.getByRole("button",{name:"Open Direct"}));expect(onOpenPage).toHaveBeenCalledWith(expect.objectContaining({id:"Direct"}));expect(onBrowse).not.toHaveBeenCalled();});
 it("opens a page in a new tab with Cmd-click, Ctrl-click, the middle button and its menu", async () => {
  const onOpenPage = vi.fn();
  setup({ fileTree: true, onOpenPage });
  const row = await screen.findByRole("button", { name: "Open Legacy" });
  const newTab = [expect.objectContaining({ id: "Legacy" }), true];
  fireEvent.click(row, { metaKey: true });
  fireEvent.click(row, { ctrlKey: true });
  fireEvent(row, new MouseEvent("auxclick", { button: 1, bubbles: true }));
  fireEvent.contextMenu(row);
  await userEvent.setup().click(screen.getByRole("menuitem", { name: "Open in new tab" }));
  expect(onOpenPage.mock.calls).toEqual([newTab, newTab, newTab, newTab]);
 });
 it("leaves Ctrl-click to the menu on a Mac", async () => {
  const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
  const onOpenPage = vi.fn();
  setup({ fileTree: true, onOpenPage });
  fireEvent.click(await screen.findByRole("button", { name: "Open Legacy" }), { ctrlKey: true });
  expect(onOpenPage).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ id: "Legacy" }));
  agent.mockRestore();
 });
 it("opens a draft with the middle button too", async () => {
  drafts.mockResolvedValue([page("Draft", { status: "draft", space: "Personal" })]);
  const onOpenDraft = vi.fn();
  setup({ fileTree: true, onOpenDraft });
  fireEvent(await screen.findByRole("button", { name: "Open Draft" }), new MouseEvent("auxclick", { button: 1, bubbles: true }));
  expect(onOpenDraft).toHaveBeenCalledExactlyOnceWith("Draft", "Personal");
 });
 it("lists folders A to Z whatever their capitals, 2 before 10", async () => {
  const names = ["Zoo", "apple", "Part 10", "part 2"];
  vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: names.map(name => ({ path: name, name, parent_path: "" })), truncated: false });
  setup({ fileTree: true });
  await screen.findByRole("button", { name: "Zoo" });
  expect([...document.querySelectorAll(".notes-inventory-scope")].map(row => row.textContent)).toEqual(["apple", "part 2", "Part 10", "Zoo"]);
 });
 it("keeps open folders when the tree is shown again, but only for the same tree and scope",async()=>{const first=setup({fileTree:true,inventoryScope:"folder:Place"});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"Expand Work"}));expect(screen.getByRole("button",{name:"Open Direct"})).toBeInTheDocument();first.unmount();setup({fileTree:true,inventoryScope:"folder:Place"});expect(await screen.findByRole("button",{name:"Open Direct"})).toBeInTheDocument();cleanup();setup({fileTree:true,inventoryScope:"folder:Other"});await screen.findByRole("button",{name:"Expand Work"});expect(screen.queryByRole("button",{name:"Open Direct"})).not.toBeInTheDocument();cleanup();setup({inventoryScope:"folder:Place"});await screen.findByRole("button",{name:"Work"});expect(screen.queryByRole("button",{name:"Open Direct"})).not.toBeInTheDocument();});
 it("collapses the selected folder without clearing the open page",async()=>{const onBrowse=vi.fn();setup({fileTree:true,currentPageId:"Direct",onBrowse});const user=userEvent.setup();const note=await screen.findByRole("button",{name:"Open Direct"});expect(note).toHaveAttribute("aria-current","page");await user.click(screen.getByRole("button",{name:"Work"}));expect(screen.queryByRole("button",{name:"Open Direct"})).not.toBeInTheDocument();expect(onBrowse).not.toHaveBeenCalled();});
 it("does not offer a fake disclosure for an empty directory",async()=>{setup({fileTree:true,inventoryScope:"folder:Empty"});const leaf=await screen.findByRole("button",{name:"Empty"});expect(screen.queryByRole("button",{name:"Expand Empty"})).not.toBeInTheDocument();expect(leaf.closest("li")?.querySelector("ul")).toBeNull();});
 it("supports keyboard disclosure and nested files",async()=>{setup({fileTree:true});const user=userEvent.setup();const expand=await screen.findByRole("button",{name:"Expand Work"});expand.focus();await user.keyboard("{Enter}");await user.click(screen.getByRole("button",{name:"Research"}));expect(screen.getByRole("button",{name:"Open Nested"})).toBeInTheDocument();await user.click(screen.getByRole("button",{name:"Collapse Work"}));expect(screen.queryByRole("button",{name:"Open Nested"})).not.toBeInTheDocument();});
 it("keeps legacy page children expandable in the non-folder-only inventory",async()=>{setup({browsing:false});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"Expand Work"}));expect(screen.getByRole("button",{name:"Open Direct"})).toBeInTheDocument();});
 it("filters the tree by title, opens the folders above a match, and restores it on Escape",async()=>{active.mockResolvedValue([page("Direct",{storage_path:"Work/direct.md"}),page("Nested 笔记",{storage_path:"Work/Research/nested.md"}),page("Legacy")]);setup({fileTree:true});const user=userEvent.setup();const box=await screen.findByRole("searchbox",{name:"Filter pages"});await user.click(await screen.findByRole("button",{name:"Expand Work"}));expect(screen.getByRole("button",{name:"Open Direct"})).toBeInTheDocument();await user.type(box,"笔记 NESTED");expect(screen.getByRole("button",{name:"Open Nested 笔记"})).toBeInTheDocument();expect(screen.getByRole("button",{name:"Collapse Research"})).toBeInTheDocument();expect(screen.queryByRole("button",{name:"Open Direct"})).not.toBeInTheDocument();expect(screen.queryByRole("button",{name:"Empty"})).not.toBeInTheDocument();expect(screen.queryByRole("button",{name:"Open Legacy"})).not.toBeInTheDocument();await user.clear(box);await user.type(box,"zzz");expect(screen.getByText("Nothing matches.")).toBeInTheDocument();await user.keyboard("{Escape}");expect(box).toHaveValue("");expect(screen.queryByText("Nothing matches.")).not.toBeInTheDocument();expect(screen.getByRole("button",{name:"Open Direct"})).toBeInTheDocument();expect(screen.queryByRole("button",{name:"Open Nested 笔记"})).not.toBeInTheDocument();expect(screen.getByRole("button",{name:"Open Legacy"})).toBeInTheDocument();});
 it("exposes root and legacy files directly without an All pages scope row",async()=>{active.mockResolvedValue([page("Root page",{storage_path:"root-note.md"}),page("Legacy"),page("Orphan",{folder_path:"Missing"})]);setup({fileTree:true});expect(await screen.findByRole("button",{name:"Open Root page"})).toBeInTheDocument();expect(screen.getByRole("button",{name:"Open Legacy"})).toBeInTheDocument();expect(screen.getByRole("button",{name:"Open Orphan"})).toBeInTheDocument();expect(screen.queryByRole("button",{name:"Top level"})).not.toBeInTheDocument();});
 it("lists every root page, including pages distilled about an entity, and leaves out entity shadow pages",async()=>{
  const notes=Array.from({length:60},(_,index)=>page(`Page ${index}`,{storage_path:`note-${index}.md`,creation_kind:"distilled",...(index%3===0?{entity_id:`ent_${index}`}:{})}));
  active.mockResolvedValue([...notes,page("Shadow",{entity_id:"ent_0",creation_kind:"entity"})]);
  vi.mocked(knowledgeFoldersList).mockResolvedValue({folders:[],truncated:false});
  const onNoteCountChange=vi.fn();
  setup({fileTree:true,onNoteCountChange});
  expect(await screen.findByRole("button",{name:"Open Page 59"})).toBeInTheDocument();
  expect(screen.getAllByRole("button",{name:/^Open Page \d+$/})).toHaveLength(60);
  expect(screen.getByRole("button",{name:"Open Page 0"})).toBeInTheDocument();
  expect(screen.queryByRole("button",{name:"Open Shadow"})).not.toBeInTheDocument();
  expect(onNoteCountChange).toHaveBeenLastCalledWith(60);
  // Pages without folders need no "no pages" line above them.
  expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
 });
 it("offers New folder in the header New menu after an empty folder list loads", async () => {
  active.mockResolvedValue([]);
  vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><WikiWorkspace inventoryMode="folders" onBrowse={vi.fn()} onCreatePage={vi.fn()} onOpenDraft={vi.fn()} onOpenPage={vi.fn()}><textarea /></WikiWorkspace></QueryClientProvider>);
  // The empty tree stays quiet: the main pane says "No pages yet" once.
  const newMenu = await screen.findByRole("button", { name: "New page or folder" });
  expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
  fireEvent.click(newMenu);
  await waitFor(() => expect(screen.getByRole("menuitem", { name: "New folder" })).toHaveAttribute("aria-disabled", "false"));
  expect(screen.queryByRole("button", { name: "New folder" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "New folder in Folders" })).not.toBeInTheDocument();
 });
 it("the header creates at the root after stale selection and returns focus on cancellation", async () => {
  vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><WikiWorkspace inventoryMode="folders" inventoryScope="folder:Work" onBrowse={vi.fn()} onCreatePage={vi.fn()} onOpenDraft={vi.fn()} onOpenPage={vi.fn()}><textarea /></WikiWorkspace></QueryClientProvider>);
  const action = screen.getByRole("button", { name: "New page or folder" });
  const user = userEvent.setup(); await user.click(action);
  const item = screen.getByRole("menuitem", { name: "New folder" });
  await waitFor(() => expect(item).toHaveAttribute("aria-disabled", "false"));
  await user.click(item);
  expect(await screen.findByRole("textbox", { name: "Folder name" })).toHaveFocus();
  expect(screen.getByText("Create in Folders")).toBeInTheDocument();
  await user.keyboard("{Escape}");
  await waitFor(() => expect(action).toHaveFocus());
  expect(knowledgeFolderCreate).not.toHaveBeenCalled();
 });
 it("creates under the selected tree folder and keeps an error retry in place",async()=>{vi.mocked(knowledgeFolderCreate).mockRejectedValueOnce(new Error("collision")).mockResolvedValueOnce({path:"Work/New"});const onBrowse=vi.fn();setup({fileTree:true,browsing:true,onBrowse});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"Work"}));await user.click(screen.getByRole("button",{name:"New folder in Work"}));expect(screen.getByText("Create in Work")).toBeInTheDocument();const name=screen.getByRole("textbox",{name:"Folder name"});await user.type(name,"New");await user.click(screen.getByRole("button",{name:"Create"}));expect(await screen.findByRole("alert")).toHaveTextContent("couldn't be created");expect(name).toHaveValue("New");expect(knowledgeFolderCreate).toHaveBeenCalledWith("Work","New");vi.mocked(knowledgeFoldersList).mockResolvedValue({folders:[{path:"Work",name:"Work",parent_path:""},{path:"Work/Research",name:"Research",parent_path:"Work"},{path:"Empty",name:"Empty",parent_path:""},{path:"Work/New",name:"New",parent_path:"Work"}],truncated:false});await user.click(screen.getByRole("button",{name:"Create"}));await waitFor(()=>expect(knowledgeFolderCreate).toHaveBeenCalledTimes(2));expect(knowledgeFolderCreate).toHaveBeenLastCalledWith("Work","New");expect(onBrowse).not.toHaveBeenCalled();expect(await screen.findByRole("button",{name:"New"})).toBeInTheDocument();});
 it("selects actual directories without duplicate page list while browsing",async()=>{const onBrowse=vi.fn();setup({browsing:true,inventoryScope:"folder:Work",onBrowse});await screen.findByRole("button",{name:"Work"});expect(screen.queryByRole("button",{name:"Open Direct"})).not.toBeInTheDocument();expect(screen.getByRole("button",{name:"Work"})).toHaveAttribute("aria-current","page");await userEvent.setup().click(screen.getByRole("button",{name:"Research"}));expect(onBrowse).toHaveBeenCalledWith("folder:Work/Research");expect(screen.queryByText("Other pages")).not.toBeInTheDocument();});
 it("expands selected page directory and preserves draft Space",async()=>{drafts.mockResolvedValue([page("Draft",{status:"draft",folder_path:"Work",space:"Personal"})]);const onOpenDraft=vi.fn();setup({fileTree:true,currentPageId:"Draft",onOpenDraft});await screen.findByRole("button",{name:"Open Draft"});expect(screen.queryByRole("button",{name:"Open Nested"})).not.toBeInTheDocument();await userEvent.setup().click(screen.getByRole("button",{name:"Open Draft"}));expect(onOpenDraft).toHaveBeenCalledWith("Draft","Personal");});
 it("reveals ancestors of a pending draft before inventory resolves",async()=>{drafts.mockResolvedValue([]);setup({currentPageId:"draft-pending",currentFolderPath:"Work/Research",fileTree:true});await screen.findByRole("button",{name:"Research"});expect(screen.getByRole("button",{name:"Collapse Work"})).toHaveAttribute("aria-expanded","true");});
 it("creates an empty child directory and immediately selects its real response",async()=>{vi.mocked(knowledgeFolderCreate).mockResolvedValue({path:"Work/New"});const onBrowse=vi.fn();setup({inventoryScope:"folder:Work",browsing:true,onBrowse});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"New folder"}));await user.type(screen.getByRole("textbox",{name:"Folder name"}),"New");await user.click(screen.getByRole("button",{name:"Create"}));await waitFor(()=>expect(onBrowse).toHaveBeenCalledWith("folder:Work/New"));expect(knowledgeFolderCreate).toHaveBeenCalledWith("Work","New");});
 it("creates a Page in the selected folder",async()=>{const onCreatePage=vi.fn();setup({inventoryScope:"folder:Work",onCreatePage});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"New page"}));expect(onCreatePage).toHaveBeenCalledWith("Work");});
 it("keeps New page available without a folder selection when folder listing is unavailable",async()=>{vi.mocked(knowledgeFoldersList).mockRejectedValue(new Error("unknown command"));const onCreatePage=vi.fn();setup({onCreatePage});const user=userEvent.setup();await screen.findByText("Folder browsing is unavailable. All pages are still accessible.");const createPage=screen.getByRole("button",{name:"New page"});expect(createPage).toBeEnabled();await user.click(createPage);expect(onCreatePage).toHaveBeenCalledWith();});
 it("keeps folder creation errors visible and retries without navigating",async()=>{vi.mocked(knowledgeFolderCreate).mockRejectedValue(new Error("collision"));const onBrowse=vi.fn();setup({browsing:true,onBrowse});const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"New folder"}));await user.type(screen.getByRole("textbox",{name:"Folder name"}),"New");await user.click(screen.getByRole("button",{name:"Create"}));expect(await screen.findByRole("alert")).toHaveTextContent("couldn't be created");expect(onBrowse).not.toHaveBeenCalled();expect(screen.getByRole("textbox",{name:"Folder name"})).toHaveValue("New");});
 it("keeps global title/path search explicit and legacy pages available",async()=>{setup({browsing:true});await screen.findByRole("button",{name:"Work"});await userEvent.setup().type(screen.getByRole("searchbox",{name:"Search all pages"}),"legacy");expect(screen.getByRole("button",{name:"Open Legacy"})).toBeInTheDocument();expect(screen.queryByRole("button",{name:"Open Direct"})).not.toBeInTheDocument();});
 it("disables unsupported folders while all pages remain accessible",async()=>{vi.mocked(knowledgeFoldersList).mockRejectedValue(new Error("unknown command"));setup({browsing:true});await screen.findByText("Folder browsing is unavailable. All pages are still accessible.");expect(screen.getByRole("button",{name:"New folder"})).toBeDisabled();expect(screen.getByRole("button",{name:"All pages"})).toBeEnabled();expect(screen.queryByRole("button",{name:"Work"})).not.toBeInTheDocument();});
});
describe("page deletion",()=>{
 const openDirect=async()=>{const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"Work"}));return {user,row:screen.getByRole("button",{name:"Open Direct"})};};
 it("right-clicking a page opens the page menu instead of the folder menu",async()=>{setup({fileTree:true});const {user,row}=await openDirect();expect(row).toHaveAttribute("title");await user.pointer({keys:"[MouseRight]",target:row});const menu=await screen.findByRole("menu");expect(row).not.toHaveAttribute("title");expect(within(menu).getAllByRole("menuitem").map(item=>item.textContent)).toEqual(["Open","Open in new tab","Star","Archive page","Delete page"]);expect(within(menu).queryByRole("menuitem",{name:/New folder in/})).not.toBeInTheDocument();expect(within(menu).getByRole("menuitem",{name:"Open"})).toHaveFocus();});
 it("archive takes an active page out of the directory without deleting it",async()=>{
  const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);
  const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user,row}=await openDirect();
  await user.pointer({keys:"[MouseRight]",target:row});
  await user.click(await screen.findByRole("menuitem",{name:"Archive page"}));
  await waitFor(()=>expect(archivePage).toHaveBeenCalledWith("Direct"));
  // Archive is not a delete: the host's delete bookkeeping (tab close, Recently used) never runs.
  expect(onDeletePage).not.toHaveBeenCalled();expect(deletePage).not.toHaveBeenCalled();expect(discardPageDraft).not.toHaveBeenCalled();
  expect(confirmSpy).toHaveBeenCalledWith("Archive this page? You can restore it from Archived pages.");
  confirmSpy.mockRestore();
 });
 it("archive is not offered for a draft",async()=>{
  drafts.mockResolvedValue([page("Draft",{status:"draft",folder_path:"Work"})]);setup({fileTree:true});const {user}=await openDirect();
  await user.pointer({keys:"[MouseRight]",target:screen.getByRole("button",{name:"Open Draft"})});
  expect(screen.queryByRole("menuitem",{name:"Archive page"})).not.toBeInTheDocument();
  expect(screen.getByRole("menuitem",{name:"Delete page"})).toBeInTheDocument();
 });
 it("archive delegates an open note to its editor and never bypasses its refusal",async()=>{
  const onArchiveOpenPage=vi.fn().mockResolvedValue(true),onDeletePage=vi.fn();
  const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);
  setup({fileTree:true,onArchiveOpenPage,onDeletePage});const {user,row}=await openDirect();
  await user.pointer({keys:"[MouseRight]",target:row});await user.click(screen.getByRole("menuitem",{name:"Archive page"}));
  await waitFor(()=>expect(onArchiveOpenPage).toHaveBeenCalledWith("Direct"));
  expect(archivePage).not.toHaveBeenCalled();expect(deletePage).not.toHaveBeenCalled();expect(onDeletePage).not.toHaveBeenCalled();expect(confirmSpy).not.toHaveBeenCalled();
  confirmSpy.mockRestore();
 });
 it("archive cancellation restores the invoking row without changing the note",async()=>{
  const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(false);
  setup({fileTree:true});const {user,row}=await openDirect();
  await user.pointer({keys:"[MouseRight]",target:row});await user.click(screen.getByRole("menuitem",{name:"Archive page"}));
  await waitFor(()=>expect(row).toHaveFocus());expect(archivePage).not.toHaveBeenCalled();confirmSpy.mockRestore();
 });
 it("archive transport failure retains the row and does not close its tab",async()=>{
  const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);vi.mocked(archivePage).mockRejectedValueOnce(new Error("offline"));
  const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user,row}=await openDirect();
  await user.pointer({keys:"[MouseRight]",target:row});await user.click(screen.getByRole("menuitem",{name:"Archive page"}));
  await waitFor(()=>expect(row).toHaveFocus());expect(archivePage).toHaveBeenCalledWith("Direct");expect(onDeletePage).not.toHaveBeenCalled();confirmSpy.mockRestore();
 });
 it("UX-FIND-6: right-clicking a page pins it, and again unpins it",async()=>{localStorage.clear();setup({fileTree:true});const {user,row}=await openDirect();
  await user.pointer({keys:"[MouseRight]",target:row});await user.click(screen.getByRole("menuitem",{name:"Star"}));
  expect(readPinnedPages()).toHaveLength(1);
  await user.pointer({keys:"[MouseRight]",target:row});await user.click(screen.getByRole("menuitem",{name:"Unstar"}));
  expect(readPinnedPages()).toEqual([]);});
 it("Open in the page menu opens the page like a click",async()=>{const onOpenPage=vi.fn();setup({fileTree:true,onOpenPage});const {user,row}=await openDirect();await user.pointer({keys:"[MouseRight]",target:row});await user.click(await screen.findByRole("menuitem",{name:"Open"}));expect(onOpenPage).toHaveBeenCalledWith(expect.objectContaining({id:"Direct"}));expect(screen.queryByRole("menu")).not.toBeInTheDocument();});
 it("Delete page confirms, deletes through the page command and tells the host",async()=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user,row}=await openDirect();await user.pointer({keys:"[MouseRight]",target:row});await user.click(await screen.findByRole("menuitem",{name:"Delete page"}));expect(confirmSpy).toHaveBeenCalledWith("Permanently delete this page? This cannot be undone.");await waitFor(()=>expect(onDeletePage).toHaveBeenCalledWith("Direct"));expect(deletePage).toHaveBeenCalledWith("Direct");expect(discardPageDraft).not.toHaveBeenCalled();expect(screen.queryByRole("menu")).not.toBeInTheDocument();confirmSpy.mockRestore();});
 it("keeps the page when the confirmation is declined",async()=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(false);const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user,row}=await openDirect();await user.pointer({keys:"[MouseRight]",target:row});await user.click(await screen.findByRole("menuitem",{name:"Delete page"}));expect(confirmSpy).toHaveBeenCalled();expect(deletePage).not.toHaveBeenCalled();expect(onDeletePage).not.toHaveBeenCalled();confirmSpy.mockRestore();});
 it("does not tell the host when the delete fails",async()=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);vi.mocked(deletePage).mockRejectedValueOnce(new Error("boom"));const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user,row}=await openDirect();row.focus();await user.keyboard("{Delete}");await waitFor(()=>expect(deletePage).toHaveBeenCalledWith("Direct"));expect(onDeletePage).not.toHaveBeenCalled();expect(screen.getByRole("button",{name:"Open Direct"})).toBeInTheDocument();confirmSpy.mockRestore();});
 it.each(["{Delete}","{Backspace}"])("%s on a focused page runs the same confirmed delete",async key=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user,row}=await openDirect();row.focus();await user.keyboard(key);expect(confirmSpy).toHaveBeenCalledWith("Permanently delete this page? This cannot be undone.");await waitFor(()=>expect(onDeletePage).toHaveBeenCalledWith("Direct"));expect(deletePage).toHaveBeenCalledTimes(1);confirmSpy.mockRestore();});
 it("ignores Delete with a modifier and on folder rows",async()=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);setup({fileTree:true});const {user,row}=await openDirect();row.focus();await user.keyboard("{Shift>}{Delete}{/Shift}");screen.getByRole("button",{name:"Work"}).focus();await user.keyboard("{Delete}");expect(confirmSpy).not.toHaveBeenCalled();expect(deletePage).not.toHaveBeenCalled();confirmSpy.mockRestore();});
 it("reads the draft version again when an autosave lands before the discard",async()=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);drafts.mockResolvedValue([page("Draft",{status:"draft",folder_path:"Work",version:2})]);vi.mocked(getPage).mockResolvedValueOnce(page("Draft",{status:"draft",version:5})).mockResolvedValueOnce(page("Draft",{status:"draft",version:6}));vi.mocked(discardPageDraft).mockRejectedValueOnce({code:"draft_version_conflict"});const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user}=await openDirect();await user.pointer({keys:"[MouseRight]",target:screen.getByRole("button",{name:"Open Draft"})});await user.click(await screen.findByRole("menuitem",{name:"Delete page"}));await waitFor(()=>expect(onDeletePage).toHaveBeenCalledWith("Draft"));expect(discardPageDraft).toHaveBeenLastCalledWith({id:"Draft",expectedVersion:6});expect(discardPageDraft).toHaveBeenCalledTimes(2);confirmSpy.mockRestore();});
 it("discards a draft at its latest version instead of deleting a page",async()=>{const confirmSpy=vi.spyOn(window,"confirm").mockReturnValue(true);drafts.mockResolvedValue([page("Draft",{status:"draft",folder_path:"Work",version:2})]);vi.mocked(getPage).mockResolvedValue(page("Draft",{status:"draft",version:5}));const onDeletePage=vi.fn();setup({fileTree:true,onDeletePage});const {user}=await openDirect();await user.pointer({keys:"[MouseRight]",target:screen.getByRole("button",{name:"Open Draft"})});await user.click(await screen.findByRole("menuitem",{name:"Delete page"}));await waitFor(()=>expect(onDeletePage).toHaveBeenCalledWith("Draft"));expect(discardPageDraft).toHaveBeenCalledWith({id:"Draft",expectedVersion:5});expect(deletePage).not.toHaveBeenCalled();confirmSpy.mockRestore();});
 it("right-clicking a folder still shows the folder menu",async()=>{setup({fileTree:true});const user=userEvent.setup();await user.pointer({keys:"[MouseRight]",target:await screen.findByRole("button",{name:"Work"})});const menu=await screen.findByRole("menu");expect(within(menu).getAllByRole("menuitem").map(item=>item.textContent)).toEqual(["New folder in Work","Rename","Delete folder"]);});
 it("renames a folder in its row, keeps a refused name to fix, and Escape leaves it", async () => {
  setup({ fileTree: true });
  const user = userEvent.setup();
  const openRename = async () => {
    fireEvent.contextMenu(await screen.findByRole("button", { name: "Work" }));
    await user.click(screen.getByRole("menuitem", { name: "Rename" }));
    return screen.getByRole("textbox", { name: "Folder name" });
  };
  await user.click(await screen.findByRole("button", { name: "Work" }));
  let field = await openRename();
  expect(field).toHaveFocus();
  await user.type(field, "x{Escape}");
  expect(knowledgeFolderRename).not.toHaveBeenCalled();

  vi.mocked(knowledgeFolderRename).mockRejectedValueOnce(new Error('409: {"error":"no","code":"folder_name_taken"}')).mockResolvedValueOnce({ path: "Job" });
  field = await openRename();
  await user.clear(field);
  await user.type(field, "Empty{Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent("“Empty” is already there. Pick another name.");
  vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ path: "Job", name: "Job", parent_path: "" }], truncated: false });
  active.mockResolvedValue([page("Direct", { storage_path: "Job/direct.md" })]);
  await user.clear(field);
  await user.type(field, "Job{Enter}");
  expect(knowledgeFolderRename).toHaveBeenLastCalledWith("Work", "Job");
  expect(await screen.findByRole("button", { name: "Job" })).toBeInTheDocument();
  // The folder stays open under its new name.
  expect(await screen.findByRole("button", { name: "Open Direct" })).toBeInTheDocument();
 });
 it("moves a page dragged onto a folder", async () => {
  vi.mocked(pageMove).mockReset().mockResolvedValueOnce({ storage_path: "Empty/direct.md" }).mockResolvedValueOnce({ storage_path: "Work/direct.md" });
  setup({ fileTree: true });
  await userEvent.setup().click(await screen.findByRole("button", { name: "Work" }));
  const row = (await screen.findByRole("button", { name: "Open Direct" })).closest("li")!;
  const dataTransfer = { setData: vi.fn(), effectAllowed: "", dropEffect: "" };
  const work = screen.getByRole("button", { name: "Work" });
  const empty = screen.getByRole("button", { name: "Empty" });
  fireEvent.dragStart(row, { dataTransfer });
  // Its own folder takes no drop.
  expect(fireEvent.dragOver(work, { dataTransfer })).toBe(true);
  expect(fireEvent.dragOver(empty, { dataTransfer })).toBe(false);
  expect(empty.closest("[data-drop]")).not.toBeNull();
  fireEvent.drop(empty, { dataTransfer });
  await waitFor(() => expect(pageMove).toHaveBeenCalledExactlyOnceWith("Direct", "Work/direct.md", "Empty", expect.any(String)));
  expect(empty.closest("[data-drop]")).toBeNull();
 });
 it("never drags a page into or out of a place other people or AI tools follow", () => {
  const folder = (path: string, kept_by?: KnowledgeFolder["kept_by"], kept_name?: string): KnowledgeFolder => ({ path, name: path.split("/").pop()!, parent_path: "", kept_by, kept_name });
  const folders = [folder("Plain"), folder("Mine", "space", "Mine"), folder("Mine/Deep"), folder("Shared", "space", "Shared Space"), folder("Acme", "team", "Acme"), folder("Acme/Product", "space", "Product"), folder("Acme/Product/Plans"), folder("Vault", "vault"), folder("Plain/Rules", "section")];
  const shares = [{ kind: "space", target: "Shared Space" }] as SharedStatus[];
  const may = (from: string, to: string, known: SharedStatus[] | undefined = shares) => canDragBetween(folders, known, from, to);
  expect([may("", "Plain"), may("Plain", "Mine/Deep"), may("Mine", ""), may("Acme/Product", "Acme/Product/Plans")]).toEqual([true, true, true, true]);
  expect([may("Plain", "Plain"), may("Plain", "Shared"), may("Shared", ""), may("Mine", "Acme/Product"), may("Acme/Product", "Mine"), may("", "Vault"), may("Plain", "Plain/Rules")]).toEqual(Array(7).fill(false));
  expect(canDragBetween(folders, undefined, "Plain", "Mine")).toBe(false);
  // Its file sits in a plain folder, but others still see the page.
  expect(canDragBetween(folders, shares, "Plain", "Mine", "Shared Space")).toBe(false);
 });
 it("puts an undone drag back into the Space the page was in", async () => {
  const client = new QueryClient();
  vi.mocked(pageMove).mockReset().mockResolvedValue({ storage_path: "direct.md" });
  vi.mocked(getPage).mockReset().mockResolvedValueOnce(page("Direct")).mockResolvedValueOnce(page("Direct", { space: "Mine", version: 4 }));
  await undoPageMove(client, page("Direct"), "Mine/direct.md", "");
  expect(pageMove).toHaveBeenCalledWith("Direct", "Mine/direct.md", "", expect.any(String));
  expect(pageSetSpace).not.toHaveBeenCalled();
  await undoPageMove(client, page("Direct"), "Mine/direct.md", "");
  expect(pageSetSpace).toHaveBeenCalledExactlyOnceWith("Direct", null, 4);
 });
 it("deletes an empty folder at once and asks before one that holds pages", async () => {
  const onSaveOpenPages = vi.fn().mockResolvedValueOnce(false).mockResolvedValue(true);
  setup({ fileTree: true, onSaveOpenPages });
  const user = userEvent.setup();
  const remove = async (name: string) => {
    fireEvent.contextMenu(await screen.findByRole("button", { name }));
    await user.click(screen.getByRole("menuitem", { name: "Delete folder" }));
  };
  vi.mocked(knowledgeFolderDelete).mockReset().mockResolvedValue({ path: "Empty", archived_pages: 0 });
  await remove("Empty");
  expect(vi.mocked(knowledgeFolderDelete).mock.calls).toEqual([["Empty"]]);

  const holds = { path: "Work", archived_pages: 0, ask_about: ["a", "b"] };
  vi.mocked(knowledgeFolderDelete).mockReset().mockResolvedValueOnce(holds).mockResolvedValueOnce(holds).mockResolvedValueOnce(holds).mockResolvedValue({ path: "Work", archived_pages: 2 });
  const ask = vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValue(true);
  await remove("Work");
  await waitFor(() => expect(ask).toHaveBeenCalledExactlyOnceWith("Delete “Work”? Its 2 pages move to Archived pages, where you can restore them."));
  expect(knowledgeFolderDelete).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(screen.getByRole("button", { name: "Work" })).toHaveFocus());
  // Unsaved words that cannot be saved keep the folder.
  await remove("Work");
  await waitFor(() => expect(onSaveOpenPages).toHaveBeenCalledTimes(1));
  expect(knowledgeFolderDelete).toHaveBeenCalledTimes(2);
  await remove("Work");
  await waitFor(() => expect(vi.mocked(knowledgeFolderDelete).mock.calls).toEqual([["Work"], ["Work"], ["Work"], ["Work", ["a", "b"]]]));
  ask.mockRestore();
 });
 it("ux_find_4 a yes to deleting a folder covers only the pages asked about", async () => {
  setup({ fileTree: true });
  const user = userEvent.setup();
  render(<Toaster />);
  vi.mocked(knowledgeFolderDelete).mockReset()
   .mockResolvedValueOnce({ path: "Work", archived_pages: 0, ask_about: ["a", "b"] })
   .mockRejectedValueOnce(new Error('409: {"error":"no","code":"folder_changed"}'));
  const ask = vi.spyOn(window, "confirm").mockReturnValue(true);
  fireEvent.contextMenu(await screen.findByRole("button", { name: "Work" }));
  await user.click(screen.getByRole("menuitem", { name: "Delete folder" }));
  expect(await screen.findByText("The pages in “Work” changed while you were asked, so nothing was deleted. Try again.")).toBeInTheDocument();
  expect(vi.mocked(knowledgeFolderDelete).mock.calls).toEqual([["Work"], ["Work", ["a", "b"]]]);
  expect(screen.getByRole("button", { name: "Work" })).toBeInTheDocument();
  ask.mockRestore();
 });
 it("ux_find_4 asks before deleting a folder with a page still being written, and says it stays", async () => {
  setup({ fileTree: true });
  const user = userEvent.setup();
  const ask = vi.spyOn(window, "confirm").mockReturnValue(false);
  vi.mocked(knowledgeFolderDelete).mockReset()
    .mockResolvedValueOnce({ path: "Work", archived_pages: 0, ask_about: ["a"], drafts: 1 })
    .mockResolvedValueOnce({ path: "Work", archived_pages: 0, ask_about: ["a", "b", "c"], drafts: 2 });
  const remove = async () => {
    fireEvent.contextMenu(await screen.findByRole("button", { name: "Work" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete folder" }));
  };
  await remove();
  await waitFor(() => expect(ask).toHaveBeenLastCalledWith("Delete “Work”? 1 page still being written stays, outside the folder."));
  await remove();
  await waitFor(() => expect(ask).toHaveBeenLastCalledWith("Delete “Work”? Its 1 page moves to Archived pages, where you can restore it. 2 pages still being written stay, outside the folder."));
  expect(vi.mocked(knowledgeFolderDelete).mock.calls).toEqual([["Work"], ["Work"]]);
  ask.mockRestore();
 });
 it("offers no rename or delete on a folder that belongs to a Space", async () => {
  vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ path: "Work", name: "Work", parent_path: "", kept_by: "space" }], truncated: false });
  setup({ fileTree: true });
  fireEvent.contextMenu(await screen.findByRole("button", { name: "Work" }));
  expect(screen.getAllByRole("menuitem").map(item => item.textContent)).toEqual(["New folder in Work"]);
 });
 it("right-clicking empty space still shows the root folder menu",async()=>{setup({fileTree:true});const user=userEvent.setup();await screen.findByRole("button",{name:"Work"});await user.pointer({keys:"[MouseRight]",target:screen.getByRole("group",{name:"Folders"})});const menu=await screen.findByRole("menu");expect(within(menu).getAllByRole("menuitem").map(item=>item.textContent)).toEqual(["New folder in Folders"]);});
 it("a team member's page menu only opens and pins, with no folder menu, archive or delete",async()=>{const client=new QueryClient({defaultOptions:{queries:{retry:false}}});render(<TeamAccessProvider value={teamAccessFor({member_id:"m",name:"Amy",spaces:[{space:"Work",access:"write"}]})}><QueryClientProvider client={client}><PageInventoryPanel fileTree onBrowse={vi.fn()} onOpenPage={vi.fn()} onOpenDraft={vi.fn()}/></QueryClientProvider></TeamAccessProvider>);const {user,row}=await openDirect();await user.pointer({keys:"[MouseRight]",target:row});const menu=await screen.findByRole("menu");expect(within(menu).getAllByRole("menuitem").map(item=>item.textContent)).toEqual(["Open","Open in new tab","Star"]);await user.keyboard("{Escape}");await user.pointer({keys:"[MouseRight]",target:screen.getByRole("button",{name:"Work"})});expect(screen.queryByRole("menu")).not.toBeInTheDocument();row.focus();await user.keyboard("{Delete}");expect(deletePage).not.toHaveBeenCalled();});
 it("opens the page menu from the keyboard on a focused page",async()=>{setup({fileTree:true});const {user,row}=await openDirect();row.focus();await user.keyboard("{ContextMenu}");const menu=await screen.findByRole("menu");expect(within(menu).getByRole("menuitem",{name:"Delete page"})).toBeInTheDocument();await user.keyboard("{Escape}");await waitFor(()=>expect(row).toHaveFocus());});
});

it("the example wiki does not offer Archive page",async()=>{
 setExampleWikiActive(true);
 try {
  setup({fileTree:true});
  const user=userEvent.setup();await user.click(await screen.findByRole("button",{name:"Work"}));
  await user.pointer({keys:"[MouseRight]",target:screen.getByRole("button",{name:"Open Direct"})});
  const menu=await screen.findByRole("menu");
  expect(within(menu).queryByRole("menuitem",{name:"Archive page"})).toBeNull();
 } finally {setExampleWikiActive(false);}
});
