// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { TeamSentLine } from "./TeamSentLine";
import { teamLibrarySent } from "../../../lib/tauri";

vi.mock("../../../lib/tauri", async () => ({
  ...(await vi.importActual<typeof import("../../../lib/tauri")>("../../../lib/tauri")),
  teamLibrarySent: vi.fn(),
}));

function renderLine() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><div data-testid="info"><TeamSentLine pageId="page-1" /></div></QueryClientProvider>);
}

beforeEach(async () => {
  await i18n.changeLanguage("en");
  vi.mocked(teamLibrarySent).mockReset();
});

describe("TeamSentLine", () => {
  it("UX-SHARE-8 names the team, Space and send time of a sent page", async () => {
    const fiveMinutesAgo = new Date(Date.now() - 5 * 60_000).toISOString();
    vi.mocked(teamLibrarySent).mockResolvedValue({ places: [
      { item_id: "i1", team: { id: "t1", name: "Acme" }, space: null, published_at: fiveMinutesAgo },
      { item_id: "i2", team: { id: "t1", name: "Acme" }, space: { id: "s1", name: "Product", restricted: false }, published_at: fiveMinutesAgo },
    ] });
    renderLine();
    expect(await screen.findByText("Sent to Acme · 5m ago")).toBeInTheDocument();
    expect(screen.getByText("Sent to Acme › Product · 5m ago")).toBeInTheDocument();
    expect(teamLibrarySent).toHaveBeenCalledWith("page", "page-1");
  });

  it("UX-SHARE-8 shows nothing for a page never sent or when the team cannot answer", async () => {
    vi.mocked(teamLibrarySent).mockResolvedValueOnce({ places: [] });
    const { unmount } = renderLine();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.getByTestId("info")).toBeEmptyDOMElement();
    unmount();
    vi.mocked(teamLibrarySent).mockRejectedValueOnce(new Error("team_unavailable"));
    renderLine();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.getByTestId("info")).toBeEmptyDOMElement();
  });
});
