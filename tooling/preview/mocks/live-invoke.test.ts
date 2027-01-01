// SPDX-License-Identifier: AGPL-3.0-only
import { readdirSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULTS, HANDLERS, liveInvoke } from "../../../app/ui/web/live-invoke";
import { createOwnerRulesFixture } from "../rulesOwnerFixture";
import { SkillsFixture } from "../../../app/e2e/tauriMock/skills";

const __dirname = dirname(fileURLToPath(import.meta.url));
const TAURI_TS_PATH = resolve(__dirname, "../../../app/ui/lib/tauri.ts");

describe("skill removal fixture preview", () => {
  it("names delivered personal folders and identifies the shared Codex root", async () => {
    const fixture = createOwnerRulesFixture();
    expect(fixture("skills_remove_preview", { name: "orca-cli" }, false)).toEqual({
      folders: ["~/.claude/skills/orca-cli", "~/.agents/skills/orca-cli"], shared: true,
    });
    expect(fixture("skills_remove_preview", { name: "frontend-design" }, false)).toEqual({ folders: [], shared: false });
    fixture("skills_import_local", { names: ["harness-retro"] }, false);
    expect(fixture("skills_remove_preview", { name: "harness-retro" }, false)).toEqual({
      folders: ["~/.claude/skills/harness-retro", "~/.agents/skills/harness-retro", "~/.copilot/skills/harness-retro", "~/.cursor/skills/harness-retro", "~/.gemini/skills/harness-retro", "~/.gemini/config/skills/harness-retro", "~/.config/opencode/skills/harness-retro", "~/.config/muse/skills/harness-retro"],
      shared: true,
    });
    fixture("skills_import_local", { names: ["last30days"] }, false);
    expect(fixture("skills_remove_preview", { name: "last30days" }, false)).toEqual({ folders: [], shared: false });
  });

  it("e2e skill mock previews and removes the exact shared local folder", () => {
    const fixture = new SkillsFixture();
    expect(fixture.invoke("skills_remove_preview", { name: "sql-style", tool: "codexcli" })).toEqual({ folders: ["~/.agents/skills/sql-style"], shared: true });
    expect(fixture.invoke("skills_remove", { name: "sql-style", tool: "codexcli", shared: true, expectedFolders: ["~/.agents/skills/sql-style"] })).toEqual({ removed: "sql-style", folders: ["~/.agents/skills/sql-style"] });
  });
});

describe("live background AI preference", () => {
  afterEach(() => { vi.unstubAllGlobals(); });

  it.each([false, true, undefined])("reads modern or legacy consent: %s", async (enabled) => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ background_ai_enabled: enabled })));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("get_background_ai_enabled")).resolves.toBe(enabled ?? true);
    expect(fetch).toHaveBeenCalledWith("/daemon/api/config", expect.objectContaining({ method: "GET" }));
  });

  it.each([false, true])("writes only explicit consent and checks acknowledgment: %s", async (enabled) => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ background_ai_enabled: enabled })));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("set_background_ai_enabled", { enabled })).resolves.toBeUndefined();
    expect(fetch).toHaveBeenCalledWith("/daemon/api/config", expect.objectContaining({ method: "PUT", body: JSON.stringify({ background_ai_enabled: enabled }) }));
  });

  it("rejects a legacy daemon that ignored consent instead of reporting success", async () => {
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("set_background_ai_enabled", { enabled: false })).rejects.toThrow("does not support");
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});

describe("live pasted-link sources", () => {
  afterEach(() => { vi.unstubAllGlobals(); });

  it("ux_hand_9: reads and saves pages in chat, and refuses an older daemon", async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ pages_in_chat: false })));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("get_pages_in_chat")).resolves.toBe(false);
    await expect(liveInvoke("set_pages_in_chat", { on: false })).resolves.toBeUndefined();
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/config", expect.objectContaining({ method: "PUT", body: JSON.stringify({ pages_in_chat: false }) }));
    fetch.mockImplementation(async () => new Response("{}"));
    await expect(liveInvoke("get_pages_in_chat")).resolves.toBeNull();
    await expect(liveInvoke("set_pages_in_chat", { on: false })).rejects.toThrow("does not support");
  });

  it("creates through the create-only route and maps only a conflict", async () => {
    const fetch = vi.fn(async () => new Response("exists", { status: 409 }));
    vi.stubGlobal("fetch", fetch);
    const req = { url: "https://example.com/a", content: "x", create_only: true };
    await expect(liveInvoke("ingest_webpage", { req })).rejects.toThrow("WEBPAGE_ALREADY_EXISTS");
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch).toHaveBeenCalledWith("/daemon/api/ingest/webpage/create", expect.objectContaining({ method: "POST" }));
  });

  it("deletes a webpage source by encoded url and lists files in a Space", async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ files: [{ source: "webpage" }] })));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("delete_file_chunks", { source: "webpage", sourceId: "https://example.com/a?b" });
    expect(fetch).toHaveBeenCalledWith("/daemon/api/documents/webpage/https%3A%2F%2Fexample.com%2Fa%3Fb", expect.objectContaining({ method: "DELETE" }));
    await expect(liveInvoke("list_indexed_files", { space: "Work" })).resolves.toEqual([{ source: "webpage" }]);
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/indexed-files?space=Work", expect.objectContaining({ method: "GET" }));
  });
});

describe("held memory update", () => {
  afterEach(() => { vi.unstubAllGlobals(); });
  it("ux_mem_7_web_sends_content_confirmation_and_expected_content", async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ ok: true })));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("update_memory_cmd", { sourceId: "mem-1", content: "New.", confirmed: true, expectedContent: "Old." });
    expect(fetch).toHaveBeenCalledWith("/daemon/api/memory/mem-1/update", expect.objectContaining({
      method: "PUT", body: JSON.stringify({ content: "New.", expected_content: "Old.", confirmed: true }),
    }));
  });

  it("ux_mem_7_web_neither_forgets_without_permanent_deletion", async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ deleted: true, restorable: true })));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("delete_memory", { sourceId: "mem-1", permanent: false });
    expect(fetch).toHaveBeenCalledWith("/daemon/api/memory/delete/mem-1", expect.objectContaining({ method: "DELETE" }));
    await liveInvoke("delete_memory", { sourceId: "mem-1" });
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/memory/delete/mem-1?permanent=true", expect.objectContaining({ method: "DELETE" }));
  });
});

/** Every command name passed to invoke(...) in app/ui/lib/tauri.ts — both the
 *  plain `invoke("name", ...)` form and the generic-typed `invoke<T>("name")`
 *  form. */
function invokedCommands(source: string): Set<string> {
  const re = /\binvoke[A-Za-z]*(?:<[^>]*>)?\(\s*"([a-z0-9_]+)"/g;
  const out = new Set<string>();
  let m: RegExpExecArray | null;
  while ((m = re.exec(source))) out.add(m[1]);
  return out;
}

describe("liveInvoke list_all_tags", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("preserves the full TagData shape (tags + document_tags)", async () => {
    const payload = {
      tags: ["alpha", "beta"],
      document_tags: { "memory::m1": ["alpha"] },
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify(payload), { status: 200 })),
    );

    const result = (await liveInvoke("list_all_tags")) as {
      tags: string[];
      document_tags: Record<string, string[]>;
    };

    expect(result.tags).toEqual(["alpha", "beta"]);
    expect(result.document_tags).toEqual({ "memory::m1": ["alpha"] });
  });
});

describe("liveInvoke Page editor support", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("reads the daemon version and records diagnostics without network content", async () => {
    const fetch = vi.fn(async () =>
      new Response(JSON.stringify({ version: "0.14.1" }), { status: 200 })
    );
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("daemon_version")).resolves.toBe("0.14.1");
    await expect(liveInvoke("record_page_editor_diagnostic", {
      event: "editor_fallback",
      reason: "load",
    })).resolves.toBeNull();
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});

