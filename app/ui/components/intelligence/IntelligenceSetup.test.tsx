// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { open as shellOpen } from "@tauri-apps/plugin-shell";
import "../../i18n";

const mocks = vi.hoisted(() => ({
  getApiKey: vi.fn(),
  setApiKey: vi.fn(),
  getModelChoice: vi.fn(),
  setModelChoice: vi.fn(),
  getOnDeviceModel: vi.fn(),
  getSystemInfo: vi.fn(),
  downloadOnDeviceModel: vi.fn(),
  getResolvedRouting: vi.fn(),
  getBackgroundAiEnabled: vi.fn(),
  setSourcePin: vi.fn(),
}));
vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return { ...actual, ...mocks };
});

import {
  AnthropicFields,
  OnDeviceModelCard,
  RoutineModelSelect,
  SynthesisModelSelect,
} from "./IntelligenceSetup";

function renderCard(qc: QueryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  render(
    <QueryClientProvider client={qc}>
      <AnthropicFields />
    </QueryClientProvider>
  );
  return qc;
}

describe("AnthropicFields", () => {
  // NOTE: reset runs in afterEach, not beforeEach — see
  // app/ui/hooks/useDaemonVersion.test.tsx for why. Resetting a vi.fn() in
  // beforeEach immediately before it's reconfigured with a resolved value
  // and consumed by a react-query queryFn deterministically triggers a
  // false-positive "unhandled rejection" failure on this project's pinned
  // vitest 4.1.5 + @tanstack/react-query 5.100.9 + React 19 combination.
  afterEach(() => {
    Object.values(mocks).forEach((m) => m.mockReset());
  });

  beforeEach(() => {
    mocks.getApiKey.mockResolvedValue(null);
    mocks.setApiKey.mockResolvedValue(undefined);
    mocks.getModelChoice.mockResolvedValue([null, null]);
    mocks.setModelChoice.mockResolvedValue(undefined);
  });

  it("keeps current Anthropic settings guidance on the help affordance and saves the entered key", async () => {
    mocks.getApiKey.mockResolvedValue(null);
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <AnthropicFields settingsPresentation showModelChoice={false} />
      </QueryClientProvider>,
    );

    const key = await screen.findByLabelText("API key");
    expect(screen.getByRole("button", { name: "Details: API key" })).toBeInTheDocument();
    expect(screen.queryByText("Not configured")).not.toBeInTheDocument();
    expect(screen.queryByText(/Enables Claude Haiku/)).not.toBeInTheDocument();
    await userEvent.type(key, "sk-ant-test");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(mocks.setApiKey).toHaveBeenCalledWith("sk-ant-test"));
  });

  it("invalidates apiKey, external-llm, and external-llm-key-configured after saving a key (job rows re-read the routing)", async () => {
    const qc = renderCard();
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");

    await userEvent.type(screen.getByPlaceholderText("sk-ant-api03-..."), "sk-ant-test-key");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(mocks.setApiKey).toHaveBeenCalledWith("sk-ant-test-key"));
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["apiKey"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["external-llm"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["external-llm-key-configured"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["resolvedRouting"] });
  });

  it("invalidates the same keys after clearing a configured key", async () => {
    mocks.getApiKey.mockResolvedValue("sk-ant-***configured");
    const qc = renderCard();
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");

    await screen.findByText("sk-ant-***configured");
    await userEvent.click(screen.getByRole("button", { name: "Clear" }));

    await waitFor(() => expect(mocks.setApiKey).toHaveBeenCalledWith(""));
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["apiKey"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["external-llm"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["external-llm-key-configured"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["resolvedRouting"] });
  });

  it("offers a Get-a-key link to the Anthropic console when no key is set", async () => {
    // getApiKey → null (set in beforeEach) renders the password-input
    // branch (not the masked state).
    vi.mocked(shellOpen).mockClear();
    renderCard();
    await userEvent.click(await screen.findByRole("button", { name: /Get a key/ }));
    expect(shellOpen).toHaveBeenCalledWith(
      "https://console.anthropic.com/settings/keys",
    );
  });

  it("gives the routine and synthesis model selects a real accessible name (not just an adjacent, unassociated row label)", async () => {
    mocks.getApiKey.mockResolvedValue("sk-ant-***configured");
    mocks.getModelChoice.mockResolvedValue([null, null]);
    renderCard();
    await screen.findByText("sk-ant-***configured");
    expect(await screen.findByRole("combobox", { name: "Choose everyday model" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Choose synthesis model" })).toBeInTheDocument();
  });
});

describe("OnDeviceModelCard", () => {
  afterEach(() => {
    mocks.getOnDeviceModel.mockReset();
    mocks.getSystemInfo.mockReset();
  });

  beforeEach(() => {
    mocks.getBackgroundAiEnabled.mockResolvedValue(true);
    mocks.getOnDeviceModel.mockResolvedValue({
      loaded: null,
      selected: "qwen3-4b-instruct-2507",
      models: [{
        id: "qwen3-4b-instruct-2507",
        display_name: "Qwen3 4B",
        param_count: "4B",
        ram_required_gb: 8,
        file_size_gb: 2.7,
        cached: false,
      }],
    });
    mocks.getSystemInfo.mockResolvedValue({
      total_ram_gb: 16,
      available_ram_gb: 10,
      has_metal: true,
      has_cuda: false,
      os: "macOS",
      arch: "arm64",
      recommended_builtin: "qwen3-4b-instruct-2507",
    });
  });

  // Defect 6 / spec §3.6 "metadata never truncates": the model spec line
  // (params · download size · RAM) is a system-authored fact line — it must
  // wrap, never truncate mid-word. `truncate` on this span was the bug.
  it("does not truncate the on-device model spec line", async () => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <OnDeviceModelCard />
      </QueryClientProvider>,
    );

    const specLine = await screen.findByTestId("on-device-model-spec");
    expect(specLine).toHaveTextContent("4B params");
    expect(specLine.className.split(/\s+/)).not.toContain("truncate");
  });

  it("gives the model picker Select a real accessible name", async () => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <OnDeviceModelCard />
      </QueryClientProvider>,
    );
    expect(await screen.findByRole("combobox", { name: "Choose on-device model" })).toBeInTheDocument();
  });

  it("shows an honest unavailable message instead of an empty, dead-end Select when the catalog is empty", async () => {
    mocks.getOnDeviceModel.mockResolvedValue({ loaded: null, selected: null, models: [] });
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <OnDeviceModelCard />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("Model catalog unavailable. Check your connection.")).toBeInTheDocument();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
  });

  // A model loaded from Settings used to sit in the pool while both jobs
  // stayed unpinned, so Activity said steeping was paused on a machine with a
  // running model.
  it("chooses a model loaded here for the jobs that have none", async () => {
    mocks.getOnDeviceModel.mockResolvedValue({
      loaded: null,
      selected: "qwen3-4b-instruct-2507",
      models: [{
        id: "qwen3-4b-instruct-2507",
        display_name: "Qwen3 4B",
        param_count: "4B",
        ram_required_gb: 8,
        file_size_gb: 2.7,
        cached: true,
      }],
    });
    mocks.downloadOnDeviceModel.mockResolvedValue(undefined);
    mocks.getResolvedRouting.mockResolvedValue({
      everyday: { source: "basic", model: null, mode: "unconfigured", pin: null },
      synthesis: { source: "none", model: null, mode: "unconfigured", pin: null },
      pool: {
        anthropic: { configured: false, everyday_model: null, synthesis_model: null },
        external: null,
        on_device: { selected: "qwen3-4b-instruct-2507", loaded: true },
      },
    });
    mocks.setSourcePin.mockResolvedValue(undefined);
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");
    render(
      <QueryClientProvider client={qc}>
        <OnDeviceModelCard />
      </QueryClientProvider>,
    );

    await userEvent.click(await screen.findByRole("button", { name: "Load" }));

    await waitFor(() => expect(mocks.setSourcePin).toHaveBeenCalledWith("on_device", "on_device", true));
    expect(mocks.downloadOnDeviceModel).toHaveBeenCalledWith("qwen3-4b-instruct-2507");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["resolvedRouting"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["activity"] });
  });
});

