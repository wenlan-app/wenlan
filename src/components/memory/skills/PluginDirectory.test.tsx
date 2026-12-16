// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
vi.mock("react-i18next", () => ({ useTranslation: () => ({ i18n: { resolvedLanguage: "en" }, t: (key: string, values?: Record<string, unknown>) => `${key}${values?.count ? ` ${values.count}` : ""}${values?.name ? ` ${values.name}` : ""}${values?.tool ? ` ${values.tool}` : ""}${values?.plugin ? ` ${values.plugin}` : ""}${values?.tools ? ` ${values.tools}` : ""}` }) }));
import { BundledSkills, bundledCount, directoryName, PluginDirectory, PluginView } from "./PluginSkillList";
const rows = [
  { tool: "codexcli", plugin: "notes@market", names: ["capture", "recall"] },
  { tool: "codexcli", plugin: "notes@market", names: ["recall"] },
  { tool: "claudecode", plugin: "notes@other", names: ["review"] },
  { tool: "claudecode", plugin: "notes@market", names: ["recall"] },
  { tool: "codexcli", plugin: "empty@market", names: [] },
];
const connectors = [{ tool: "codexcli", name: "Drive" }, { tool: "claudecode", name: "Drive" }];
describe("plugin directory", () => {
  it("ux_skill_42_groups_skills_and_sources_in_the_plugin_view", () => {
    const items = [
      { tool: "codexcli", plugin: "weather@openai-bundled", market: "openai-bundled", names: ["forecast"], description: "Weather help", skillDescriptions: { forecast: "Forecast weather" } },
      { tool: "claudecode", plugin: "weather@claude-plugins-official", names: ["forecast", "wind"] },
    ];
    const open = vi.fn();
    const { rerender } = render(<PluginDirectory rows={items} connectors={[]} query="forecast" kind="plugins" onOpen={open} />);
    fireEvent.click(screen.getByRole("button", { name: /weather/i }));
    expect(open).toHaveBeenCalledOnce();
    rerender(<PluginView rows={items} groupKey={open.mock.calls[0][0]} />);
    expect(screen.getByRole("heading", { name: "weather" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "rulesSetup.skillList.pluginSources" })).toBeVisible();
    expect(screen.getByText("Forecast weather")).toBeVisible();
    expect(directoryName("deployments-cicd")).toBe("Deployments CI/CD");
    expect(screen.getByText("OpenAI Bundled")).toBeVisible();
    expect(screen.getAllByText("Forecast")).toHaveLength(1);
    expect(screen.queryByRole("heading", { name: "sections.connectors" })).toBeNull();
    expect(bundledCount(items)).toBe(2);
  });
  it("searches skill names and keeps different marketplaces and per-app settings apart", () => {
    const open = vi.fn();
    const { rerender } = render(<PluginDirectory rows={rows} connectors={connectors} query="recall" kind="plugins" onOpen={open} />);
    expect(screen.getByText("notes (market)")).toBeTruthy();
    expect(screen.queryByText("notes (other)")).toBeNull();
    fireEvent.click(screen.getByText("notes (market)"));
    rerender(<PluginView rows={rows} groupKey={open.mock.calls[0][0]} />);
    expect(screen.getByText("Capture").parentElement).toHaveTextContent(/^CapturerulesSetup.skillList.tagOnly Codex$/);
    expect(screen.getByText("Recall").parentElement).toHaveTextContent(/^Recall$/);
    expect(screen.getByText(/pluginCached Codex$/)).toBeVisible();
    expect(screen.getByText(/pluginCached Claude Code$/)).toBeVisible();
    const exa = [
      { tool: "codexcli", plugin: "exa", names: ["search"], configuredEnabled: true },
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567", displayName: "Exa", names: ["find"], configuredEnabled: false },
    ];
    rerender(<PluginDirectory rows={exa} connectors={[]} query="" kind="plugins" onOpen={open} />);
    expect(screen.getAllByText(/^exa$/i)).toHaveLength(1);
    fireEvent.click(screen.getByText(/^exa$/i));
    rerender(<PluginView rows={exa} groupKey={open.mock.calls[1][0]} />);
    expect(screen.getByText(/pluginOn Codex$/)).toBeVisible();
    expect(screen.getByText(/pluginOff Codex$/)).toBeVisible();
    const github = [
      { tool: "codexcli", plugin: "github@openai-curated", names: [] },
      { tool: "codexcli", plugin: "github@openai-curated-remote", names: [], configuredEnabled: true },
    ];
    rerender(<PluginDirectory rows={github} connectors={[]} query="curated-remote" kind="plugins" />);
    expect(screen.getAllByRole("button", { name: /GitHub/ })).toHaveLength(1);
  });
  it("counts a repeated skill once per plugin across tools, catalogs and letter case", () => {
    const exa = [
      { tool: "claudecode", plugin: "exa", names: ["exa-agent", "search"] },
      { tool: "codexcli", plugin: "exa", names: ["Search"], skillIcons: { Search: "own-mark" } },
    ];
    expect(bundledCount(exa)).toBe(2);
    const { container, rerender } = render(<PluginDirectory rows={exa} connectors={[]} query="" kind="plugins" />);
    expect(container.querySelector("button.plugin-directory-entry")).toHaveTextContent("skillsN 2");
    rerender(<BundledSkills rows={exa} query="" tool={null} />);
    expect(screen.getAllByText("Search")).toHaveLength(1);
    expect(screen.getByText("Search").closest(".bundled-skill")?.querySelector(".skills-tile-marks")).toHaveAttribute("title", "rulesSetup.skillList.bundledSource Claude Code and Codex Exa");
    expect(screen.getByText("Search").closest(".bundled-skill")?.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,own-mark");
    rerender(<BundledSkills rows={exa} query="codex" tool="Codex" />);
    expect(screen.queryByText("Exa Agent")).toBeNull();
    expect(bundledCount([
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567@openai-curated", displayName: "Acme", names: ["draft"] },
      { tool: "codexcli", plugin: "app-0123456789abcdef01234567@openai-bundled", names: ["draft"] },
    ], "Acme draft")).toBe(1);
  });
  it("names a connector's plugin only when one plugin of the same tool declares it", () => {
    const open = vi.fn();
    const plugins = [{ tool: "claudecode", plugin: "exa", names: ["search"], connectors: ["exa"] }];
    const { rerender } = render(<PluginDirectory rows={plugins} connectors={[{ tool: "claudecode", name: "Exa" }]} query="" kind="connectors" onOpen={open} />);
    fireEvent.click(screen.getByRole("button", { name: /rulesSetup.skillList.fromPlugin/ }));
    expect(open).toHaveBeenCalledOnce();
    rerender(<PluginDirectory rows={plugins} connectors={[{ tool: "codexcli", name: "Exa" }]} query="" kind="connectors" onOpen={open} />);
    expect(document.querySelector("button.plugin-directory-entry")).toBeNull();
  });
  it("gives a connector its plugin's icon only when that one plugin declares it", () => {
    const iconPng = "iVBORw0KGgo=";
    const one: { tool: string; plugin: string; names: string[]; connectors: string[]; iconPng?: string }[] = [{ tool: "claudecode", plugin: "exa", names: ["search"], connectors: ["exa"], iconPng }];
    const src = (c: Element) => [...c.querySelectorAll(".plugin-directory-mark img")].map(img => img.getAttribute("src"));
    const keyOf = (rows: typeof one) => { const open = vi.fn(); const view = render(<PluginDirectory rows={rows} connectors={[]} query="exa" kind="plugins" onOpen={open} />); fireEvent.click(view.container.querySelector("button.plugin-directory-entry")!); view.unmount(); return open.mock.calls[0][0] as string; };
    const { container, rerender } = render(<PluginDirectory rows={one} connectors={[{ tool: "claudecode", name: "exa" }]} query="" kind="connectors" />);
    expect(src(container)).toEqual(["data:image/png;base64," + iconPng]);
    rerender(<PluginView rows={one} groupKey={keyOf(one)} />);
    expect(src(container)).toEqual(["data:image/png;base64," + iconPng, "data:image/png;base64," + iconPng]);
    const two = [...one, { tool: "claudecode", plugin: "other", names: ["x"], connectors: ["Exa"] }];
    rerender(<PluginDirectory rows={two} connectors={[{ tool: "claudecode", name: "exa" }]} query="" kind="connectors" />);
    expect(src(container)).toEqual([]);
    rerender(<PluginView rows={two} groupKey={keyOf(two)} />);
    expect(src(container)).toEqual(["data:image/png;base64," + iconPng]);
    const otherTool = [...one, { tool: "codexcli", plugin: "other", names: ["x"], connectors: ["Exa"] }];
    rerender(<PluginDirectory rows={otherTool} connectors={[{ tool: "claudecode", name: "exa" }]} query="" kind="connectors" />);
    expect(src(container)).toEqual(["data:image/png;base64," + iconPng]);
    rerender(<PluginView rows={otherTool} connectors={[{ tool: "claudecode", name: "exa" }]} groupKey={keyOf(otherTool)} />);
    expect(src(container)).toEqual(["data:image/png;base64," + iconPng, "data:image/png;base64," + iconPng]);
  });
  it("UX-SKILL-42: plugins and connectors show their tools as logos and filter by tool, like skills", () => {
    const { container, rerender } = render(<PluginDirectory rows={rows} connectors={connectors} query="" kind="plugins" />);
    const entry = (name: string) => screen.getByText(name).closest(".plugin-directory-entry")!;
    expect(entry("notes (market)").querySelector(".skills-tile-marks")).toHaveAttribute("title", "rulesSetup.skillList.configuredIn Codex and Claude Code");
    expect(entry("notes (market)")).not.toHaveTextContent("Claude Code");
    expect(entry("notes (market)").querySelector(".plugin-directory-line")?.lastElementChild).toHaveClass("skills-tile-marks");
    // The Skills tab's own filter: Tools opens one chip per tool.
    fireEvent.click(screen.getByRole("button", { name: /rulesSetup.where.tools/ }));
    fireEvent.click(screen.getByRole("button", { name: /toolChip 2 Claude Code/ }));
    expect(screen.queryByText(/^empty/i)).toBeNull();
    expect(screen.getByText("notes (other)")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "rulesSetup.where.allTools" }));
    expect(screen.getByText(/^empty/i)).toBeVisible();
    rerender(<PluginDirectory rows={[]} connectors={[...connectors, { tool: "codexcli", name: "Mail" }]} query="" kind="connectors" />);
    expect(entry("Drive").querySelector(".skills-tile-marks")).toHaveAttribute("title", "rulesSetup.skillList.configuredIn Codex and Claude Code");
    expect(entry("Drive")).toHaveTextContent("rulesSetup.skillList.fromSettings");
    fireEvent.click(screen.getByRole("button", { name: /toolChip 1 Claude Code/ }));
    expect(screen.queryByText("Mail")).toBeNull();
    // "All" is not pressed while a tool narrows the list.
    expect(screen.getByRole("button", { name: /skillList.all 2/ })).toHaveAttribute("aria-pressed", "false");
    // The chosen tool becomes the only one left: "All" is the pressed chip again.
    rerender(<PluginDirectory rows={[]} connectors={[{ tool: "claudecode", name: "Drive" }]} query="" kind="connectors" />);
    expect(screen.getByRole("button", { name: /skillList.all 1/ })).toHaveAttribute("aria-pressed", "true");
    // One tool only: the row stays, so the list starts where the other tabs' lists start, with nothing to choose.
    rerender(<PluginDirectory rows={[]} connectors={[{ tool: "codexcli", name: "Mail" }]} query="" kind="connectors" />);
    expect(container.querySelectorAll(".skills-list-filters button")).toHaveLength(1);
  });
  it("UX-SKILL-42: a connector carries the mark of the one same-named plugin in a tool that lists it, and no link to it", () => {
    const iconPng = "iVBORw0KGgo=";
    const rows = [{ tool: "codexcli", plugin: "computer-use@openai-bundled", names: [], iconPng }];
    const src = (c: Element) => [...c.querySelectorAll(".plugin-directory-mark img")].map(img => img.getAttribute("src"));
    const { container, rerender } = render(<PluginDirectory rows={rows} connectors={[{ tool: "codexcli", name: "computer_use" }]} query="" kind="connectors" />);
    expect(src(container)).toEqual(["data:image/png;base64," + iconPng]);
    expect(document.querySelector("button.plugin-directory-entry")).toBeNull();
    // Another tool's connector of that name may be another service: it keeps the plain mark.
    rerender(<PluginDirectory rows={rows} connectors={[{ tool: "claudecode", name: "computer-use" }]} query="" kind="connectors" />);
    expect(src(container)).toEqual([]);
  });
  it("ux_skill_42_readable_names_keep_short_terms_capitalized", () => {
    expect(directoryName("ai-sdk-cdn-cli-mcp-api-ui-ux-seo-ci-url-css-html-pdf-sql-llm-gpt")).toBe("AI SDK CDN CLI MCP API UI UX SEO CI URL CSS HTML PDF SQL LLM GPT");
  });
  it("finds readable labels and raw IDs, and keeps missing names separate", () => {
    const items = ["app-0123456789abcdef01234567", "dev-0123456789abcdef01234567", "build-web-apps"]
      .map(plugin => ({ tool: "codexcli", plugin, names: [] }));
    const { container, rerender } = render(<PluginDirectory rows={items} connectors={[]} query="" kind="plugins" />);
    expect(container.querySelectorAll("button.plugin-directory-entry")).toHaveLength(3);
    for (const query of ["build web", "build-web"]) {
      rerender(<PluginDirectory rows={items} connectors={[]} query={query} kind="plugins" />);
      expect(screen.getByText("Build Web Apps")).toBeVisible();
    }
  });
  it("shows configured connectors with tool sources and handles empty and no matches", () => {
    const { rerender } = render(<PluginDirectory rows={rows} connectors={connectors} query="" kind="connectors" />);
    expect(screen.getByText("Drive")).toBeTruthy();
    expect(screen.getByRole("img", { name: "rulesSetup.skillList.configuredIn Codex and Claude Code" })).toBeTruthy();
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
  it("reuses the package icon on its skills", () => {
    const iconPng = "iVBORw0KGgo=";
    const sources = [{ ...rows[0], iconPng }, rows[3]];
    const { container, rerender } = render(<BundledSkills rows={sources} query="recall" tool="Codex" />);
    expect(container.querySelector("img")).toHaveAttribute("src", "data:image/png;base64," + iconPng);
    rerender(<BundledSkills rows={[{ ...sources[0], skillIcons: { recall: "own-mark" } }, sources[1]]} query="recall" tool="Codex" />);
    expect(container.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,own-mark");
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