describe("liveInvoke knowledge folders and Page moves", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("reads the actual page storage path instead of a preview placeholder", async () => {
    const path = "/isolated/wenlan/pages";
    const fetch = vi.fn(async () => new Response(JSON.stringify({ path }), { status: 200 }));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("get_knowledge_path")).resolves.toBe(path);
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/knowledge/path",
      expect.objectContaining({ method: "GET", body: undefined }),
    );
  });

  it("returns the daemon folder listing unchanged", async () => {
    const response = {
      folders: [{ path: "研究/知識庫", parent_path: "研究", name: "知識庫" }],
      truncated: true,
    };
    const fetch = vi.fn(async () => new Response(JSON.stringify(response), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("knowledge_folders_list")).resolves.toEqual(response);
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/knowledge/folders",
      expect.objectContaining({ method: "GET", body: undefined }),
    );
  });

  it("creates a Unicode folder at the Wiki root with the daemon wire shape", async () => {
    const response = { path: "知識庫" };
    const fetch = vi.fn(async () => new Response(JSON.stringify(response), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("knowledge_folder_create", {
      parentPath: "",
      name: "知識庫",
    })).resolves.toEqual(response);
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/knowledge/folders",
      expect.objectContaining({
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ parent_path: "", name: "知識庫" }),
      }),
    );
  });

  it("moves daemon Pages with encoded IDs and preserves the daemon response", async () => {
    const response = { storage_path: "研究/知識庫/筆記.md", operation_id: "move-1" };
    const fetch = vi.fn(async () => new Response(JSON.stringify(response), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("page_move", {
      id: "page/with space",
      expectedStoragePath: "old.md",
      folderPath: "研究/知識庫",
      operationId: "move-1",
    })).resolves.toEqual(response);
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/pages/page%2Fwith%20space/move",
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ "content-type": "application/json", "x-wenlan-caller": "person" }),
        body: JSON.stringify({
          expected_storage_path: "old.md",
          folder_path: "研究/知識庫",
          operation_id: "move-1",
        }),
      }),
    );
  });

  it("renames daemon Pages with an encoded ID and the expected-version wire field", async () => {
    const response = { id: "page/with space", title: "Renamed title", version: 8 };
    const fetch = vi.fn(async () => new Response(JSON.stringify(response), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("rename_page", {
      id: "page/with space",
      title: "Renamed title",
      expectedVersion: 7,
    })).resolves.toEqual(response);
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/pages/page%2Fwith%20space/rename",
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ "content-type": "application/json", "x-wenlan-caller": "person" }),
        body: JSON.stringify({ title: "Renamed title", expected_version: 7 }),
      }),
    );
  });

  it("propagates the daemon HttpError for a rejected folder mutation", async () => {
    const body = JSON.stringify({ error: "folder is outside the writable root" });
    const fetch = vi.fn(async () => new Response(body, { status: 422 }));
    vi.stubGlobal("fetch", fetch);
    vi.spyOn(console, "warn").mockImplementation(() => {});

    await expect(liveInvoke("knowledge_folder_create", {
      parentPath: "",
      name: "Denied",
    })).rejects.toMatchObject({ status: 422, body, message: body });
  });

  it("rejects moving preview-authored Pages without a network request", async () => {
    const fetch = vi.fn(() => Promise.reject(new Error("local Page must not reach the daemon")));
    vi.stubGlobal("fetch", fetch);
    const created = (await liveInvoke("create_page", {
      title: "Local preview Page",
      content: "This Page has no daemon-backed file.",
      space: null,
    })) as { id: string };

    await expect(liveInvoke("page_move", {
      id: created.id,
      expectedStoragePath: "Local preview Page.md",
      folderPath: "研究",
      operationId: "move-local",
    })).rejects.toThrow("preview cannot move its local file");
    expect(fetch).not.toHaveBeenCalled();
  });
});

describe("liveInvoke source annotations and entity type changes", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("reads a source annotation with the exact source identity and Space selector", async () => {
    const response = {
      source: "webpage",
      source_id: "https://例.com/a?q=1&k=二#frag",
      notes: "Keep this source description.",
      page_ids: [],
      version: 3,
      updated_at: 1_791_680_000,
      pages: [],
    };
    const fetch = vi.fn(async () => new Response(JSON.stringify(response), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("get_source_annotation", {
      source: "webpage",
      sourceId: response.source_id,
      space: "專案 & R+D",
    })).resolves.toEqual(response);

    expect(fetch).toHaveBeenCalledWith(
      `/daemon/api/source-annotations?source=webpage&source_id=${encodeURIComponent(response.source_id)}&space=${encodeURIComponent("專案 & R+D")}`,
      expect.objectContaining({ method: "GET" }),
    );
  });

  it("writes the typed annotation request and preserves daemon version conflicts", async () => {
    const req = {
      source: "webpage",
      source_id: "https://example.test/article",
      space: "Research",
      expected_version: 4,
      notes: "A useful source.",
      page_ids: ["page-1"],
    };
    const saved = {
      source: req.source,
      source_id: req.source_id,
      notes: req.notes,
      page_ids: req.page_ids,
      version: 5,
      updated_at: 1_791_680_000,
      pages: [{ id: "page-1", title: "Research note" }],
    };
    const fetch = vi.fn(async () => new Response(JSON.stringify(saved), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("update_source_annotation", { req })).resolves.toEqual(saved);
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/source-annotations",
      expect.objectContaining({ method: "POST", body: JSON.stringify(req) }),
    );

    const conflictBody = JSON.stringify({ error: "source annotation version conflict; current version is 5" });
    vi.stubGlobal("fetch", vi.fn(async () => new Response(conflictBody, { status: 409 })));
    await expect(liveInvoke("update_source_annotation", { req })).rejects.toMatchObject({
      status: 409,
      body: conflictBody,
    });
  });

  it("changes an entity type using the scoped daemon route and success response", async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ ok: true }), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("change_entity_type_cmd", {
      entityId: "entity/with space",
      entityType: "organization",
    })).resolves.toBeUndefined();
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/memory/entities/entity%2Fwith%20space/type",
      expect.objectContaining({
        method: "PUT",
        body: JSON.stringify({ entity_type: "organization" }),
      }),
    );
  });
});

