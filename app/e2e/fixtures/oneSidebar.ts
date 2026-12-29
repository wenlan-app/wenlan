// SPDX-License-Identifier: AGPL-3.0-only
import type { KnowledgeFolder, Page as KnowledgePage, Space } from "../../ui/lib/tauri";
import { makePage, type SpacesNavigationFixture } from "./spacesNavigation";

const SPACES = ["backups", "cooking", "design", "engineering", "finance", "garden", "health", "hiring", "house", "meridian", "music", "personal", "reading", "research", "travel", "writing"];
/** Folders in no Space, as a person's own notes keep them. */
const FOLDERS = ["Meeting notes", "Project notes", "Recipes"];

/** A library shaped like a real one: many small Spaces, each with a folder of
 *  its own, a few folders in no Space, and pages in no folder at all. */
export function createOneSidebarFixture(): SpacesNavigationFixture {
  const spaces = SPACES.map((name, index): Space => ({ id: `space-${name}`, name, description: null, suggested: false, starred: false, sort_order: index, memory_count: 0, entity_count: 0, created_at: 0, updated_at: 0 }));
  const top = (path: string, extra: Partial<KnowledgeFolder> = {}): KnowledgeFolder => ({ path, parent_path: "", name: path, ...extra });
  const folders = [
    ...SPACES.map((name) => top(name, { kept_by: "space", kept_name: name })), ...FOLDERS.map((name) => top(name)),
    ...["Archive", "Drafts", "Weekly"].map((name): KnowledgeFolder => ({ path: `Project notes/${name}`, parent_path: "Project notes", name })),
  ];
  const page = (title: string, folder: string, space: string | null = null, extra: Partial<KnowledgePage> = {}): KnowledgePage => ({
    ...makePage(`page-${title.toLowerCase().replace(/\W+/g, "-")}`, title, "2026-07-01T00:00:00Z"),
    space, storage_path: `${folder ? `${folder}/` : ""}${title}.md`, ...extra,
  });
  // The first Spaces hold the most, so the list has something to choose by.
  const pages = [
    ...SPACES.flatMap((name, index) => Array.from({ length: Math.max(1, 9 - index) }, (_, at) => page(`${name} page ${at + 1}`, name, name))),
    page("Release checklist", "Project notes"), page("Onboarding plan", "Project notes/Weekly"),
    page("Launch retro", "Meeting notes", null, { refresh_blocked_reason: "source_unreadable" }), page("Flatbread", "Recipes"),
    page("Loose thought", ""), page("Another loose thought", ""),
  ];
  return { spaces, folders, pages, entities: [], entityDetails: [], memories: [], distillReview: { pages: [], total: 0 } as never, refinements: [] };
}
