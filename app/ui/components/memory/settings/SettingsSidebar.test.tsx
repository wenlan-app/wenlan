// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import SettingsPage from "../SettingsPage";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import SettingsSidebar from "./SettingsSidebar";

vi.mock("./sections/AppearanceSection", () => ({ default: () => null }));

vi.mock("@tauri-apps/api/app", () => ({
  getVersion: vi.fn(() => new Promise(() => {})),
}));

vi.mock("@tauri-apps/plugin-shell", () => ({ open: vi.fn(() => Promise.resolve()) }));

const getDaemonVersion = vi.hoisted(() => vi.fn(() => Promise.resolve("0.30.1")));
vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getDaemonVersion,
}));

const ALL_GROUPS = ["About you", "General", "Appearance", "Intelligence", "Diagnostics", "Connections", "Sync", "Sources", "Memories", "Team", "Experiments"];

function InClient({ children }: { readonly children: React.ReactNode }) {
  const [client] = useState(() => new QueryClient({ defaultOptions: { queries: { retry: false } } }));
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

function renderSettingsSidebar(extraProps: Partial<React.ComponentProps<typeof SettingsSidebar>> = {}) {
  return render(
    <SettingsSidebar
      hidden={false}
      mode="labels"
      active="general"
      onSelect={() => {}}
      {...extraProps}
    />,
    { wrapper: InClient },
  );
}

describe("SettingsSidebar", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    window.history.replaceState(null, "", "/");
  });

  it("shows the owner every group in the web build, with the daemon's version", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    renderSettingsSidebar();

    const nav = screen.getByRole("navigation", { name: "Settings" });
    expect(within(nav).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual(ALL_GROUPS);
    expect(await screen.findByText("v0.30.1")).toBeInTheDocument();
  });

  it("UX-MEM-10 lists Memories after Sources and opens its page", () => {
    function Settings() {
      const [section, setSection] = useState<"sources" | "memories">("sources");
      return <>
        <SettingsSidebar hidden={false} mode="labels" active={section} onSelect={(next) => { if (next === "memories") setSection(next); }} />
        {section === "memories" && <SettingsPage section={section} onBack={() => {}} onImport={() => {}} memories={<div>Memory view content</div>} />}
      </>;
    }
    render(<Settings />, { wrapper: InClient });
    const nav = screen.getByRole("navigation", { name: "Settings" });
    const buttons = within(nav).getAllByRole("button");
    const sources = within(nav).getByRole("button", { name: "Sources" });
    expect(buttons[buttons.indexOf(sources) + 1]).toHaveAccessibleName("Memories");
    fireEvent.click(within(nav).getByRole("button", { name: "Memories" }));
    expect(screen.getByRole("heading", { name: "Memories", level: 1 })).toBeVisible();
    expect(screen.getByText("Memory view content")).toBeVisible();
  });

  it("shows a team member only General and Appearance", () => {
    getDaemonVersion.mockClear();
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.replaceState(null, "", "/app");
    renderSettingsSidebar();

    const nav = screen.getByRole("navigation", { name: "Settings" });
    expect(within(nav).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual(["General", "Appearance"]);
    expect(getDaemonVersion).not.toHaveBeenCalled();
  });

  it("starts with Back to home and aligned General navigation without a Settings caption", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const onNavigateHome = vi.fn();
    renderSettingsSidebar({ onSelect, onNavigateHome });

    const home = screen.getByRole("button", { name: "Back to home" });
    const general = screen.getByRole("button", { name: "General" });
    expect(screen.queryByText("Settings")).not.toBeInTheDocument();
    expect(home.parentElement).toHaveClass("notes-sidebar-search");
    expect(general).toHaveClass("notes-primary-link", "settings-sidebar-group");
    expect(general).toHaveAttribute("data-active", "true");
    expect(general.closest("nav")).toHaveClass("notes-rail-nav", "notes-rail-nav--labels");
    expect(home).not.toHaveAttribute("aria-expanded");
    expect(screen.queryByRole("heading", { name: "Wenlan" })).toBeNull();

    await user.click(home);

    expect(onNavigateHome).toHaveBeenCalledOnce();

    await user.click(general);

    expect(onSelect).toHaveBeenCalledWith("general");
  });

  it("keeps the policy link in its own block above the Wenlan footer", () => {
    renderSettingsSidebar();

    const general = screen.getByRole("button", { name: "General" });
    const privacy = screen.getByRole("link", { name: "Privacy policy" });
    const brand = screen.getByText("Wenlan");
    const policy = privacy.closest(".settings-sidebar-policy");
    const footer = brand.closest(".settings-sidebar-footer");
    expect(screen.queryByRole("button", { name: "Wenlan" })).toBeNull();

    expect(privacy).toHaveAttribute("href", "https://github.com/wenlan-app/wenlan/blob/main/docs/PRIVACY.md");
    expect(policy).not.toBeNull();
    expect(policy?.querySelector("svg")).toHaveAttribute("width", "13");
    expect(policy?.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
    expect(footer).not.toBeNull();
    expect(general.compareDocumentPosition(privacy) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(policy!.compareDocumentPosition(footer!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("keeps collapsed desktop controls inert and out of the tab order", () => {
    const { container } = renderSettingsSidebar({ hidden: true });
    const sidebar = container.querySelector(".settings-sidebar");

    expect(sidebar).toHaveAttribute("aria-hidden", "true");
    expect(sidebar).toHaveAttribute("inert");
    expect(sidebar?.querySelector("button")).not.toHaveFocus();
  });

  it("uses the compact Back to home entry without a visible label or shortcut", async () => {
    const user = userEvent.setup();
    const onNavigateHome = vi.fn();
    const { container } = renderSettingsSidebar({ mode: "icons", onNavigateHome });
    const home = screen.getByRole("button", { name: "Back to home" });

    expect(home).toHaveClass("notes-search-entry", "notes-search-entry--compact");
    expect(home).toHaveAttribute("title", "Back to home");
    expect(home).not.toHaveAttribute("aria-expanded");
    expect(container.querySelector(".notes-search-entry-label")).toBeNull();
    expect(container.querySelector(".notes-search-entry-shortcut")).toBeNull();
    const privacy = screen.getByRole("link", { name: "Privacy policy" });
    expect(privacy).toHaveAttribute("title", "Privacy policy");
    expect(privacy.querySelector("svg")).toHaveAttribute("width", "22");
    expect(privacy.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
    expect(privacy).not.toHaveTextContent("Privacy policy");

    await user.click(home);
    expect(onNavigateHome).toHaveBeenCalledOnce();
  });

  it("disables Back to home navigation when the caller disables navigation", async () => {
    const user = userEvent.setup();
    const onNavigateHome = vi.fn();
    renderSettingsSidebar({ navigationDisabled: true, onNavigateHome });
    const home = screen.getByRole("button", { name: "Back to home" });

    expect(home).toBeDisabled();
    await user.click(home);
    expect(onNavigateHome).not.toHaveBeenCalled();
  });

  it("focuses, traps, and closes the narrow overlay", async () => {
    const user = userEvent.setup();
    const onRequestClose = vi.fn();
    const onSelect = vi.fn();
    const onNavigateHome = vi.fn();
    const { container, rerender } = renderSettingsSidebar({
      hidden: true,
      active: "general",
      onSelect,
      open: false,
      presentation: "overlay",
      onRequestClose,
      onNavigateHome,
    });
    const sidebar = container.querySelector(".settings-sidebar");

    expect(sidebar).toHaveAttribute("aria-hidden", "true");
    expect(sidebar).toHaveAttribute("inert");

    rerender(
      <SettingsSidebar
        hidden={false}
        mode="labels"
        active="general"
        onSelect={onSelect}
        open
        presentation="overlay"
        onRequestClose={onRequestClose}
        onNavigateHome={onNavigateHome}
      />,
    );
    const first = screen.getByRole("button", { name: "Back to home" });
    const last = screen.getByRole("link", { name: "Privacy policy" });
    await waitFor(() => expect(first).toHaveFocus());

    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(first).toHaveFocus();
    fireEvent.keyDown(first, { key: "Tab", shiftKey: true });
    expect(last).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Close sidebar" }));
    expect(onRequestClose).toHaveBeenCalledOnce();
  });
});