describe("liveInvoke authored Page preview", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("creates and reads a synthetic Page without writing to the live daemon", async () => {
    const fetch = vi.fn(() => Promise.reject(new Error("preview creation must stay local")));
    vi.stubGlobal("fetch", fetch);

    const created = (await liveInvoke("create_page", {
      title: "Preview-only Page",
      content: "A fixture-safe draft.",
      space: null,
    })) as { id: string; attached_to: string | null; warnings: string[] };
    const page = (await liveInvoke("get_page", { id: created.id })) as {
      id: string;
      title: string;
      creation_kind: string;
    };

    expect(created.attached_to).toBeNull();
    expect(page).toMatchObject({
      id: created.id,
      title: "Preview-only Page",
      creation_kind: "authored",
    });
    expect(fetch).not.toHaveBeenCalled();
  });

  it("deletes a synthetic Page locally without mutating the live daemon", async () => {
    const fetch = vi.fn(() => Promise.reject(new Error("synthetic deletion must stay local")));
    vi.stubGlobal("fetch", fetch);
    const created = await liveInvoke("create_page", {
      title: "Delete locally",
      content: "Preview-only content.",
      space: null,
    }) as { id: string };

    await expect(liveInvoke("delete_page", { id: created.id })).resolves.toBeNull();
    await expect(liveInvoke("get_page", { id: created.id })).resolves.toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("maps daemon-backed Page deletion to DELETE rather than Archive", async () => {
    const fetch = vi.fn(async () =>
      new Response(JSON.stringify({ status: "deleted" }), { status: 200 })
    );
    vi.stubGlobal("fetch", fetch);

    await liveInvoke("delete_page", { id: "remote-page" });

    // The app's Delete is the person's own gesture: a permanent delete that
    // carries the person marker (UX-WHO-7).
    expect(fetch).toHaveBeenCalledWith(
      "/daemon/api/pages/remote-page?permanent=true",
      expect.objectContaining({
        method: "DELETE",
        headers: expect.objectContaining({ "x-wenlan-caller": "person" }),
      }),
    );
  });

  it("sends the person marker on every answer only the person may give (UX-WHO-2)", async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({}), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    const calls: Array<[string, Record<string, unknown>, string]> = [
      ["accept_pending_revision", { sourceId: "mem_1" }, "/daemon/api/memory/revision/mem_1/accept"],
      ["accept_sentence_proposal", { pageId: "p", proposalId: "sp" }, "/daemon/api/pages/p/sentences/proposals/sp/accept"],
      ["reject_sentence_proposal", { pageId: "p", proposalId: "sp" }, "/daemon/api/pages/p/sentences/proposals/sp/reject"],
      ["revert_page_sentences", { pageId: "p", version: 2 }, "/daemon/api/pages/p/sentences/revert"],
      ["flag_page_sentence", { pageId: "p", sentenceHash: "h" }, "/daemon/api/pages/p/sentences/flag"],
      ["answer_thing_map_proposal", { id: "t", revision: 1, accept: true, proposalId: "mp" }, "/daemon/api/things/t/map/ops"],
      ["rename_thing", { id: "t", title: "New" }, "/daemon/api/things/t"],
      ["get_conversation_lines", { sessionId: "s" }, "/daemon/api/sessions/s/lines"],
      ["search_conversations", { query: "q" }, "/daemon/api/conversations/search?q=q&limit=5"],
      ["get_memory_said", { sourceId: "m" }, "/daemon/api/memories/m/said"],
      ["get_session_detail", { sessionId: "s" }, "/daemon/api/sessions/s"],
      ["get_thing", { id: "t" }, "/daemon/api/things/t"],
      ["hide_thing", { id: "t" }, "/daemon/api/things/t/hide"],
      ["answer_thing_merge", { id: "t", otherId: "u", merge: true }, "/daemon/api/things/t/merge"],
      ["undo_thing_dream", { id: "t" }, "/daemon/api/things/t/dream/undo"],
      ["undo_nights", { since: 1 }, "/daemon/api/things/nights/undo"],
      ["move_session_thing", { sessionId: "s", fromThingId: "t", toThingId: "u" }, "/daemon/api/sessions/s/things/move"],
    ];
    for (const [command, args, url] of calls) {
      await liveInvoke(command, args);
      expect(fetch, command).toHaveBeenLastCalledWith(
        url,
        expect.objectContaining({
          headers: expect.objectContaining({ "x-wenlan-caller": "person" }),
        }),
      );
    }
  });

  it("models partial draft snapshots, CAS updates, publish, discard, and title conflicts in memory", async () => {
    const fetch = vi.fn(async (input: RequestInfo | URL, _init?: RequestInit) =>
      new Response(JSON.stringify(
        String(input).endsWith("/api/spaces")
          ? [{ name: "Wenlan" }]
          : { pages: [] },
      ), { status: 200 })
    );
    vi.stubGlobal("fetch", fetch);

    const draft = (await liveInvoke("create_page_draft", {
      clientDraftId: "page_00000000-0000-4000-8000-000000000011",
      title: "",
      content: "  partial body  \n",
      space: " Wenlan ",
    })) as { id: string; version: number; status: string; content: string; space: string };
    expect(draft).toMatchObject({
      version: 1,
      status: "draft",
      content: "  partial body  \n",
      space: "Wenlan",
    });

    await expect(liveInvoke("update_page_draft", {
      id: draft.id,
      expectedVersion: 1,
      title: " ",
      content: "\n",
      space: "Wenlan",
    })).rejects.toThrow('"code":"invalid_page_draft"');

    await expect(liveInvoke("update_page_draft", {
      id: draft.id,
      expectedVersion: 0,
      title: "Wrong version",
      content: "Body",
      space: null,
    })).rejects.toThrow('"code":"draft_version_conflict"');

    const updated = (await liveInvoke("update_page_draft", {
      id: draft.id,
      expectedVersion: 1,
      title: "Preview draft",
      content: "  publish body  ",
      space: null,
    })) as { id: string; version: number; status: string };
    expect(updated).toMatchObject({ id: draft.id, version: 2, status: "draft" });

    const published = (await liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: 2,
    })) as { id: string; version: number; status: string; review_status: string };
    expect(published).toMatchObject({
      id: draft.id,
      version: 3,
      status: "active",
      review_status: "unconfirmed",
    });

    const disposable = (await liveInvoke("create_page_draft", {
      clientDraftId: "page_00000000-0000-4000-8000-000000000012",
      title: "Discard me",
      content: "",
      space: null,
    })) as { id: string; version: number };
    await expect(liveInvoke("discard_page_draft", {
      id: disposable.id,
      expectedVersion: disposable.version,
    })).resolves.toBeNull();
    await expect(liveInvoke("get_page", { id: disposable.id })).resolves.toBeNull();

    await liveInvoke("create_page", {
      title: "Collision title",
      content: "Existing active body",
      space: null,
    });
    const collision = (await liveInvoke("create_page_draft", {
      clientDraftId: "page_00000000-0000-4000-8000-000000000013",
      title: " Collision title ",
      content: "Draft body",
      space: null,
    })) as { id: string; version: number };
    await expect(liveInvoke("publish_page_draft", {
      id: collision.id,
      expectedVersion: collision.version,
    })).rejects.toThrow('"code":"page_title_conflict"');

    expect(fetch).toHaveBeenCalled();
    for (const [, init] of fetch.mock.calls) {
      expect(init).toMatchObject({ method: "GET" });
    }
  });

  it("deduplicates an ambiguous create retry by its client-generated draft id", async () => {
    const input = {
      clientDraftId: "page_22222222-2222-4222-8222-222222222222",
      title: "Preview retry",
      content: "The response may have been lost.",
      space: null,
    };

    const first = await liveInvoke("create_page_draft", input);
    const retried = await liveInvoke("create_page_draft", input);

    expect(retried).toEqual(first);
    expect(retried).toMatchObject({ id: input.clientDraftId, version: 1 });
  });

  it("requires client draft ids to use the canonical page_<uuid-v4> form", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);

    for (const clientDraftId of [
      "caller-controlled-primary-key",
      "page_00000000-0000-0000-8000-000000000001",
      "page_00000000-0000-4000-0000-000000000001",
      "page_00000000000040008000000000000001",
      "page_00000000-0000-4000-8000-000000000001-extra",
    ]) {
      await expect(liveInvoke("create_page_draft", {
        clientDraftId,
        title: "Invalid id",
        content: "Body",
        space: null,
      })).rejects.toThrow("Page draft id must use the page_<uuid-v4> format");
    }

    expect(fetch).not.toHaveBeenCalled();
  });

  it("replays only the immutable first create request", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify([{ name: "Wenlan" }]), { status: 200 })
      ),
    );
    const original = {
      clientDraftId: "page_33333333-3333-4333-8333-333333333333",
      title: "Replay identity",
      content: "Exact body  \n",
      space: "Wenlan",
    };

    const created = await liveInvoke("create_page_draft", original);
    const replayed = await liveInvoke("create_page_draft", original);

    expect(replayed).toEqual(created);
    expect(replayed).toMatchObject({ space: "Wenlan", version: 1 });
    await expect(liveInvoke("create_page_draft", {
      ...original,
      space: "missing-after-rename",
    })).rejects.toThrow('"code":"page_draft_id_conflict"');
    await expect(liveInvoke("create_page_draft", {
      ...original,
      content: "Different body",
      space: "missing-after-rename",
    })).rejects.toThrow('"code":"page_draft_id_conflict"');
  });

  it("replays an exact ambiguous update but rejects a divergent stale update", async () => {
    const draft = await liveInvoke("create_page_draft", {
      clientDraftId: "page_33333333-3333-4333-8333-333333333334",
      title: "Update replay",
      content: "Original",
      space: null,
    }) as { id: string; version: number };
    const request = {
      id: draft.id,
      expectedVersion: draft.version,
      title: "Update replay",
      content: "Committed",
      space: null,
    };

    const committed = await liveInvoke("update_page_draft", request);
    const replayed = await liveInvoke("update_page_draft", request);

    expect(replayed).toEqual(committed);
    await expect(liveInvoke("update_page_draft", {
      ...request,
      content: "Different",
    })).rejects.toThrow('"code":"draft_version_conflict"');
  });

  it("keeps a scrubbed UUID tombstone after discard", async () => {
    const request = {
      clientDraftId: "page_33333333-3333-4333-8333-333333333335",
      title: "Discarded",
      content: "Sensitive draft body",
      space: null,
    };
    const draft = await liveInvoke("create_page_draft", request) as {
      id: string;
      version: number;
    };
    await liveInvoke("discard_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    });

    await expect(liveInvoke("create_page_draft", request))
      .rejects.toThrow('"code":"page_draft_id_conflict"');
    await expect(liveInvoke("create_page_draft", {
      ...request,
      title: "Different",
      content: "Request",
    })).rejects.toThrow('"code":"page_draft_id_conflict"');
    await expect(liveInvoke("get_page", { id: draft.id })).resolves.toBeNull();
  });

  it("rejects unregistered nonblank Spaces while treating whitespace and null as unscoped", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify([{ name: "Wenlan" }]), { status: 200 })
      ),
    );

    await expect(liveInvoke("create_page_draft", {
      clientDraftId: "page_44444444-4444-4444-8444-444444444441",
      title: "Strict scope",
      content: "Body",
      space: "missing",
    })).rejects.toThrow('Space "missing" is not registered');

    const whitespace = await liveInvoke("create_page_draft", {
      clientDraftId: "page_44444444-4444-4444-8444-444444444442",
      title: "Whitespace scope",
      content: "Body",
      space: " \n ",
    });
    const unscoped = await liveInvoke("create_page_draft", {
      clientDraftId: "page_44444444-4444-4444-8444-444444444443",
      title: "Null scope",
      content: "Body",
      space: null,
    });

    expect(whitespace).toMatchObject({ space: null, domain: null });
    expect(unscoped).toMatchObject({ space: null, domain: null });
  });

  it("reports stale versions before validating an updated Space", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify([{ name: "Wenlan" }]), { status: 200 })
      ),
    );
    const draft = await liveInvoke("create_page_draft", {
      clientDraftId: "page_55555555-5555-4555-8555-555555555555",
      title: "Update precedence",
      content: "Body",
      space: "Wenlan",
    }) as { id: string };

    await expect(liveInvoke("update_page_draft", {
      id: draft.id,
      expectedVersion: 0,
      title: "Stale",
      content: "Stale body",
      space: "missing",
    })).rejects.toThrow('"code":"draft_version_conflict"');

    await expect(liveInvoke("update_page_draft", {
      id: draft.id,
      expectedVersion: 1,
      title: "Current",
      content: "Current body",
      space: "missing",
    })).rejects.toThrow('Space "missing" is not registered');
  });

  it("replays only the immediately committed active Page after an ambiguous publish", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify({ pages: [], version: "0.14.1" }), {
          status: 200,
        })
      ),
    );
    const draft = await liveInvoke("create_page_draft", {
      clientDraftId: "page_77777777-7777-4777-8777-777777777777",
      title: "Publish retry",
      content: "Body",
      space: null,
    }) as { id: string; version: number };

    const published = await liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    });
    const replayed = await liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    });

    expect(replayed).toEqual(published);
    expect(replayed).toMatchObject({ status: "active", version: draft.version + 1 });
    for (const expectedVersion of [draft.version - 1, draft.version + 2]) {
      await expect(liveInvoke("publish_page_draft", {
        id: draft.id,
        expectedVersion,
      })).rejects.toThrow(
        `"code":"draft_version_conflict","error":"Page draft changed since it was loaded","current_version":${draft.version + 1}`,
      );
    }
    await expect(liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version + 1,
    })).rejects.toThrow("is not a draft");

    await liveInvoke("update_page", {
      id: draft.id,
      content: "Later edit",
      expectedVersion: draft.version + 1,
      callerId: "wenlan-app",
      operationId: "op_publish-retry-later-edit",
    });
    await expect(liveInvoke("get_page", { id: draft.id })).resolves.toMatchObject({
      content: "Later edit",
      version: draft.version + 2,
    });
    await expect(liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    })).rejects.toThrow(
      `"code":"draft_version_conflict","error":"Page draft changed since it was loaded","current_version":${draft.version + 2}`,
    );
  });

  it("publishes and stores the backend-canonical body without reserved Sources blocks", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify({ pages: [] }), { status: 200 })
      ),
    );
    const start = "<!-- origin:sources:start -->";
    const end = "<!-- origin:sources:end -->";
    const raw = `Lead prose  \n\n${start}\n## Sources\n- [[mem_1]]\n${end}\n\nTail prose  \n\n`;
    const expected = "Lead prose\n\nTail prose";
    const draft = await liveInvoke("create_page_draft", {
      clientDraftId: "page_99999999-9999-4999-8999-999999999999",
      title: "Canonical publish",
      content: raw,
      space: null,
    }) as { id: string; version: number };

    await expect(liveInvoke("get_page", { id: draft.id })).resolves.toMatchObject({
      content: raw,
      status: "draft",
    });

    const published = await liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    });
    const stored = await liveInvoke("get_page", { id: draft.id });

    expect(published).toMatchObject({ content: expected });
    expect(stored).toMatchObject({ content: expected });
  });

  it("replays an exact published Page update receipt and rejects a divergent operation identity", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify({ pages: [], version: "0.14.1" }), {
          status: 200,
        })
      ),
    );
    const draft = await liveInvoke("create_page_draft", {
      clientDraftId: "page_99999999-9999-4999-8999-999999999998",
      title: "Published update replay",
      content: "Initial body",
      space: null,
    }) as { id: string; version: number };
    const published = await liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    }) as { version: number };
    const request = {
      id: draft.id,
      content: "Exact updated body  \n",
      expectedVersion: published.version,
      callerId: "wenlan-app",
      operationId: "op_published_exact_replay",
    };

    await expect(liveInvoke("update_page", request)).resolves.toEqual({
      outcome: "saved",
    });
    await expect(liveInvoke("update_page", request)).resolves.toEqual({
      outcome: "saved",
    });
    await expect(liveInvoke("update_page", {
      ...request,
      content: "Divergent body",
    })).resolves.toEqual({
      outcome: "conflict",
      message: "operation identity was already used for different page content",
    });
    await expect(liveInvoke("get_page", { id: draft.id })).resolves.toMatchObject({
      content: request.content,
      version: published.version + 1,
    });
  });

  it("rechecks the daemon floor before a daemon-backed Page save", async () => {
    const fetch = vi.fn(async (input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url === "/daemon/api/health") {
        return new Response(JSON.stringify({ version: "0.14.0" }), {
          status: 200,
        });
      }
      throw new Error(`unexpected request: ${url}`);
    });
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("update_page", {
      id: "remote-page-save-floor",
      content: "# Local draft\n",
      expectedVersion: 7,
      callerId: "wenlan-app",
      operationId: "op_remote_save_floor",
    })).resolves.toEqual({
      outcome: "upgrade_required",
      reportedVersion: "0.14.0",
      requiredFloor: "0.14.1",
    });
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("does not treat a reserved Sources block as meaningful draft content", async () => {
    const sourcesOnly = "<!-- origin:sources:start -->\n## Sources\n- [[mem_1]]\n<!-- origin:sources:end -->";

    await expect(liveInvoke("create_page_draft", {
      clientDraftId: "page_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
      title: " ",
      content: sourcesOnly,
      space: null,
    })).rejects.toThrow('"code":"invalid_page_draft"');

    const draft = await liveInvoke("create_page_draft", {
      clientDraftId: "page_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
      title: "Temporary title",
      content: "",
      space: null,
    }) as { id: string; version: number };
    await expect(liveInvoke("update_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
      title: " ",
      content: sourcesOnly,
      space: null,
    })).rejects.toThrow('"code":"invalid_page_draft"');
  });

  it("rejects a Space-only empty draft instead of creating an impossible local row", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("create_page_draft", {
      clientDraftId: "page_00000000-0000-4000-8000-000000000014",
      title: "   ",
      content: "\n ",
      space: "Wenlan",
    })).rejects.toThrow('"code":"invalid_page_draft"');

    expect(fetch).not.toHaveBeenCalled();
  });

  it("checks daemon-backed active Pages before publishing a synthetic draft", async () => {
    const remotePage = {
      id: "remote-existing",
      title: "Remote collision",
      content: "Existing body",
      space: "Remote scope",
      domain: "Remote scope",
      status: "active",
      version: 1,
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input) =>
        new Response(JSON.stringify(
          String(input).endsWith("/api/spaces")
            ? [{ name: "Remote scope" }]
            : { pages: [remotePage] },
        ), { status: 200 })
      ),
    );

    const draft = (await liveInvoke("create_page_draft", {
      clientDraftId: "page_00000000-0000-4000-8000-000000000015",
      title: " remote COLLISION ",
      content: "Synthetic body",
      space: "Remote scope",
    })) as { id: string; version: number };

    await expect(liveInvoke("publish_page_draft", {
      id: draft.id,
      expectedVersion: draft.version,
    })).rejects.toThrow(
      '"existing_page_id":"remote-existing"',
    );
  });

  it("matches backend Unicode lowercase independently of the host locale", async () => {
    const nativeLocaleLowercase = String.prototype.toLocaleLowerCase;
    const localeLowercase = vi
      .spyOn(String.prototype, "toLocaleLowerCase")
      .mockImplementation(function (this: string) {
        return nativeLocaleLowercase.call(this, "tr");
      });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input) =>
        new Response(JSON.stringify(
          String(input).endsWith("/api/spaces")
            ? [{ name: "Preview locale parity" }]
            : { pages: [] },
        ), { status: 200 })
      ),
    );

    try {
      await liveInvoke("create_page", {
        title: "I ΣΧΕΔΙΟ ПРОЕКТ",
        content: "Existing locale-sensitive title.",
        space: "Preview locale parity",
      });
      const draft = await liveInvoke("create_page_draft", {
        clientDraftId: "page_00000000-0000-4000-8000-000000000016",
        title: "i σχεδιο проект",
        content: "Draft body",
        space: "Preview locale parity",
      }) as { id: string; version: number };

      await expect(liveInvoke("publish_page_draft", {
        id: draft.id,
        expectedVersion: draft.version,
      })).rejects.toThrow('"code":"page_title_conflict"');
    } finally {
      localeLowercase.mockRestore();
    }
  });

  it("paginates the merged synthetic and daemon inventory without skipping the boundary row", async () => {
    const remotePages = Array.from({ length: 501 }, (_, index) => ({
      id: `remote-page-${index}`,
      title: `Remote ${index}`,
      content: "",
      space: "Pagination scope",
      domain: "Pagination scope",
      status: "active",
      version: 1,
    }));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input) => {
        const url = new URL(String(input), "http://preview.test");
        const offset = Number(url.searchParams.get("offset") ?? 0);
        const limit = Number(url.searchParams.get("limit") ?? 500);
        return new Response(
          JSON.stringify({ pages: remotePages.slice(offset, offset + limit) }),
          { status: 200 },
        );
      }),
    );
    await liveInvoke("create_page", {
      title: "Local boundary Page",
      content: "Synthetic body",
      space: "Pagination scope",
    });

    const first = (await liveInvoke("list_pages", {
      status: "active",
      domain: "Pagination scope",
      limit: 500,
      offset: 0,
    })) as Array<{ id: string }>;
    const second = (await liveInvoke("list_pages", {
      status: "active",
      domain: "Pagination scope",
      limit: 500,
      offset: 500,
    })) as Array<{ id: string }>;

    expect(first).toHaveLength(500);
    expect(first[0]?.id).toMatch(/^preview-authored-page-/);
    expect(first.at(-1)?.id).toBe("remote-page-498");
    expect(second.map(({ id }) => id)).toEqual(["remote-page-499", "remote-page-500"]);
  });

  it("models a safe Space rename across local drafts and immutable create replay", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input) =>
        new Response(JSON.stringify(
          String(input).endsWith("/api/spaces")
            ? [
              { id: "space-source", name: "Rename Source", description: "Before" },
              { id: "space-collision", name: "Rename Collision", description: null },
            ]
            : { pages: [] },
        ), { status: 200 })
      ),
    );
    const original = {
      clientDraftId: "page_cccccccc-cccc-4ccc-8ccc-cccccccccccc",
      title: "Rename replay",
      content: "Original",
      space: "Rename Source",
    };
    const created = await liveInvoke("create_page_draft", original) as {
      id: string;
      version: number;
    };
    const updated = await liveInvoke("update_page_draft", {
      id: created.id,
      expectedVersion: created.version,
      title: original.title,
      content: "Updated",
      space: original.space,
    }) as { last_modified: string; version: number };

    await expect(liveInvoke("update_space", {
      name: "Rename Source",
      newName: "Rename Collision",
      description: "Must not apply",
    })).rejects.toThrow('Space "Rename Collision" already exists');
    await expect(liveInvoke("get_page", { id: created.id })).resolves.toEqual(
      expect.objectContaining({
        content: "Updated",
        space: "Rename Source",
        version: updated.version,
      }),
    );

    const renamed = await liveInvoke("update_space", {
      name: "Rename Source",
      newName: "Rename Target",
    });
    const moved = await liveInvoke("get_page", { id: created.id }) as {
      last_modified: string;
      version: number;
    };

    expect(renamed).toMatchObject({ name: "Rename Target", description: null });
    expect(moved).toMatchObject({
      content: "Updated",
      space: "Rename Target",
      domain: "Rename Target",
      version: updated.version + 1,
    });
    expect(moved.last_modified).not.toBe(updated.last_modified);
    await expect(liveInvoke("create_page_draft", original)).resolves.toEqual(moved);
    await expect(liveInvoke("list_spaces")).resolves.toEqual(expect.arrayContaining([
      expect.objectContaining({ name: "Rename Target" }),
      expect.objectContaining({ name: "Rename Collision" }),
    ]));
  });
});

