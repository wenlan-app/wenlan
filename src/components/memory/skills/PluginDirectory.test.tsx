// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string, values?: Record<string, unknown>) => `${key}${values?.count ? ` ${values.count}` : ""}${values?.name ? ` ${values.name}` : ""}${values?.tool ? ` ${values.tool}` : ""}${values?.plugin ? ` ${values.plugin}` : ""}` }) }));
import { BundledSkills, bundledCount, PluginDirectory } from "./PluginSkillList";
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
    expect(screen.getByText("Recall · Codex, Claude Code")).toBeVisible();
    expect(screen.getByText(/pluginCached Codex · market/)).toBeVisible();
    rerender(<PluginDirectory rows={rows} connectors={connectors} query="" kind="plugins" />);
    expect(screen.getByText("notes (other)").closest("summary")).toHaveTextContent("pluginCached Claude Code");
    expect(screen.getByText("empty (market)")).toBeTruthy();
    rerender(<PluginDirectory rows={[
      { tool: "claudecode", plugin: "exa", names: ["search"] },
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567", displayName: "Exa", names: ["find"] },
    ]} connectors={[]} query="" kind="plugins" />);
    expect(screen.getAllByText(/^exa$/i)).toHaveLength(1);
    fireEvent.click(screen.getByText(/^exa$/i));
    expect(screen.getByText("Search · Claude Code")).toBeVisible();
    expect(screen.getByText("Find · Codex")).toBeVisible();
    rerender(<PluginDirectory rows={[
      { tool: "codexcli", plugin: "exa", names: ["search"], configuredEnabled: true },
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567", displayName: "Exa", names: ["find"], configuredEnabled: false },
    ]} connectors={[]} query="" kind="plugins" />);
    expect(screen.getByText(/^exa$/i).closest("summary")).not.toHaveTextContent(/pluginOn|pluginOff|pluginCached/);
    expect(screen.getByText(/pluginOn Codex/)).toBeVisible();
    expect(screen.getByText(/pluginOff Codex/)).toBeVisible();
  });
  it("keeps both GitHub catalogs inspectable and searchable under one heading", () => {
    const github = [
      { tool: "codexcli", plugin: "github@openai-curated", names: [] },
      { tool: "codexcli", plugin: "github@openai-curated-remote", names: [], configuredEnabled: true },
    ];
    const { container, rerender } = render(<PluginDirectory rows={github} connectors={[]} query="" kind="plugins" />);
    expect(container.querySelectorAll("summary")).toHaveLength(1);
    fireEvent.click(screen.getByText("GitHub"));
    expect(screen.getByText(/pluginCached Codex · openai-curated$/)).toBeVisible();
    expect(screen.getByText(/pluginOn Codex · openai-curated-remote/)).toBeVisible();
    rerender(<PluginDirectory rows={github} connectors={[]} query="curated-remote" kind="plugins" />);
    expect(screen.getByText("GitHub")).toBeVisible();
  });
  it("counts a repeated skill once per plugin across tools, catalogs and letter case", () => {
    const items = [
      { tool: "codexcli", plugin: "weather@openai-bundled", names: ["forecast"] },
      { tool: "codexcli", plugin: "weather@openai-curated-remote", names: ["forecast"] },
      { tool: "claudecode", plugin: "weather@claude-plugins-official", names: ["forecast", "wind"] },
    ];
    const { container, rerender } = render(<PluginDirectory rows={items} connectors={[]} query="" kind="plugins" />);
    expect(container.querySelectorAll("summary")).toHaveLength(1);
    expect(container.querySelector("summary")).toHaveTextContent("skillsN 2");
    expect(container.querySelectorAll(".plugin-directory-source")).toHaveLength(3);
    expect(bundledCount(items)).toBe(2);
    rerender(<BundledSkills rows={items} query="weather" tool={null} />);
    expect(container.querySelectorAll(".bundled-skill")).toHaveLength(2);
    expect(screen.getByText("Forecast").closest(".bundled-skill")).toHaveTextContent("bundledSource Claude Code, Codex Weather");
    expect(container).not.toHaveTextContent("openai");
    const exa = [
      { tool: "claudecode", plugin: "exa", names: ["exa-agent", "search"] },
      { tool: "codexcli", plugin: "exa", names: ["Search"], skillIcons: { Search: "own-mark" } },
    ];
    rerender(<PluginDirectory rows={exa} connectors={[]} query="" kind="plugins" />);
    expect(container.querySelector("summary")).toHaveTextContent("skillsN 2");
    expect(bundledCount(exa)).toBe(2);
    rerender(<BundledSkills rows={exa} query="" tool={null} />);
    expect(screen.getAllByText("Search")).toHaveLength(1);
    expect(screen.getByText("Search").closest(".bundled-skill")).toHaveTextContent("Claude Code, Codex");
    expect(screen.getByText("Search").closest(".bundled-skill")?.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,own-mark");
    rerender(<BundledSkills rows={exa} query="codex" tool="Codex" />);
    expect(screen.getByText("Search").closest(".bundled-skill")).toHaveTextContent("Claude Code, Codex");
    expect(screen.queryByText("Exa Agent")).toBeNull();
    const siblings = [
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567@openai-curated", displayName: "Acme", names: ["draft"] },
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567@openai-bundled", names: ["draft"] },
    ];
    expect(bundledCount(siblings, "Acme draft")).toBe(1);
  });
  it("shows readable skill and plugin names, never raw folder ids", () => {
    const items = [{ tool: "codexcli", plugin: "remotion", names: ["codex-cli-runtime"] }];
    const { container, rerender } = render(<PluginDirectory rows={items} connectors={[]} query="" kind="plugins" />);
    fireEvent.click(screen.getByText("remotion"));
    expect(container.querySelector(".plugin-directory-detail li")).toHaveTextContent(/^Codex CLI Runtime$/);
    rerender(<BundledSkills rows={items} query="" tool={null} />);
    expect(screen.getByText("Codex CLI Runtime").closest(".bundled-skill")).toHaveTextContent("bundledSource Codex Remotion");
  });
  it("finds readable labels and raw IDs, and keeps missing names separate", () => {
    const items = ["app-0123456789abcdef01234567", "dev-0123456789abcdef01234567", "build-web-apps"]
      .map(plugin => ({ tool: "codexcli", plugin, names: [] }));
    const { container, rerender } = render(<PluginDirectory rows={items} connectors={[]} query="" kind="plugins" />);
    expect(container.querySelectorAll("summary")).toHaveLength(3);
    for (const query of ["build web", "build-web"]) {
      rerender(<PluginDirectory rows={items} connectors={[]} query={query} kind="plugins" />);
      expect(screen.getByText("Build Web Apps")).toBeVisible();
    }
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
      { tool: "codexcli", name: "node_repl" }, { tool: "codexcli", name: "openseo" }, { tool: "codexcli", name: "developerDocs" }]} query="" kind="connectors" />);
    expect(container.querySelector('svg[data-fallback="browser"]')).toBeVisible();
    expect(container.querySelector('svg[data-fallback="docs"]')).toBeVisible();
    expect(screen.getByText("Node REPL")).toBeVisible();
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
    fireEvent.click(screen.getByText("notes (market)"));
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
    expect(screen.getAllByText("Recall")).toHaveLength(1);
    expect(screen.getByText(/Notes \(market\)/)).toBeTruthy();
    expect(screen.queryByText("Review")).toBeNull();
  });
});
