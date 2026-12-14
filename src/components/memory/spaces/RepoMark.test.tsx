// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ repo: vi.fn() }));
vi.mock("../../../lib/tauri", async (original) => ({
  ...await original<typeof import("../../../lib/tauri")>(),
  getRepoWiki: api.repo,
}));

import { RepoMark, repoName } from "./RepoMark";
import { WhereChip } from "../skills/WhereChip";

const mount = (node: React.ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{node}</QueryClientProvider>);

describe("RepoMark", () => {
  beforeEach(() => {
    api.repo.mockClear();
    api.repo.mockImplementation(async (space: string) => space === "Wenlan"
      ? { space, repo_root: "/Users/me/Repos/wenlan", folder: "docs/wiki", remote_url: "git@github.com:wenlan-app/wenlan.git" } : null);
  });

  it("UX-SKILL-48: names the repository by its remote, else by its folder", () => {
    expect(repoName({ repo_root: "/x/wenlan", remote_url: "git@github.com:wenlan-app/wenlan.git" })).toBe("wenlan-app/wenlan");
    expect(repoName({ repo_root: "/x/wenlan", remote_url: "https://github.com/wenlan-app/wenlan" })).toBe("wenlan-app/wenlan");
    expect(repoName({ repo_root: "C:\\Repos\\notes\\", remote_url: null })).toBe("notes");
  });

  it("UX-SKILL-48: a Space tied to a repository carries the mark with its name; another Space shows nothing", async () => {
    mount(<><div data-testid="tied"><RepoMark space="Wenlan" named /></div><div data-testid="plain"><RepoMark space="research" named /></div></>);
    expect(await screen.findByText("wenlan-app/wenlan")).toBeVisible();
    expect(screen.getByTestId("tied").querySelector(".repo-mark")).toHaveAttribute("title", "Tied to the repo wenlan-app/wenlan");
    expect(screen.getByTestId("plain")).toBeEmptyDOMElement();
  });

  it("UX-SKILL-48: the where chip of a repository's Space carries the mark before the name", async () => {
    mount(<><WhereChip where="Wenlan" /><WhereChip where={null} /></>);
    expect(await screen.findByRole("img", { name: "Tied to the repo wenlan-app/wenlan" })).toBeInTheDocument();
    expect(api.repo).toHaveBeenCalledTimes(1);
  });
});