// The app-local DEFAULTS stand in for Rust commands that never return null. A
// stub that returns null (or the wrong keys) where the real command returns a
// struct does not render an empty panel — it white-screens the whole step,
// because consumers dereference the result unguarded. These pin the shapes that
// actually get dereferenced.
describe("liveInvoke app-local defaults match the real command contracts", () => {
  it("keeps the Connections preview fixture populated with realistic detected clients", async () => {
    const clients = (await liveInvoke("detect_mcp_clients_cmd")) as {
      name: string;
      client_type: string;
      config_path: string;
      detected: { kind?: string } | string;
      already_configured: { kind?: string } | string;
      has_raw_entry: { kind?: string } | string;
      has_plugin: { kind?: string } | string;
      entry_health?: { kind: string; reason?: string };
    }[];
    const yes = { kind: "yes" };
    const no = { kind: "no" };

    expect(clients.map((client) => [client.name, client.client_type])).toEqual([
      ["Claude Code", "claude_code"],
      ["ChatGPT / Codex", "codex_cli"],
      ["Kimi", "kimi_desktop"],
      ["Cursor", "cursor"],
      ["Claude Desktop", "claude_desktop"],
      ["OpenCode", "opencode"],
      ["Gemini CLI", "gemini_cli"],
      ["Kimi Code", "kimi_code"],
      ["GitHub Copilot CLI", "copilot_cli"],
      ["VS Code", "vscode"],
      ["Antigravity", "antigravity"],
      ["Muse Code", "muse_code"],
      ["Kiro", "kiro"],
      ["Windsurf", "windsurf"],
    ]);
    expect(clients.slice(0, 2).map((client) => ({
      detected: client.detected,
      already_configured: client.already_configured,
      has_plugin: client.has_plugin,
      has_raw_entry: client.has_raw_entry,
    }))).toEqual([
      { detected: yes, already_configured: yes, has_plugin: yes, has_raw_entry: no },
      { detected: yes, already_configured: yes, has_plugin: yes, has_raw_entry: no },
    ]);
    expect(clients.slice(2, 7).map((client) => ({
      detected: client.detected,
      already_configured: client.already_configured,
      has_raw_entry: client.has_raw_entry,
      has_plugin: client.has_plugin,
    }))).toEqual(Array.from({ length: 5 }, () => ({
      detected: yes,
      already_configured: yes,
      has_raw_entry: yes,
      has_plugin: no,
    })));
    expect(clients[2]).toMatchObject({
      client_type: "kimi_desktop",
      config_path: "~/Library/Application Support/kimi-desktop/daimon-share/daimon/runtime/kimi-code/home/mcp.json",
      entry_health: { kind: "needs_repair", reason: "command_not_preferred" },
    });
    expect(Object.fromEntries(clients.slice(7, 13).map((client) => [client.client_type, client.config_path]))).toEqual({
      kimi_code: "~/.kimi-code/mcp.json",
      copilot_cli: "~/.copilot/mcp-config.json",
      vscode: "~/Library/Application Support/Code/User/mcp.json",
      antigravity: "~/.gemini/config/mcp_config.json",
      muse_code: "~/.config/muse/settings.json",
      kiro: "~/.kiro/settings/mcp.json",
    });
    expect(clients.slice(7, 13).map((client) => ({
      detected: client.detected,
      already_configured: client.already_configured,
      has_raw_entry: client.has_raw_entry,
      has_plugin: client.has_plugin,
    }))).toEqual(Array.from({ length: 6 }, () => ({
      detected: yes,
      already_configured: no,
      has_raw_entry: no,
      has_plugin: no,
    })));
    expect(clients[13]).toMatchObject({
      name: "Windsurf",
      detected: no,
      already_configured: no,
      has_raw_entry: no,
      has_plugin: no,
    });
  });

  it("get_remote_access_status is a struct with a status kind, never null", async () => {
    // RemoteAccessPanel reads status.status unguarded; its `= { status: "off" }`
    // useQuery default only covers undefined, so null crashes the connect step.
    const result = await liveInvoke("get_remote_access_status");
    expect(result).not.toBeNull();
    expect(result).toHaveProperty("status");
  });

  it("get_on_device_model exposes a models array the card can map over", async () => {
    const result = (await liveInvoke("get_on_device_model")) as { models: unknown[] };
    expect(result).not.toBeNull();
    expect(Array.isArray(result.models)).toBe(true);
  });
});

