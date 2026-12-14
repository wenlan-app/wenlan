import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("sources, page export, and knowledge wrappers", () => {
  beforeEach(() => {
    vi.resetAllMocks();
  });

  it("accepts an optional typed edited revision without changing the legacy payload", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { acceptPendingRevision } = await import("../tauri");
    await acceptPendingRevision("target");
    expect(invoke).toHaveBeenLastCalledWith("accept_pending_revision", { sourceId: "target" });
    const edit = { expected_content: "Proposal", content: "Human correction" };
    await acceptPendingRevision("exact-card", edit);
    expect(invoke).toHaveBeenLastCalledWith("accept_pending_revision", { sourceId: "exact-card", edit });
  });

  it("listRegisteredSources calls list_registered_sources", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { listRegisteredSources } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    await listRegisteredSources();
    expect(invoke).toHaveBeenCalledWith("list_registered_sources");
  });

  it("lists local Zotero collections and registers one collection with its expected server and Space", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { listZoteroCollections, addZoteroSource } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({ server_id: "local", collections: [] });
    await listZoteroCollections();
    expect(invoke).toHaveBeenCalledWith("list_zotero_collections");
    await addZoteroSource("COLL", "local", "Research");
    expect(invoke).toHaveBeenLastCalledWith("add_zotero_source", { collectionKey: "COLL", expectedServerId: "local", space: "Research" });
  });

  it("addSource passes sourceType and path", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { addSource } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      id: "obsidian-vault",
      source_type: "obsidian",
      path: "/vault",
      status: "Active",
      last_sync: null,
      file_count: 0,
      memory_count: 0,
    });
    await addSource("obsidian", "/vault");
    expect(invoke).toHaveBeenCalledWith("add_source", {
      sourceType: "obsidian",
      path: "/vault",
    });
  });

  it("addSource passes followChanges only when the caller chooses", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { addSource } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({});
    await addSource("directory", "/notes", false);
    expect(invoke).toHaveBeenCalledWith("add_source", { sourceType: "directory", path: "/notes", followChanges: false });
  });

  it("setSourceFollowChanges passes id and followChanges", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { setSourceFollowChanges, sourceFollowsChanges } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({});
    await setSourceFollowChanges("obsidian-vault", true);
    expect(invoke).toHaveBeenCalledWith("set_source_follow_changes", { id: "obsidian-vault", followChanges: true });
    expect(sourceFollowsChanges({ status: "Paused" })).toBe(false);
    expect(sourceFollowsChanges({ status: "Active" })).toBe(true);
    expect(sourceFollowsChanges({ status: { Unavailable: "gone" } })).toBe(true);
  });

  it("removeSource passes id", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { removeSource } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined);
    await removeSource("obsidian-vault");
    expect(invoke).toHaveBeenCalledWith("remove_source", {
      id: "obsidian-vault",
    });
  });

  it("syncRegisteredSource passes id", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { syncRegisteredSource } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      files_found: 10,
      ingested: 5,
      skipped: 5,
      errors: 0,
    });
    await syncRegisteredSource("obsidian-vault");
    expect(invoke).toHaveBeenCalledWith("sync_registered_source", {
      id: "obsidian-vault",
    });
  });

  it("exportPageToObsidian passes pageId and vaultPath", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { exportPageToObsidian } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      path: "/path/to/file.md",
    });
    const result = await exportPageToObsidian("c123", "/vault");
    expect(result).toEqual({ path: "/path/to/file.md" });
    expect(invoke).toHaveBeenCalledWith("export_page_to_obsidian", {
      pageId: "c123",
      vaultPath: "/vault",
    });
  });

  it("exportPagesAsOkf passes targetDir and returns the export counts", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { exportPagesAsOkf } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      exported: 3,
      skipped: 1,
      failed: 0,
    });
    const result = await exportPagesAsOkf("/Users/someone/okf-bundle");
    expect(result).toEqual({ exported: 3, skipped: 1, failed: 0 });
    expect(invoke).toHaveBeenCalledWith("export_pages_as_okf", {
      targetDir: "/Users/someone/okf-bundle",
    });
  });

  it("isOkfExportDaemonTooOld matches the typed rejection as a string or an Error only", async () => {
    const { isOkfExportDaemonTooOld, OKF_EXPORT_ERROR_DAEMON_TOO_OLD } = await import("../tauri");
    expect(isOkfExportDaemonTooOld(OKF_EXPORT_ERROR_DAEMON_TOO_OLD)).toBe(true);
    expect(isOkfExportDaemonTooOld(new Error(OKF_EXPORT_ERROR_DAEMON_TOO_OLD))).toBe(true);
    expect(isOkfExportDaemonTooOld("Daemon request failed (409 Conflict)")).toBe(false);
    expect(isOkfExportDaemonTooOld(new Error("network down"))).toBe(false);
    expect(isOkfExportDaemonTooOld(undefined)).toBe(false);
  });

  it("testExternalLlm preserves the daemon response envelope", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { testExternalLlm } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      response: "hello",
    });

    const result = await testExternalLlm("http://localhost:11434/v1", "qwen3");

    expect(result.response).toBe("hello");
    expect(invoke).toHaveBeenCalledWith("test_external_llm", {
      endpoint: "http://localhost:11434/v1",
      model: "qwen3",
      apiKey: null,
    });
  });

  it("testExternalLlm passes apiKey through when supplied", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { testExternalLlm } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      response: "hello",
    });

    await testExternalLlm("http://localhost:11434/v1", "qwen3", "sk-secret");

    expect(invoke).toHaveBeenCalledWith("test_external_llm", {
      endpoint: "http://localhost:11434/v1",
      model: "qwen3",
      apiKey: "sk-secret",
    });
  });

  it("setExternalLlm preserves the stored key when apiKey is omitted", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { setExternalLlm } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined);

    await setExternalLlm("http://localhost:11434/v1", "qwen3");

    expect(invoke).toHaveBeenCalledWith("set_external_llm", {
      endpoint: "http://localhost:11434/v1",
      model: "qwen3",
      apiKey: null,
    });
  });

  it("setExternalLlm clears the stored key with an empty string", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { setExternalLlm } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined);

    await setExternalLlm(null, null, "");

    expect(invoke).toHaveBeenCalledWith("set_external_llm", {
      endpoint: null,
      model: null,
      apiKey: "",
    });
  });

  it("setExternalLlm replaces the stored key when apiKey is supplied", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { setExternalLlm } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined);

    await setExternalLlm(null, null, "sk-secret");

    expect(invoke).toHaveBeenCalledWith("set_external_llm", {
      endpoint: null,
      model: null,
      apiKey: "sk-secret",
    });
  });

  it("getExternalLlmKeyConfigured calls get_external_llm_key_configured", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { getExternalLlmKeyConfigured } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(true);

    const result = await getExternalLlmKeyConfigured();

    expect(result).toBe(true);
    expect(invoke).toHaveBeenCalledWith("get_external_llm_key_configured");
  });

  it("getOnDeviceModel calls get_on_device_model and returns model state", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { getOnDeviceModel } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      loaded: null,
      selected: "qwen3-4b-instruct-2507",
      models: [
        {
          id: "qwen3-4b-instruct-2507",
          display_name: "Qwen3 4B",
          param_count: "4B",
          ram_required_gb: 8,
          file_size_gb: 2.7,
          cached: false,
        },
      ],
    });

    const result = await getOnDeviceModel();

    expect(result.models[0].id).toBe("qwen3-4b-instruct-2507");
    expect(invoke).toHaveBeenCalledWith("get_on_device_model");
  });

  it("downloadOnDeviceModel passes modelId", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { downloadOnDeviceModel } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined);

    await downloadOnDeviceModel("qwen3-4b-instruct-2507");

    expect(invoke).toHaveBeenCalledWith("download_on_device_model", {
      modelId: "qwen3-4b-instruct-2507",
    });
  });

  it("getKnowledgePath calls get_knowledge_path", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { getKnowledgePath } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(
      "/home/user/Origin/knowledge",
    );
    await getKnowledgePath();
    expect(invoke).toHaveBeenCalledWith("get_knowledge_path");
  });

  it("reads and sets the menu bar panel destination", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { getOpenIn, setOpenIn } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(null);

    await expect(getOpenIn()).resolves.toBeNull();
    expect(invoke).toHaveBeenLastCalledWith("get_open_in");
    await setOpenIn("web");
    expect(invoke).toHaveBeenLastCalledWith("set_open_in", { openIn: "web" });
  });

  it("countKnowledgeFiles calls count_knowledge_files", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { countKnowledgeFiles } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(12);
    await countKnowledgeFiles();
    expect(invoke).toHaveBeenCalledWith("count_knowledge_files");
  });

  it("quitWenlanFull calls the Wenlan lifecycle command", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { quitWenlanFull } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined);
    await quitWenlanFull();
    expect(invoke).toHaveBeenCalledWith("quit_wenlan_full");
  });

  it("acknowledgeGuardedQuitRequest acknowledges the exact native delivery", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { acknowledgeGuardedQuitRequest } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(true);
    await acknowledgeGuardedQuitRequest(8, 2);
    expect(invoke).toHaveBeenCalledWith("acknowledge_guarded_quit_request", {
      requestId: 8,
      deliveryId: 2,
    });
  });

  it("cancelGuardedQuitRequest clears only the current native quit guard", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { cancelGuardedQuitRequest } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(true);
    await cancelGuardedQuitRequest(8, 3);
    expect(invoke).toHaveBeenCalledWith("cancel_guarded_quit_request", {
      requestId: 8,
      deliveryId: 3,
    });
  });

  // CHANGED IN ROUND 6 WITH THE COMMAND. `get_wenlan_mcp_entry` used to
  // resolve with a bare `{command, args}`, which is byte-for-byte what a
  // search that could not determine one of its inputs returned as well — the
  // D3 boundary defect. The report keeps the two apart, and the entry written
  // into a user's config file stays exactly `{command, args}` (see
  // `WenlanMcpEntryReport`).
  it("getWenlanMcpEntry returns the entry and what the search could not determine", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { getWenlanMcpEntry } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue({
      entry: { command: "npx", args: ["-y", "wenlan-mcp"] },
      undetermined: [
        {
          input: "WENLAN_MCP_DEV_BIN",
          blocked: "WENLAN_MCP_DEV_BIN",
          error: "environment variable was not valid Unicode",
        },
      ],
    });

    const result = await getWenlanMcpEntry();

    expect(result.entry.command).toBe("npx");
    expect(result.entry.args).toEqual(["-y", "wenlan-mcp"]);
    expect(result.undetermined).toHaveLength(1);
    expect(result.undetermined[0].input).toBe("WENLAN_MCP_DEV_BIN");
    expect(invoke).toHaveBeenCalledWith("get_wenlan_mcp_entry");
  });

  it("writeMcpConfig returns the inputs the resolver could not determine", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { writeMcpConfig } = await import("../tauri");
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([]);

    // An EMPTY array is a measurement — every resolver input was read — and it
    // is a different value from a non-empty one, which is the whole point.
    await expect(writeMcpConfig("cursor")).resolves.toEqual([]);
    expect(invoke).toHaveBeenCalledWith("write_mcp_config", { clientType: "cursor" });
  });
});