describe("compact Anthropic task model selects", () => {
  afterEach(() => {
    mocks.getModelChoice.mockReset();
    mocks.setModelChoice.mockReset();
  });

  beforeEach(() => {
    mocks.getModelChoice.mockResolvedValue([
      "claude-sonnet-4-6",
      "claude-opus-4-6",
    ]);
    mocks.setModelChoice.mockResolvedValue(undefined);
  });

  it("keeps Everyday editable, shows concise model names, and preserves Synthesis when saving", async () => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");
    render(
      <QueryClientProvider client={qc}>
        <RoutineModelSelect compact />
      </QueryClientProvider>,
    );

    const select = await screen.findByRole("combobox", { name: "Choose everyday model" });
    expect(screen.getByText("Model")).toBeInTheDocument();
    expect(screen.queryByText("Files and links new memories in the background")).not.toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Haiku 4.5" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Sonnet 4.6" })).toBeInTheDocument();
    expect(select.closest(".settings-task-field")).not.toBeNull();
    expect(select.closest(".settings-task-control")).not.toBeNull();

    await userEvent.selectOptions(select, "claude-haiku-4-5-20251001");

    await waitFor(() =>
      expect(mocks.setModelChoice).toHaveBeenCalledWith(
        "claude-haiku-4-5-20251001",
        "claude-opus-4-6",
      ),
    );
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["modelChoice"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["resolvedRouting"] });
  });

  it("keeps Synthesis editable and preserves Everyday when saving", async () => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");
    render(
      <QueryClientProvider client={qc}>
        <SynthesisModelSelect compact />
      </QueryClientProvider>,
    );

    const select = await screen.findByRole("combobox", { name: "Choose synthesis model" });
    expect(screen.getByText("Model")).toBeInTheDocument();
    expect(screen.queryByText("Drafts and updates your wiki pages in the background")).not.toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Opus 4.6" })).toBeInTheDocument();
    expect(select.closest(".settings-task-field")).not.toBeNull();
    expect(select.closest(".settings-task-control")).not.toBeNull();

    await userEvent.selectOptions(select, "claude-haiku-4-5-20251001");

    await waitFor(() =>
      expect(mocks.setModelChoice).toHaveBeenCalledWith(
        "claude-sonnet-4-6",
        "claude-haiku-4-5-20251001",
      ),
    );
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["modelChoice"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["resolvedRouting"] });
  });
});