// The setup wizard's "setting up" step has three long-running rows — daemon,
// model, import — and all three used to resolve to `null` (wire_state and
// add_source were entirely unmapped; download_on_device_model too), which
// either threw (`wire.daemon` on null) or left the row stuck forever. These
// pin the honest shapes so the rows actually resolve.
describe("liveInvoke wire_state (setup wizard daemon row)", () => {
  it("returns a reachable daemon, a resolved mcp_binary with its candidate trail, and 5 routed clients", async () => {
    const wire = (await liveInvoke("wire_state")) as {
      daemon: { reachable: boolean; base_url: string };
      mcp_binary: { command: string; candidates: { path: string; state: { kind: string }; source: string }[] };
      clients: { client_type: string; route: string; has_plugin: { kind: string } }[];
    };

    expect(wire.daemon.reachable).toBe(true);
    expect(wire.mcp_binary.command.length).toBeGreaterThan(0);
    expect(wire.mcp_binary.candidates.length).toBeGreaterThan(0);
    // Settings > Diagnostics matches on `state.kind` (BinaryCandidate in
    // app/ui/lib/tauri.ts); the old `exists` boolean left the page blank.
    expect(wire.mcp_binary.candidates.map((c) => c.state?.kind)).toEqual(["file", "absent", "absent"]);

    expect(wire.clients).toHaveLength(5);
    const codex = wire.clients.find((c) => c.client_type === "codex_cli");
    const claudeCode = wire.clients.find((c) => c.client_type === "claude_code");
    // route_for (app/src/wire_state.rs): claude_code/codex_cli always route to
    // "plugin", never "config" — writing a raw MCP entry for either would
    // double-register the server since their plugins declare their own.
    expect(codex?.route).toBe("plugin");
    expect(claudeCode?.route).toBe("plugin");
    // Matches detect_mcp_clients_cmd's fixture: ChatGPT / Codex is already
    // configured client.
    expect(codex?.has_plugin).toEqual({ kind: "yes" });
  });
});

