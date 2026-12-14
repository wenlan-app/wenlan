// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string, values?: Record<string, unknown>) => `${key}${values?.name ? ` ${values.name}` : ""}${values?.tool ? ` ${values.tool}` : ""}${values?.plugin ? ` ${values.plugin}` : ""}` }) }));
import { BundledSkills, PluginDirectory } from "./PluginSkillList";
const rows = [
  { tool: "codexcli", plugin: "notes@market", names: ["capture", "recall"] },
  { tool: "codexcli", plugin: "notes@market", names: ["recall"] },
  { tool: "claudecode", plugin: "notes@other", names: ["review"] },
  { tool: "claudecode", plugin: "notes@market", names: ["recall"] },
  { tool: "codexcli", plugin: "empty@market", names: [] },
];
const connectors = [{ tool: "codexcli", name: "Drive" }, { tool: "claudecode", name: "Drive" }];
describe("plugin directory", () => {
  it("searches skill names and opens their source without merging different marketplaces", () => {
    const { rerender } = render(<PluginDirectory rows={rows} connectors={connectors} query="recall" kind="plugins" />);
    expect(screen.getByText("notes (market)")).toBeTruthy();
    expect(screen.queryByText("notes (other)")).toBeNull();
    fireEvent.click(screen.getByText("notes (market)"));
    expect(screen.getAllByText("recall")).toHaveLength(2);
    expect(screen.getByText("Codex")).toBeTruthy();
    rerender(<PluginDirectory rows={rows} connectors={connectors} query="" kind="plugins" />);
    expect(screen.getByText("notes (other)")).toBeTruthy();
    expect(screen.getByText("empty (market)")).toBeTruthy();
  });
  it("shows configured connectors with tool sources and handles empty and no matches", () => {
    const { rerender } = render(<PluginDirectory rows={rows} connectors={connectors} query="" kind="connectors" />);
    expect(screen.getByText("Drive")).toBeTruthy();
    expect(screen.getByText(/Codex/)).toBeTruthy();
    expect(screen.getByText(/Claude Code/)).toBeTruthy();
    rerender(<PluginDirectory rows={[]} connectors={[]} query="" kind="connectors" />);
    expect(screen.getByText("rulesSetup.skillList.directoryEmptyConnectors")).toBeTruthy();
    rerender(<PluginDirectory rows={rows} connectors={connectors} query="missing" kind="plugins" />);
    expect(screen.getByText("rulesSetup.skillList.directoryNoMatches")).toBeTruthy();
  });
  it("finds a cached app by its display name without printing an opaque id", () => {
    const id = "app-0123456789abcdef0123456789abcdef";
    render(<PluginDirectory rows={[{ tool: "codexcli", plugin: id, displayName: "City Guide", names: [] }]}
      connectors={[]} query="city" kind="plugins" />);
    expect(screen.getByText("City Guide")).toBeVisible();
    expect(screen.queryByText(id)).toBeNull();
  });
  it("filters bundled skills by tool and search while keeping their source", () => {
    render(<BundledSkills rows={rows} query="recall" tool="Codex" />);
    expect(screen.getAllByText("recall")).toHaveLength(1);
    expect(screen.getByText(/notes \(market\)/)).toBeTruthy();
    expect(screen.queryByText("review")).toBeNull();
  });
});
