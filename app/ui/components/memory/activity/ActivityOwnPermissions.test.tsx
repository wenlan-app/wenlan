// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import { getRulesSetupReview, type OwnPermissionsLine } from "../../../lib/tauri";
import ActivityOwnPermissions from "./ActivityOwnPermissions";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getRulesSetupReview: vi.fn(),
  setUiLanguage: vi.fn(() => Promise.resolve()),
}));

function show(own_permissions: OwnPermissionsLine[]) {
  vi.mocked(getRulesSetupReview).mockResolvedValue({ items: [], review_tools: {}, own_permissions });
  render(<QueryClientProvider client={new QueryClient()}><ActivityOwnPermissions /></QueryClientProvider>);
}
const at = Math.floor(Date.now() / 1000) - 7200;

describe("ActivityOwnPermissions", () => {
  beforeEach(async () => { await i18n.changeLanguage("en"); });

  it("UX-SKILL-17: permissions a tool changed for itself are one quiet line that names them", async () => {
    show([{ tool: "Codex", at, changes: [{ before: "allow git push" }, { before: "allow npm publish" }] }]);
    expect(await screen.findByText("Codex removed 2 of its own permissions · 2h ago")).toBeInTheDocument();
    expect(screen.queryByText("allow npm publish")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show all 2" }));
    expect(screen.getByText("allow npm publish")).toBeInTheDocument();
    // Nothing to answer: opening the list is the only button.
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Hide"]);
  });

  it("UX-SKILL-17: what a tool may do now is named before what it lost", async () => {
    show([{ tool: "Codex", at, changes: [{ before: "allow a" }, { before: "prompt b", after: "allow b" }, { after: "allow c" }] }]);
    fireEvent.click(await screen.findByRole("button", { name: "Show all 3" }));
    const items = [...screen.getByTestId("activity-own-permissions-row").querySelectorAll("li")].map((item) => item.textContent);
    expect(items).toEqual(["Changed: prompt b → allow b", "Added: allow c", "Removed: allow a"]);
  });

  it("UX-SKILL-17: is absent when no tool changed a permission", async () => {
    show([]);
    await waitFor(() => expect(getRulesSetupReview).toHaveBeenCalled());
    expect(screen.queryByTestId("activity-own-permissions")).toBeNull();
  });
});