describe("liveInvoke setup wizard import row (add_source -> sync_registered_source)", () => {
  it("add_source echoes the requested type/path back as an Active RegisteredSource", async () => {
    const source = (await liveInvoke("add_source", {
      sourceType: "obsidian",
      path: "/Users/preview/Vaults/Work",
    })) as { source_type: string; path: string; status: string; id: string };

    expect(source.source_type).toBe("obsidian");
    expect(source.path).toBe("/Users/preview/Vaults/Work");
    expect(source.status).toBe("Active");
    expect(source.id.length).toBeGreaterThan(0);
  });

  it("sync_registered_source returns SyncStats with a non-zero ingest count", async () => {
    const stats = (await liveInvoke("sync_registered_source", { id: "preview-source-x" })) as {
      files_found: number;
      ingested: number;
      errors: number;
    };

    expect(stats.ingested).toBeGreaterThan(0);
    expect(stats.errors).toBe(0);
  });
});

// The on-device model row: get_on_device_model used to hardcode `cached: true`
// for both models, which meant `status === "running" && !modelEntry?.cached`
// could never be true — the download phase could never render. This proves
// the download actually stays "uncached" with a moving byte count until it
// resolves, then flips.
describe("liveInvoke on-device model download ramp", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("stays uncached with a ramping byte count until the download resolves, then flips to cached/loaded", async () => {
    expect(await liveInvoke("on_device_model_download_bytes")).toBeNull();
    const before = (await liveInvoke("get_on_device_model")) as {
      models: { id: string; cached: boolean }[];
    };
    expect(before.models.find((m) => m.id === "qwen3-4b")?.cached).toBe(true);

    const download = liveInvoke("download_on_device_model", { modelId: "qwen3-4b" });

    await vi.advanceTimersByTimeAsync(10_000);
    const midBytes = (await liveInvoke("on_device_model_download_bytes")) as number;
    expect(midBytes).toBeGreaterThan(900e6);
    expect(midBytes).toBeLessThan(1_100e6);

    const mid = (await liveInvoke("get_on_device_model")) as {
      loaded: string | null;
      models: { id: string; cached: boolean }[];
    };
    expect(mid.loaded).toBeNull();
    expect(mid.models.find((m) => m.id === "qwen3-4b")?.cached).toBe(false);

    await vi.advanceTimersByTimeAsync(20_000);
    await download;

    // The real Qwen3-4B blob is 2,497,281,120 bytes; the ramp caps there.
    const finalBytes = (await liveInvoke("on_device_model_download_bytes")) as number;
    expect(finalBytes).toBe(2_497_281_120);

    const after = (await liveInvoke("get_on_device_model")) as {
      loaded: string | null;
      models: { id: string; cached: boolean }[];
    };
    expect(after.loaded).toBe("qwen3-4b");
    expect(after.models.find((m) => m.id === "qwen3-4b")?.cached).toBe(true);
  });
});

describe("native source repair boundary", () => {
  it.each([
    "repair_lint", "repair_prepare", "repair_prepare_current", "repair_validate_manifest",
    "repair_apply", "repair_verify", "repair_plan", "repair_plan_entries", "repair_recovery", "repair_resume_runtime",
    "repair_operation_status", "repair_cancel", "repair_prepare_operation", "repair_prepare_operation_status", "repair_prepare_operation_cancel",
  ])("rejects %s explicitly without reaching a daemon", async (command) => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke(command, {})).rejects.toThrow("Source repair requires the native Wenlan app.");
    expect(fetch).not.toHaveBeenCalled();
  });
});

describe("liveInvoke remote pairing/grants boundary (live daemon path)", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it.each([
    "configure_remote_access",
    "reconnect_remote_access",
    "inspect_remote_pairing",
    "approve_remote_pairing",
    "lookup_remote_pairing",
    "deny_remote_pairing",
    "renew_remote_access",
    "revoke_remote_grant",
  ])("rejects %s explicitly without reaching a daemon or reporting success", async (command) => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke(command, {})).rejects.toThrow(
      "Remote access pairing and grants require the native Wenlan app.",
    );
    expect(fetch).not.toHaveBeenCalled();
  });

  it("reports no relay profile (null), matching the off status", async () => {
    const fetch = vi.fn(() => Promise.reject(new Error("profile read must stay local")));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("get_remote_access_profile")).resolves.toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("reports no stopped-on-its-own notice, so the browser preview never notifies", async () => {
    const fetch = vi.fn(() => Promise.reject(new Error("notice read must stay local")));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("take_remote_access_notice")).resolves.toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("reports an empty grant page without contacting a relay", async () => {
    const fetch = vi.fn(() => Promise.reject(new Error("grant read must stay local")));
    vi.stubGlobal("fetch", fetch);
    await expect(
      liveInvoke("list_remote_grants", { expectedRevision: "r1", cursor: null }),
    ).resolves.toEqual({ items: [], cursor: null });
    expect(fetch).not.toHaveBeenCalled();
  });
});

// DEBT: 78 commands with no harness stub as of 2026-07-13, predating this fix
// and out of scope for it — spaces CRUD, entity/observation CRUD, snapshots,
// agent management, obsidian export/import, avatar, remote-access token
// rotation, native file/dialog commands, and a handful of others. None are
// reachable from a screen this fix touches, and liveInvoke's fallback (warn +
// return null) means they fail soft today rather than crash.
//
// This is a two-way ratchet, not a permanent excuse list: the coverage test
// below fails on any command outside this set with no stub (the bug class —
// ship an invoke() with nothing behind it), AND on any entry here that has
// since been stubbed or deleted from tauri.ts (so backfilling a gap, or
// removing a dead command, means deleting its name from here — the count can
// only go down). If this number ever goes up, that's a regression to justify
// in the PR, not a rebase footgun to silently resolve.
const UNSTUBBED_DEBT = new Set([
  "acknowledge_onboarding_milestone",
  "add_observation_cmd",
  "add_watch_path",
  "confirm_entity_cmd",
  "confirm_observation_cmd",
  "connect_source",
  "correct_memory_cmd",
  "create_entity_cmd",
  "delete_agent",
  "delete_bulk",
  "delete_by_time_range",
  "delete_entity_cmd",
  "delete_observation_cmd",
  "delete_snapshot",
  "delete_tag",
  "detect_obsidian_vaults",
  "disconnect_source",
  "dismiss_contradiction",
  "export_page_to_obsidian",
  "export_pages_to_obsidian",
  "get_agent",
  "get_enrichment_status",
  "get_external_llm_key_configured",
  "get_pending_revision",
  "get_snapshot_captures",
  "get_snapshot_captures_with_content",
  "import_chat_export",
  "install_client_plugin",
  "install_client_skills",
  "skills_set_additions",
  "skills_set_scope",
  "list_external_models",
  "move_space",
  "open_file",
  "open_search_result",
  "open_tool_with_prompt",
  "quick_capture",
  "read_source_dir",
  "read_text_file",
  "rebuild_activities",
  "reclassify_memory_cmd",
  "regenerate_narrative",
  "register_connected_agent",
  "reindex",
  "remove_avatar",
  "remove_legacy_mcp_entry",
  "remove_raw_mcp_entry",
  "remove_watch_path",
  "reset_onboarding_milestones",
  "save_temp_file",
  "set_api_key",
  "set_avatar",
  "set_document_space",
  "set_document_tags",
  "set_external_llm",
  "set_model_choice",
  "set_run_at_login",
  "set_stability_cmd",
  "sync_source",
  "test_external_llm",
  "test_remote_mcp_connection",
  "toggle_remote_access",
  "update_agent",
  "update_chunk",
  "update_observation_cmd",
  "update_profile",
  "write_mcp_config",
]);

