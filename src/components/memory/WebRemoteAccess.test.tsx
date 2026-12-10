import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import "../../i18n";
import { WebRemoteAccess } from "./WebRemoteAccess";

const mocks = vi.hoisted(() => ({ getRemoteAccessStatus: vi.fn(), toggleRemoteAccess: vi.fn() }));
vi.mock("../../lib/tauri", () => mocks);

function renderIt() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><WebRemoteAccess /></QueryClientProvider>);
}

afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe("WebRemoteAccess", () => {
  it("offers Stop for now while starting, and says it comes back after stopping", async () => {
    mocks.getRemoteAccessStatus.mockResolvedValueOnce({ status: "starting" }).mockResolvedValue({ status: "off" });
    mocks.toggleRemoteAccess.mockResolvedValue({ status: "off" });
    renderIt();
    expect(await screen.findByText("Connecting…")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Stop for now" }));
    expect(await screen.findByText(/comes back when Wenlan restarts/)).toBeInTheDocument();
    expect(screen.queryByText("Off")).not.toBeInTheDocument();
  });

  it("shows a daemon error code in words, not as the code", async () => {
    mocks.getRemoteAccessStatus.mockResolvedValue({ status: "error", error: "supervisor_unavailable" });
    renderIt();
    expect(await screen.findByRole("alert")).toHaveTextContent("Web access is not responding. Run `wenlan restart` in a terminal, then try again.");
    expect(screen.queryByText(/supervisor_unavailable/)).not.toBeInTheDocument();
  });
});
