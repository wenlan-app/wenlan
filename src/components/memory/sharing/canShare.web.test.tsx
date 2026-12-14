// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";

const teamStatus = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/tauri", () => ({ teamStatus }));
vi.mock("../../../web/runtime", () => ({ isWebBuild: () => true }));
import { useCanShare } from "./team";

function wrapper({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

describe("useCanShare in the browser", () => {
  it("offers no Share when this computer runs no team server, since the browser cannot pick a folder", async () => {
    teamStatus.mockResolvedValue({ listening: false });
    const { result } = renderHook(() => useCanShare(), { wrapper });
    await waitFor(() => expect(teamStatus).toHaveBeenCalled());
    expect(result.current).toBe(false);
  });

  it("offers Share when this computer runs a team server", async () => {
    teamStatus.mockResolvedValue({ listening: true });
    const { result } = renderHook(() => useCanShare(), { wrapper });
    await waitFor(() => expect(result.current).toBe(true));
  });
});