// This is the test that would have caught all three commands the setup
// wizard's "setting up" step silently rendered against null (wire_state,
// download_on_device_model, add_source) — and fails the moment a future
// invoke() ships with no harness stub at all. One-directional on purpose: an
// unused extra HANDLERS/DEFAULTS entry is fine, a missing one is the bug.
describe("tauri.ts -> live-invoke.ts command coverage (parity)", () => {
  // Match the Review contract scanner's invoke aliases, including modular
  // invokeDaemonCommand calls. Discover API modules instead of naming a frozen
  // subset that would silently miss the next extracted module.
  const apiRoot = dirname(TAURI_TS_PATH);
  const apiFiles = readdirSync(apiRoot, {recursive:true,withFileTypes:true})
    .filter(entry=>entry.isFile() && entry.name.endsWith(".ts") && !entry.name.includes(".test.") && !entry.parentPath.includes("__tests__"))
    .map(entry=>resolve(entry.parentPath,entry.name));
  const commands = new Set(apiFiles.flatMap(path=>[...invokedCommands(readFileSync(path,"utf8"))]));
  const covered = new Set([...Object.keys(HANDLERS), ...Object.keys(DEFAULTS)]);

  it("extracted a realistic number of commands (extraction regex sanity floor)", () => {
    // If tauri.ts's invoke() calls ever stopped matching the regex above (a
    // refactor to a different call style, say), `commands` would silently
    // shrink toward empty and both assertions below would vacuously pass.
    expect(commands.size).toBeGreaterThan(150);
  });

  it("every invoke() command has a live-invoke entry, or is tracked as debt", () => {
    const uncovered = [...commands].filter((c) => !covered.has(c) && !UNSTUBBED_DEBT.has(c)).sort();
    expect(uncovered).toEqual([]);
  });

  // The other half of the ratchet: an entry that's been stubbed (covered) or
  // whose command no longer exists (deleted from tauri.ts) must be removed
  // from UNSTUBBED_DEBT — otherwise the list only ever grows and "debt" stops
  // meaning anything.
  it("UNSTUBBED_DEBT has no stale entries (already covered, or no longer invoked)", () => {
    const stale = [...UNSTUBBED_DEBT].filter((c) => covered.has(c) || !commands.has(c)).sort();
    expect(stale).toEqual([]);
  });

  it("the commands this fix targeted are real entries, not tracked as debt", () => {
    for (const cmd of [
      "wire_state",
      "download_on_device_model",
      "get_on_device_model",
      "on_device_model_download_bytes",
      "add_source",
      "sync_registered_source",
    ]) {
      expect(covered.has(cmd)).toBe(true);
      expect(UNSTUBBED_DEBT.has(cmd)).toBe(false);
    }
  });
});


describe("isolated Zotero preview bridge", () => {
  afterEach(() => vi.unstubAllGlobals());
  it("refuses real Zotero operations when the isolated-write flag is absent", async () => {
    const fetch = vi.fn(); vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("add_zotero_source", { collectionKey: "ABC12345", space: "Study" })).rejects.toThrow("isolated");
    await expect(liveInvoke("list_zotero_collections")).rejects.toThrow("isolated");
    expect(fetch).not.toHaveBeenCalled();
  });
  it("preserves chosen scope and identities in an explicitly isolated preview", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    const fetch = vi.fn(async () => new Response("{}")); vi.stubGlobal("fetch", fetch);
    await liveInvoke("add_zotero_source", { collectionKey: "ABC12345", expectedServerId: "demo", space: "研究 & notes" });
    expect(fetch).toHaveBeenCalledWith("/daemon/api/zotero/sources", expect.objectContaining({body: JSON.stringify({ collection_key: "ABC12345", expected_server_id: "demo", space: "研究 & notes" })}));
    await liveInvoke("get_zotero_document", {sourceId: "zotero::item?", space: "研究 & notes"});
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/zotero/documents?source_id=zotero%3A%3Aitem%3F&space=%E7%A0%94%E7%A9%B6%20%26%20notes", expect.anything());
  });
});

describe("isolated authored Page preview bridge", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("writes a manually created Page through the isolated daemon contract", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    const response = { id: "manual-page", attached_to: null, warnings: [] };
    const fetch = vi.fn(async () => new Response(JSON.stringify(response), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("create_page", {
      title: "  Interview notes  ", content: "  Researcher feedback.  ", space: "  Study  ",
    })).resolves.toEqual(response);
    expect(fetch).toHaveBeenCalledWith("/daemon/api/pages", expect.objectContaining({
      method: "POST",
      body: JSON.stringify({
        title: "Interview notes", content: "Researcher feedback.", summary: null,
        entity_id: null, space: "Study", source_memory_ids: [], creation_kind: "authored", workspace: null,
      }),
    }));
  });

  it("uses the daemon draft endpoints and unwraps their Page response envelopes", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    const page = { id: "page_00000000-0000-4000-8000-000000000017", title: "Working title", content: "draft", version: 1, status: "draft", space: "Research" };
    const responses = [
      { page, folder_path: "", projection_status: null },
      { page: { ...page, title: "Revised title", version: 2 }, folder_path: "", projection_status: null },
      { page: { ...page, title: "Revised title", content: "published body", version: 3, status: "active" }, folder_path: "", projection_status: "not_configured" },
      { status: "deleted" },
    ];
    const fetch = vi.fn(async (_input: RequestInfo | URL, _init?: RequestInit) => new Response(JSON.stringify(responses.shift()), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    const draftId = page.id;
    await expect(liveInvoke("create_page_draft", {
      clientDraftId: draftId, title: "Working title", content: "draft", space: "Research", folderPath: "Notes",
    })).resolves.toMatchObject({ ...page, folder_path: "", status: "draft" });
    await expect(liveInvoke("update_page_draft", {
      id: draftId, expectedVersion: 1, title: "Revised title", content: "draft", space: "Research",
    })).resolves.toMatchObject({ id: draftId, version: 2, folder_path: "" });
    await expect(liveInvoke("publish_page_draft", { id: draftId, expectedVersion: 2 }))
      .resolves.toMatchObject({ id: draftId, version: 3, status: "active", projection_status: "not_configured" });
    await expect(liveInvoke("discard_page_draft", { id: draftId, expectedVersion: 3 })).resolves.toBeNull();

    expect(fetch.mock.calls.map(([input, init]) => [String(input), init?.method, init?.body])).toEqual([
      ["/daemon/api/pages/drafts", "POST", JSON.stringify({ draft_id: draftId, title: "Working title", content: "draft", space: "Research", folder_path: "Notes" })],
      [`/daemon/api/pages/drafts/${draftId}`, "PUT", JSON.stringify({ expected_version: 1, title: "Revised title", content: "draft", space: "Research" })],
      [`/daemon/api/pages/drafts/${draftId}/publish`, "POST", JSON.stringify({ expected_version: 2 })],
      [`/daemon/api/pages/drafts/${draftId}`, "DELETE", JSON.stringify({ expected_version: 3 })],
    ]);
  });

  it("sends manual editor saves for server Pages through the existing guarded write route", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    const fetch = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === "/daemon/api/health") return new Response(JSON.stringify({ version: "0.20.7" }));
      return new Response(JSON.stringify({ ok: true, projection_status: "not_configured" }));
    });
    vi.stubGlobal("fetch", fetch);

    await expect(liveInvoke("update_page", {
      id: "page/17", content: "Updated body", expectedVersion: 3,
      callerId: "wenlan-app", operationId: "op_live_preview_17",
    })).resolves.toEqual({ outcome: "saved" });
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/memory/page%2F17/update-page", expect.objectContaining({
      method: "POST",
      body: JSON.stringify({ content: "Updated body", source_memory_ids: [], expected_version: 3, caller_id: "wenlan-app", operation_id: "op_live_preview_17" }),
    }));
  });
});

describe("research and Zotero command parity", () => {
  afterEach(() => vi.unstubAllGlobals());
  it("preserves dispute scope, decision fence, and HTTP conflicts", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    const fetch=vi.fn(async()=>new Response("{}")); vi.stubGlobal("fetch",fetch);
    await liveInvoke("get_research_dispute",{id:"card/1",space:"Study & notes"});
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/research/disputes/card%2F1?space=Study%20%26%20notes",expect.objectContaining({method:"GET"}));
    await liveInvoke("decide_research_dispute",{id:"card/1",space:"Study",expectedPayloadDigest:"a".repeat(64),decision:"defer",reason:"Need evidence"});
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/research/disputes/card%2F1/decision",expect.objectContaining({method:"POST",body:JSON.stringify({space:"Study",expected_payload_digest:"a".repeat(64),decision:"defer",reason:"Need evidence"})}));
    fetch.mockImplementation(async()=>new Response("changed",{status:409}));
    await expect(liveInvoke("decide_research_dispute",{id:"x",space:"Study"})).rejects.toMatchObject({status:409,body:"changed"});
  });
  it("sends selected items and fresh disconnect fences without losing identity", async()=>{
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__",true);
    const fetch=vi.fn(async()=>new Response("{}"));vi.stubGlobal("fetch",fetch);
    await liveInvoke("list_zotero_items",{collectionKey:"C/1",expectedServerId:"server?"});
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/zotero/items?collection_key=C%2F1&expected_server_id=server%3F",expect.anything());
    await liveInvoke("add_zotero_source",{collectionKey:"C",expectedServerId:"s",space:"Study",itemKeys:["A","B"]});
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/zotero/sources",expect.objectContaining({body:JSON.stringify({collection_key:"C",expected_server_id:"s",space:"Study",item_keys:["A","B"]})}));
    await liveInvoke("get_zotero_disconnect_preview",{id:"zotero/C"});
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/zotero/sources/zotero%2FC/disconnect-preview",expect.anything());
    const preview={identity:{registration_id:"zotero/C"},identity_digest:"b".repeat(64),revision:7};
    await liveInvoke("remove_source",{id:"zotero/C",expectedZoteroPreview:preview});
    expect(fetch).toHaveBeenLastCalledWith(`/daemon/api/sources/zotero%2FC?expected_revision=7&expected_identity=${"b".repeat(64)}`,expect.objectContaining({method:"DELETE"}));
    fetch.mockClear();
    await expect(liveInvoke("remove_source",{id:"reused",expectedZoteroPreview:preview})).rejects.toThrow("does not match");
    await expect(liveInvoke("remove_source",{id:"zotero/C",expectedZoteroPreview:{...preview,revision:undefined}})).rejects.toThrow("does not match");
    expect(fetch).not.toHaveBeenCalled();
  });
});


