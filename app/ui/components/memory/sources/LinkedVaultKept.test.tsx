// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import * as tauri from "../../../lib/tauri";
import { LinkedVaultKept } from "./LinkedVaultKept";

vi.mock("../../../lib/tauri");

function renderKept() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><LinkedVaultKept /></QueryClientProvider>);
}

beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
});

it("says which pages were kept, and once hidden returns only when more notes go", async () => {
  const vault = { path: "/v", folder: "travel" };
  const keep = (kept: Partial<tauri.LinkedVault>) => vi.mocked(tauri.listLinkedVaults).mockResolvedValue({ vaults: [{ ...vault, ...kept }] });
  keep({ kept_pages: { notes: ["Japan.md", "Trips/Rome.md"], since: 10 } });
  renderKept();
  expect(await screen.findByText("Kept 2 pages whose notes are gone from travel")).toBeInTheDocument();
  expect(screen.getByText("Trips/Rome")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Hide" }));
  expect(screen.queryByRole("group")).not.toBeInTheDocument();

  // One note is back: the rest stay hidden. The other side is its own notice.
  cleanup();
  keep({ kept_pages: { notes: ["Trips/Rome.md"], since: 10 }, kept_notes: { notes: ["Oslo.md"], since: 10 } });
  renderKept();
  expect(await screen.findByText("Kept 1 note in travel whose page file is gone")).toBeInTheDocument();
  expect(screen.queryByText("Trips/Rome")).not.toBeInTheDocument();

  // The same note goes again later.
  cleanup();
  keep({ kept_pages: { notes: ["Trips/Rome.md"], since: 20 } });
  renderKept();
  expect(await screen.findByText("Kept 1 page whose note is gone from travel")).toBeInTheDocument();

  cleanup();
  keep({ conflicts: { notes: ["Bern.md"], since: 30 } });
  renderKept();
  expect(await screen.findByText("Git left a conflict in 1 note in travel")).toBeInTheDocument();
  expect(screen.getByText("Bern")).toBeInTheDocument();
});
