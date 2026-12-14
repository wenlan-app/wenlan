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
    expect(screen.getByText("notes (other)").closest("summary")).toHaveTextContent("pluginCached Claude Code");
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
    const { rerender } = render(<PluginDirectory rows={[{ tool: "codexcli", plugin: id, displayName: "City Guide", names: [] }]}
      connectors={[]} query="city" kind="plugins" />);
    expect(screen.getByText("City Guide")).toBeVisible();
    expect(screen.queryByText(id)).toBeNull();
    rerender(<PluginDirectory rows={[{ tool: "codexcli", plugin: id, names: [] }]} connectors={[]} query="" kind="plugins" />);
    expect(screen.getByText("rulesSetup.skillList.unnamedPlugin")).toBeVisible();
  });
  it("uses calm pictograms for missing, failed, and replaced artwork", () => {
    const { container, rerender } = render(<PluginDirectory rows={[{ tool: "codexcli", plugin: "unknown-plugin", names: ["video-edit"] }]}
      connectors={[{ tool: "codexcli", name: "Unknown Connector" }]} query="" kind="plugins" />);
    const pluginMark = container.querySelector(".plugin-directory-mark");
    expect(pluginMark?.querySelector("svg")).toHaveAttribute("data-fallback", "plugin");
    rerender(<PluginDirectory rows={[{ tool: "claudecode", plugin: "codex", names: [] }]}
      connectors={[]} query="" kind="plugins" />);
    expect(container.querySelector(".plugin-directory-mark svg")).toHaveAttribute("data-logo", "codex");
    rerender(<PluginDirectory rows={[{ tool: "codexcli", plugin: "unknown-plugin", names: ["video-edit"] }]}
      connectors={[{ tool: "codexcli", name: "Unknown Connector" }]} query="" kind="connectors" />);
    expect(container.querySelector(".plugin-directory-mark svg")).toHaveAttribute("data-fallback", "connector");
    rerender(<PluginDirectory rows={[]} connectors={[{ tool: "codexcli", name: "browser-tools" },
      { tool: "codexcli", name: "developerDocs" }, { tool: "codexcli", name: "local_repl" }, { tool: "codexcli", name: "web-seo" }]} query="" kind="connectors" />);
    expect(container.querySelector('svg[data-fallback="browser"]')).toBeVisible();
    expect(container.querySelector('svg[data-fallback="docs"]')).toBeVisible();
    expect(container.querySelector('svg[data-fallback="terminal"]')).toBeVisible();
    expect(container.querySelector('svg[data-fallback="analytics"]')).toBeVisible();
    rerender(<BundledSkills rows={[{ tool: "codexcli", plugin: "unknown-plugin", names: ["video-edit"] }]}
      query="" tool={null} />);
    const skillMark = container.querySelector(".plugin-directory-mark svg");
    expect(skillMark).toHaveAttribute("data-fallback", "video");
  });
  it("keeps the per-app settings separate and reuses the package icon on its skills", () => {
    const iconPng = "iVBORw0KGgo=";
    const sources = [{ ...rows[0], iconPng, configuredEnabled: true }, { ...rows[3], configuredEnabled: false }];
    const { container, rerender } = render(<PluginDirectory rows={sources} connectors={[]} query="" kind="plugins" />);
    expect(screen.getByText(/pluginOn Codex/)).toBeVisible();
    expect(screen.getByText(/pluginOff Claude Code/)).toBeVisible();
    expect(container.querySelector("summary img")).toHaveAttribute("src", "data:image/png;base64," + iconPng);
    const withArt = [{ ...sources[0], skillIcons: { recall: "own-mark" } }, sources[1]];
    rerender(<BundledSkills rows={withArt} query="recall" tool="Codex" />);
    expect(container.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,own-mark");
    rerender(<BundledSkills rows={sources} query="draft" tool={null} />);
    expect(container.querySelector("img")).toBeNull();
    rerender(<BundledSkills rows={sources} query="capture" tool={null} />);
    expect(container.querySelector("img")).toHaveAttribute("src", "data:image/png;base64," + iconPng);
  });
  it("falls back visibly when image artwork fails and retries when its source changes", () => {
    const { container, rerender } = render(<BundledSkills rows={[{ tool: "codexcli", plugin: "notes", iconPng: "bad", names: ["capture"] }]}
      query="" tool={null} />);
    const image = container.querySelector("img");
    expect(image).toBeTruthy();
    fireEvent.error(image!);
    expect(container.querySelector(".plugin-directory-mark svg")).toHaveAttribute("data-fallback", "skill");
    rerender(<BundledSkills rows={[{ tool: "codexcli", plugin: "notes", iconPng: "good", names: ["capture"] }]}
      query="" tool={null} />);
    expect(container.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,good");
  });
  it("filters bundled skills by tool and search while keeping their source", () => {
    render(<BundledSkills rows={rows} query="recall" tool="Codex" />);
    expect(screen.getAllByText("recall")).toHaveLength(1);
    expect(screen.getByText(/notes \(market\)/)).toBeTruthy();
    expect(screen.queryByText("review")).toBeNull();
  });
});
