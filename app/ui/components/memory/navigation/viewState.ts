import type { WikiInventoryScope, PageProjectionIssue } from "../pages/pageInventory";
import type { IndexedFileInfo, MemoryProject, MemoryTopic } from "../../../lib/tauri";
import type { SettingsSection } from "../settings/SettingsSidebar";
import type { PageSection } from "../pages/pageSections";

export type View =
  /** `openBackground`: reached by a link that promises the background work, so its fold opens.
   *  `newVisit`: reached by the sidebar's Activity row, which starts a new visit. */
  | { readonly kind: "activity"; readonly openBackground?: true; readonly newVisit?: true }
  | { readonly kind: "connect-agent" }
  | { readonly kind: "distill-review"; readonly reviewItemId?: string }
  | { readonly kind: "entities" }
  | { readonly kind: "entity"; readonly entityId: string }
  | { readonly kind: "graph"; readonly focusPageId?: string; readonly focusThingId?: string; /** Opens the map on one Space with its regions drawn (the Space page's "Show on the big map"). */ readonly focusSpace?: string; /** Set by home's "Replay": the press it answers, so going back to this map never plays again (UX-GRAPH-6). */ readonly replay?: number }
  | { readonly kind: "home" }
  | { readonly kind: "first-use"; readonly showKnowledge?: boolean; readonly batchId?: string }
  | { readonly kind: "import"; readonly fromFirstUse?: boolean; readonly fromHome?: boolean }
  | { readonly kind: "memory"; readonly sourceId: string }
  | { readonly kind: "page"; readonly pageId: string; readonly mode?: "read" | "edit"; readonly inventoryScope?: WikiInventoryScope; readonly projectionIssue?: PageProjectionIssue }
  | { readonly kind: "team-page"; readonly teamId: string; readonly pageId: string }
  | {
    readonly kind: "page-draft";
    readonly draftId?: string;
    readonly folderPath?: string;
    readonly inventoryScope?: WikiInventoryScope;
    readonly space: string | null;
    /** Stable across autosaves and history; distinct for each new draft intent. */
    readonly sessionKey?: number;
  }
  /** A held skill opened as a tab, like a doc (UX-SKILL-42). */
  | { readonly kind: "skill-tile"; readonly name: string }
  /** A Rules tile that is not a page, opened as a tab (UX-SKILL-19). `title` is what the tab says. */
  | { readonly kind: "rule-tile"; readonly key: string; readonly title: string }
  /** The person's page about themself (UX-YOU-4), opened as a tab. */
  | { readonly kind: "about-you"; readonly title: string }
  /** The list page of one section (Docs when none is named); with a folder
   *  scope, that folder inside Docs. */
  | { readonly kind: "pages"; readonly section?: PageSection; readonly directoryTab?: "plugins" | "connectors"; readonly inventoryScope?: WikiInventoryScope; readonly gone?: true; /** Rules: the waiting change a link opens, until it has. */ readonly openChange?: string }
  /** `byProject`: Memories read by project, and the project and topic open in it. */
  | { readonly kind: "settings"; readonly section?: SettingsSection; readonly gone?: true; readonly byProject?: { readonly project?: MemoryProject; readonly topic?: MemoryTopic } }
  /** Skills › Find skills: find and install other people's skills (skills.sh). */
  | { readonly kind: "skills" }
  | { readonly kind: "sources" }
  | { readonly kind: "source-document"; readonly file: IndexedFileInfo }
  | { readonly kind: "space"; readonly spaceId: string | null; readonly spaceName: string }
  | { readonly kind: "spaces"; readonly create?: boolean }
  | { readonly kind: "thing"; readonly thingId: string };

/** `pages` is the Docs section; Skills and Rules are its two siblings. */
export type GlobalNavigation = "home" | "memories" | "pages" | "skills" | "rules" | "entities" | "spaces" | "graph" | "sources";

/** The screen as one comes back to it: a link opens its waiting change once. */
export function withoutOpenChange(view: View): View {
  return view.kind === "pages" && view.openChange ? { ...view, openChange: undefined } : view;
}

export function navigationForSection(section: PageSection | undefined): GlobalNavigation {
  return section === "skills" ? "skills" : section === "rules" ? "rules" : "pages";
}

function assertNever(value: never): never {
  throw new TypeError(`Unsupported view: ${String(value)}`);
}

export function activeNavigationForView(view: View): GlobalNavigation | null {
  switch (view.kind) {
    case "home":
    case "first-use":
    case "thing":
      return "home";
    case "activity":
      return null;
    case "memory":
      return "memories";
    // An open page lights its own section once the shell knows the page
    // (see Main); until then it counts as Docs.
    case "distill-review":
    case "page":
    case "page-draft":
    case "about-you":
      return "pages";
    case "pages":
      return navigationForSection(view.section);
    case "skills":
    case "skill-tile":
      return "skills";
    case "rule-tile":
      return "rules";
    // The topic list opens from the graph, so the graph stays lit there.
    case "entities":
      return "graph";
    case "entity":
      return "entities";
    // A joined team's pages are listed under Spaces and open from there.
    case "team-page":
    case "space":
    case "spaces":
      return "spaces";
    case "graph":
      return "graph";
    case "import":
    case "sources":
    case "source-document":
      return "sources";
    case "connect-agent":
    case "settings":
      return null;
    default:
      return assertNever(view);
  }
}
