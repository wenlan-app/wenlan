// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HeldSkill, Page, PersonalRulesOverview } from "../../../lib/tauri";

const api = vi.hoisted(() => ({ held: vi.fn(), overview: vi.fn() }));
vi.mock("../../../lib/tauri", async (original) => ({
  ...await original<typeof import("../../../lib/tauri")>(),
  listHeldSkills: api.held,
  getPersonalRulesOverview: api.overview,
}));

import { takeRequestedPlace } from "../../../lib/recentPlaces";
import { SpaceAppliesHere } from "./SpaceAppliesHere";

const rulesPage = { id: "p-rules", title: "How I work — research", content: "# How I work — research\n\n- Cite the source.\n- Keep quotes exact.", space: "research", status: "active" } as unknown as Page;
const note = { id: "p-note", title: "Reading list", content: "Papers to read.", space: "research", status: "active" } as unknown as Page;
const skills: HeldSkill[] = [
  { name: "paper-notes", description: "Turn a paper into notes.", store: "saved", scope: { kind: "space", name: "research" } },
  { name: "release", description: "Cut a release.", store: "personal", scope: { kind: "every" } },
  { name: "writing-only", description: null, store: "saved", scope: { kind: "space", name: "writing" } },
];
const overview: PersonalRulesOverview = { shared: "## Git\n\n- Rebase, never merge.\n- Small commits.", tools: [{ tool: "codex", text: "- Ask before installing." }] };

function mount(pages: readonly Page[] = [rulesPage, note]) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const openPage = vi.fn();
  const openSection = vi.fn();
  render(<QueryClientProvider client={client}><SpaceAppliesHere space="research" pages={pages} onOpenPage={openPage} onOpenSection={openSection} /></QueryClientProvider>);
  return { openPage, openSection };
}

describe("SpaceAppliesHere", () => {
  beforeEach(() => {
    api.held.mockResolvedValue(skills);
    api.overview.mockResolvedValue(overview);
  });

  it("UX-SKILL-47: a Space's page lists its own rules and skills, then one tile for what applies everywhere", async () => {
    const { openPage, openSection } = mount();
    const group = await screen.findByRole("region", { name: "Applies here" });
    await within(group).findByText("paper-notes");
    const tiles = [...group.querySelectorAll(".skills-list-tile")];
    expect(tiles.map((tile) => tile.querySelector(".skills-tile-title")?.textContent)).toEqual(["Rules for this Space", "paper-notes", "Yours, everywhere"]);
    expect(tiles[0]).toHaveTextContent("2 rules");
    expect(tiles[1]).toHaveTextContent("Skill");
    // Another Space's skill is not here; the person's own count once, on the last tile.
    expect(within(group).queryByText("writing-only")).toBeNull();
    expect(tiles[2]).toHaveTextContent("3 rules");
    expect(tiles[2]).toHaveTextContent("1 skill");

    await userEvent.click(within(group).getByRole("button", { name: /Rules for this Space/ }));
    expect(openPage).toHaveBeenCalledWith("p-rules");
    await userEvent.click(within(group).getByRole("button", { name: /paper-notes/ }));
    expect(openSection).toHaveBeenLastCalledWith("skills");
    expect(takeRequestedPlace("skill")).toBe("paper-notes");
    await userEvent.click(within(group).getByRole("button", { name: /Yours, everywhere/ }));
    expect(openSection).toHaveBeenLastCalledWith("rules");
  });

  it("UX-SKILL-47: with nothing of its own and nothing everywhere, the group is left out", async () => {
    api.held.mockResolvedValue([]);
    api.overview.mockResolvedValue({ shared: "", tools: [] });
    mount([note]);
    await vi.waitFor(() => expect(api.overview).toHaveBeenCalled());
    expect(screen.queryByRole("region", { name: "Applies here" })).toBeNull();
  });
});