describe("retained PDF preview arguments",()=>{
  afterEach(()=>vi.unstubAllGlobals());
  it("preserves exact attachment, generation, retained consent, and Space",async()=>{
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__",true);
    const fetch=vi.fn(async()=>new Response("{}"));vi.stubGlobal("fetch",fetch);
    const args={sourceId:"item/1",attachmentKey:"PDF?",space:"Study",expectedDigest:"a".repeat(64),allowRetained:true};
    await liveInvoke("get_zotero_document",args);
    expect(fetch).toHaveBeenLastCalledWith(`/daemon/api/zotero/documents?source_id=item%2F1&space=Study&attachment_key=PDF%3F&expected_digest=${args.expectedDigest}&allow_retained=true`,expect.anything());
    fetch.mockImplementation(async()=>new Response(new Uint8Array([1,2,3])));
    await expect(liveInvoke("read_zotero_pdf",args)).resolves.toBeInstanceOf(ArrayBuffer);
    expect(fetch).toHaveBeenLastCalledWith(`/daemon/api/zotero/pdf?source_id=item%2F1&attachment_key=PDF%3F&space=Study&expected_digest=${args.expectedDigest}&allow_retained=true`);
  });
});

describe("modular research API preview routes",()=>{
  afterEach(()=>vi.unstubAllGlobals());
  const request={space:"Study & notes",expected_revision:3,name:"Rules",instructions:"Compare",sources:[],resume:true};
  const cases: [string,Record<string,unknown>,string,string,unknown?][]=[
    ["get_research_dispute",{id:"card/1",space:request.space},"GET","/api/research/disputes/card%2F1?space=Study%20%26%20notes"],
    ["get_research_rules",{space:request.space},"GET","/api/research/rules?space=Study%20%26%20notes"],
    ["save_research_rules",{request},"POST","/api/research/rules",request],
    ["list_research_runs",{space:request.space},"GET","/api/research/runs?space=Study%20%26%20notes"],
    ["create_research_run",{request},"POST","/api/research/runs",request],
    ["get_research_run",{space:request.space,id:"run/1"},"GET","/api/research/runs/run%2F1?space=Study%20%26%20notes"],
    ["update_research_run",{id:"run/1",request},"POST","/api/research/runs/run%2F1",request],
    ["accept_research_classification",{id:"card/1",space:request.space,changes:[]},"POST","/api/refinery/queue/card%2F1/accept?space=Study%20%26%20notes",{action:"classification_edit",changes:[]}],
    ["merge_research_tags",{request},"POST","/api/research/merge-tags",request],
    ["get_source_lifecycle",{space:request.space,source:"file",sourceId:"paper/1"},"GET","/api/research/source-lifecycle?space=Study%20%26%20notes&source=file&source_id=paper%2F1"],
    ["set_source_lifecycle",{request},"POST","/api/research/source-lifecycle",request],
    ["resolve_source_reference",{space:request.space,locator:"file::paper/1"},"GET","/api/research/source-lifecycle/reference?space=Study%20%26%20notes&locator=file%3A%3Apaper%2F1"],
    ["capture_page_export",{pageId:"page/1",space:request.space},"POST","/api/pages/page%2F1/export-capture",{space:request.space}],
    ["list_page_export_versions",{pageId:"page/1",space:request.space},"GET","/api/pages/page%2F1/export-versions?space=Study%20%26%20notes"],
    ["get_page_export_bundle",{pageId:"page/1",bundleId:"bundle/1",space:request.space},"GET","/api/pages/page%2F1/export-bundles/bundle%2F1?space=Study%20%26%20notes"],
  ];
  it.each(cases)("maps %s with native scope and request fences",async(command,args,method,path,body)=>{
    const fetch=vi.fn(async()=>new Response("{}"));vi.stubGlobal("fetch",fetch);
    await expect(liveInvoke(command,args)).rejects.toThrow("isolated");
    expect(fetch).not.toHaveBeenCalled();
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__",true);
    await liveInvoke(command,args);
    expect(fetch).toHaveBeenLastCalledWith(`/daemon${path}`,expect.objectContaining({method,...(body===undefined?{}:{body:JSON.stringify(body)})}));
  });
  it("refuses native diagnostics collection explicitly",async()=>{
    await expect(liveInvoke("problem_report")).rejects.toThrow("native app");
  });
});

describe("liveInvoke skills and saved rules over the daemon (UX-SKILL-12, UX-SKILL-13, UX-SKILL-14)", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("ux_skill_12 reads skills through the daemon's own routes, with no person marker", async () => {
    const fetch = vi.fn(async (url: string) => new Response(JSON.stringify(
      url.includes("/installed") || url.includes("/local") ? { skills: [{ name: "a" }] } : { via: "skills.sh", rows: [] },
    ), { status: 200 }));
    vi.stubGlobal("fetch", fetch);

    await liveInvoke("skills_search", { query: "meeting notes" });
    expect(fetch).toHaveBeenLastCalledWith("/daemon/api/skills/registry/search?q=meeting%20notes", expect.anything());
    await liveInvoke("skills_preview", { source: "acme/agent-skills", skillId: "meeting-notes" });
    expect(fetch).toHaveBeenLastCalledWith(
      "/daemon/api/skills/registry/preview?source=acme%2Fagent-skills&skillId=meeting-notes",
      expect.anything(),
    );
    await expect(liveInvoke("skills_installed")).resolves.toEqual([{ name: "a" }]);
    await expect(liveInvoke("skills_scan_local")).resolves.toEqual([{ name: "a" }]);
    for (const call of fetch.mock.calls as unknown as Array<[string, { headers?: Record<string, string> }]>) {
      expect(call[1].headers ?? {}).not.toHaveProperty("x-wenlan-caller");
    }
    // No route looks for an author's new version: nothing is asked.
    const asked = fetch.mock.calls.length;
    await expect(liveInvoke("skills_refresh")).resolves.toEqual([]);
    expect(fetch.mock.calls.length).toBe(asked);
  });

  it("ux_skill_13 installs, takes in and removes a skill only as the person", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    const fetch = vi.fn(async () => new Response(JSON.stringify({}), { status: 200 }));
    vi.stubGlobal("fetch", fetch);
    const scope = { kind: "space", name: "Work" };
    const calls: Array<[string, Record<string, unknown>, string, unknown]> = [
      ["skills_install", { source: "o/r", skillId: "n", commit: "c", repoPath: "skills/n", scope }, "/daemon/api/skills/registry/install",
        { source: "o/r", skillId: "n", commit: "c", repoPath: "skills/n", scope }],
      ["skills_import_local", { names: ["a", "b"] }, "/daemon/api/skills/registry/import", { names: ["a", "b"] }],
      ["skills_remove", { name: "n" }, "/daemon/api/skills/registry/remove", { name: "n", shared: false }],
      // A skill only one tool has: that tool's folder is the one that goes.
      ["skills_remove", { name: "n", tool: "claudecode" }, "/daemon/api/skills/registry/remove", { name: "n", tool: "claudecode", shared: false }],
      ["remove_saved_rule", { id: "own:3:abc" }, "/daemon/api/skills/rules/own%3A3%3Aabc/remove", { person_asked: "" }],
    ];
    for (const [command, args, url, body] of calls) {
      await liveInvoke(command, args);
      expect(fetch, command).toHaveBeenLastCalledWith(url, expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ "x-wenlan-caller": "person" }),
        body: JSON.stringify(body),
      }));
    }
  });

  it("ux_skill_13 passes on the daemon's own sentence when it refuses", async () => {
    vi.stubGlobal("__WENLAN_SOURCE_PREVIEW__", true);
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const sentence = "skills_need_this_computer: this Wenlan listens beyond this computer";
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: sentence }), { status: 422 })));
    for (const [command, args] of [
      ["skills_install", { source: "o/r", skillId: "n", commit: "c", repoPath: "", scope: { kind: "all" } }],
      ["skills_import_local", { names: ["a"] }],
      ["skills_remove", { name: "n" }],
      ["remove_saved_rule", { id: "r" }],
    ] as const) {
      await expect(liveInvoke(command, args), command).rejects.toThrow(sentence);
    }
    vi.restoreAllMocks();
  });
});
