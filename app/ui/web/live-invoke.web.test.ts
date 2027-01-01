// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it, vi } from "vitest";
import { isZoteroUnreachable } from "../lib/zoteroError";
import { convertFileSrc, invoke } from "./core";
import { liveInvoke } from "./live-invoke";

describe("production browser adapter", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("reads only the asked part of a big library", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async (url: string) => {
      const query = new URL(url, "http://localhost").searchParams;
      const offset = Number(query.get("offset"));
      const length = Math.min(Number(query.get("limit")), 1200 - offset);
      return new Response(JSON.stringify({ pages: Array.from({ length }, (_, index) => ({ id: `page_${offset + index}` })) }));
    });
    vi.stubGlobal("fetch", fetch);
    const part = await liveInvoke("list_pages", { status: "active", limit: 500, offset: 1000 }) as { id: string }[];
    expect(part.map((page) => page.id)).toEqual(Array.from({ length: 200 }, (_, index) => `page_${1000 + index}`));
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("UX-HAND-3: says which Brief lines Wenlan filled in by itself", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.stubGlobal("fetch", vi.fn(async (url: string) => new Response(JSON.stringify(url.includes("plain") ? {} : { brief: {
      last_session_summary: "",
      active: [
        { id: "a", text: "Guessed", added_at: 2, filled_by_wenlan: true },
        { id: "b", text: "Handed off", added_at: 1 },
      ],
    } }))));
    const brief = await liveInvoke("get_space_brief", { name: "Work" }) as { active: { id: string; filled_by_wenlan: boolean }[] };
    expect(brief.active.map((item) => [item.id, item.filled_by_wenlan])).toEqual([["a", true], ["b", false]]);
  });

  it("sends files as bytes and shows a page's pictures from the daemon", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async (url: string, _init?: RequestInit) => url.includes("resolve")
      ? new Response(JSON.stringify({ path: "/home/me/pages/trips/cat.png" }))
      : new Response(JSON.stringify({ path: "_attachments/a b.png" })));
    vi.stubGlobal("fetch", fetch);
    await invoke("attach_bytes_to_page", new Uint8Array([1, 2]), { headers: { "x-file-name": "a%20b.png" } });
    const zip = new File(["zip"], "chats.zip");
    await invoke("import_chat_export_file", { file: zip });
    expect(fetch.mock.calls.map(([url]) => url)).toEqual(["/api/attachments/upload?name=a%20b.png", "/api/import/chat-export/upload?name=chats.zip"]);
    expect((fetch.mock.calls[0][1]?.body as Blob).size).toBe(2);
    expect(fetch.mock.calls[1][1]?.body).toBe(zip);

    // Where the file is on disk never reaches the page's address.
    const embed = await invoke("resolve_page_embed", { name: "trips/cat.png", pageId: "page_1" });
    expect(convertFileSrc(String(embed))).toBe("/api/attachments/file?name=trips%2Fcat.png&page_id=page_1");
    expect(convertFileSrc(`${await invoke("page_attachments_dir")}/a b.png`)).toBe("/api/attachments/file?name=_attachments%2Fa%20b.png");

    fetch.mockImplementation(async () => new Response(JSON.stringify({ error: "attachment_content_mismatch" }), { status: 422 }));
    await expect(invoke("attach_bytes_to_page", new Uint8Array([1]), { headers: { "x-file-name": "x.png" } })).rejects.toThrow("attachment_content_mismatch");
  });

  it("sends typed text in one request that outlives a closing tab, unless it is too big for that", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async (_url: string, _init?: RequestInit) => new Response(JSON.stringify({ ok: true })));
    vi.stubGlobal("fetch", fetch);
    const save = (content: string) => liveInvoke("update_page", { id: "p", content, expectedVersion: 1, callerId: "c", operationId: "o" });
    await expect(save("Last words.")).resolves.toEqual({ outcome: "saved" });
    await save("字".repeat(30_000));
    expect(fetch.mock.calls.map(([url]) => url)).toEqual(["/api/memory/p/update-page", "/api/memory/p/update-page"]);
    expect(fetch.mock.calls.map(([, init]) => init?.keepalive)).toEqual([true, undefined]);

    // The browser counts every request still on its way, so a second one waits its turn.
    fetch.mockClear();
    await Promise.all([save("a".repeat(40_000)), save("b".repeat(40_000))]);
    await save("c".repeat(40_000));
    expect(fetch.mock.calls.map(([, init]) => init?.keepalive)).toEqual([true, undefined, true]);

    fetch.mockClear();
    await liveInvoke("save_about_you", { text: "- Painter", base: "", id: "1" });
    expect(fetch.mock.calls[0][1]?.keepalive).toBe(true);
  });

  it("calls the daemon at the same origin", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response(JSON.stringify({ background_ai_enabled: true })));
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("get_background_ai_enabled")).resolves.toBe(true);
    expect(fetch).toHaveBeenCalledWith("/api/config", expect.objectContaining({ method: "GET" }));
  });

  it("reads memory sources and notes as the person", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response(JSON.stringify({ notes: [], memories: [] })));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("get_ai_memory_sources");
    await liveInvoke("get_memory_notes", { sourceId: "a/b" });
    await liveInvoke("list_memories_cmd", { project: "no_project", topic: "not_filed_yet" });
    await liveInvoke("sort_memory_topics", { project: "no_project" });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url]) => url)).toEqual(["/api/memory/noted-by", "/api/memory/a%2Fb/notes", "/api/memory/list", "/api/memory/sort-topics"]);
    expect(JSON.parse(String(calls[2][1].body))).toMatchObject({ project: "no_project", topic: "not_filed_yet" });
    for (const [, init] of calls) {
      expect(new Headers(init.headers).get("x-wenlan-caller")).toBe("person");
    }
  });

  it("returns the version array for an encoded memory source ID", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const versions = [{ source_id: "mem/one", title: "Earlier note" }];
    const fetch = vi.fn(async () => new Response(JSON.stringify({ versions })));
    vi.stubGlobal("fetch", fetch);

    await expect(
      liveInvoke("get_version_chain_cmd", { sourceId: "mem/a b" }),
    ).resolves.toEqual(versions);
    expect(fetch).toHaveBeenCalledWith(
      "/api/memory/mem%2Fa%20b/versions",
      expect.objectContaining({ method: "GET" }),
    );
  });

  it("UX-FIND-8 tells a memory that is gone from one that could not be read", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const answer = (status: number) => vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status })));
    answer(404);
    await expect(liveInvoke("get_memory_detail", { sourceId: "mem_gone" })).resolves.toBeNull();
    answer(500);
    await expect(liveInvoke("get_memory_detail", { sourceId: "mem_gone" })).rejects.toThrow();
  });

  it("stores distinct manual captures with the authored body and returns the chunk count", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response(JSON.stringify({ chunks_created: 2 })));
    vi.stubGlobal("fetch", fetch);
    const req = { content: "  First line  \n\n**body**\n", tags: ["a", "b"], domain: "work" };
    await expect(liveInvoke("quick_capture", { req })).resolves.toBe(2);
    await expect(liveInvoke("quick_capture", { req })).resolves.toBe(2);
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    const first = JSON.parse(String(calls[0][1].body));
    const second = JSON.parse(String(calls[1][1].body));
    expect(calls[0][0]).toBe("/api/ingest/memory");
    expect(first).toMatchObject({ source: "memory", title: "First line", content: req.content, tags: req.tags, metadata: { capture_source: "manual", tags: "a,b", domain: "work" } });
    expect(first.source_id).toMatch(/^manual_/);
    expect(first.source_id).not.toBe(second.source_id);
  });

  it("tells Zotero being unreachable from the daemon's other 502 replies", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: "request Zotero local API" }), { status: 502 })));
    expect(isZoteroUnreachable(await liveInvoke("list_zotero_collections").catch((error) => error))).toBe(true);
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: "Zotero server identity does not match the selected library" }), { status: 502 })));
    const other = (await liveInvoke("list_zotero_collections").catch((error) => error)) as Error;
    expect(isZoteroUnreachable(other)).toBe(false);
    expect(other.message).toContain("identity does not match");
  });

  it("reaches the model, the key and Web access through the daemon", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      calls.push(`${init?.method} ${url} ${init?.body ?? ""}`);
      const body = url.endsWith("/api/setup/status") ? { anthropic_key_configured: true } : { ok: true };
      return new Response(JSON.stringify(body), { status: 200 });
    }));
    await liveInvoke("download_on_device_model", { modelId: "qwen3-4b" });
    expect(await liveInvoke("get_api_key")).toBe("••••••••");
    await liveInvoke("set_api_key", { key: " sk-fake " });
    await liveInvoke("set_api_key", { key: "" });
    await liveInvoke("toggle_remote_access", { enabled: false });
    await expect(liveInvoke("toggle_remote_access", { enabled: true })).rejects.toThrow();
    expect(calls).toEqual([
      'POST /api/on-device-model/download {"model_id":"qwen3-4b"}',
      "GET /api/setup/status ",
      'PUT /api/setup/anthropic-key {"api_key":"sk-fake"}',
      "DELETE /api/setup/anthropic-key ",
      "POST /api/remote-link/stop {}",
    ]);
  });

  it("asks for Web access as the person, and shows retrying as starting", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const seen: { url: string; headers: Record<string, string> }[] = [];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      seen.push({ url, headers: Object.fromEntries(new Headers(init?.headers).entries()) });
      return new Response(JSON.stringify(url.endsWith("/status") ? { status: "retrying", attempt: 2, retry_reason: "authorization_rejected" } : { status: "off" }), { status: 200 });
    }));
    expect(await liveInvoke("get_remote_access_status")).toEqual({ status: "starting", retry_reason: "authorization_rejected" });
    const key = "ab".repeat(32);
    sessionStorage.setItem("wenlan-person-key", key);
    await liveInvoke("toggle_remote_access", { enabled: false });
    sessionStorage.removeItem("wenlan-person-key");
    expect(seen.map((call) => call.url)).toEqual(["/api/remote-link/status", "/api/remote-link/stop"]);
    for (const call of seen) expect(call.headers["x-wenlan-caller"]).toBe("person");
    expect(seen[0].headers["x-wenlan-person-key"]).toBeUndefined();
    expect(seen[1].headers["x-wenlan-person-key"]).toBe(key);
  });

  it("rejects unmapped and native-only commands instead of returning fixtures", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    await expect(liveInvoke("not_a_real_command")).rejects.toThrow("desktop app");
    await expect(liveInvoke("page_review_supported")).rejects.toThrow("desktop app");
  });
});

describe("owner web settings mappings", () => {
  afterEach(() => vi.unstubAllGlobals());

  function stubDaemon(answer: unknown = {}) {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response(JSON.stringify(answer)));
    vi.stubGlobal("fetch", fetch);
    return () => {
      const calls = fetch.mock.calls as unknown as [string, RequestInit][];
      const [url, init] = calls[calls.length - 1];
      return { url, method: init.method, body: init.body ? JSON.parse(String(init.body)) : undefined };
    };
  }

  it("reads the per-version change list and one exact version", async () => {
    const change = { page_id: "p1", version: 2 };
    const last = stubDaemon({ changes: [change], cut_short: false });
    await expect(liveInvoke("list_recent_version_changes", { limit: 100 })).resolves.toEqual([change]);
    expect(last().url).toBe("/api/pages/recent-changes?limit=100&per_version=true&person_only=true");
    await liveInvoke("get_page_version", { page_id: "p 1", version: 2 });
    expect(last().url).toBe("/api/pages/p%201/revisions?include=text&version=2");
  });

  it("shows a team's side nothing from a daemon that ignores its Spaces", async () => {
    const event = { id: 1, action: "page_read" };
    stubDaemon({ activities: [event] });
    await expect(liveInvoke("list_agent_activity", { limit: 10, spaces: ["alpha"] })).resolves.toEqual([]);
    stubDaemon({ activities: [event], spaces: ["alpha"] });
    await expect(liveInvoke("list_agent_activity", { limit: 10, spaces: ["alpha"] })).resolves.toEqual([event]);
    await expect(liveInvoke("list_agent_activity", { limit: 10 })).resolves.toEqual([event]);
  });

  it("previews and removes only the folders the person confirmed", async () => {
    const last = stubDaemon({ folders: ["~/.agents/skills/a", "~/.codex/skills/a"], shared: true });
    await expect(liveInvoke("skills_remove_preview", { name: "a", tool: "codexcli" })).resolves.toEqual({ folders: ["~/.agents/skills/a", "~/.codex/skills/a"], shared: true });
    expect(last()).toEqual({ url: "/api/skills/registry/remove/preview", method: "POST", body: { name: "a", tool: "codexcli" } });
    await liveInvoke("skills_remove", { name: "a", tool: "codexcli", shared: true, expectedFolders: ["~/.agents/skills/a", "~/.codex/skills/a"] });
    expect(last()).toEqual({ url: "/api/skills/registry/remove", method: "POST", body: { name: "a", tool: "codexcli", shared: true, expectedFolders: ["~/.agents/skills/a", "~/.codex/skills/a"] } });
  });

  it("updates the profile with the Tauri command's fields, not its id", async () => {
    const last = stubDaemon({ id: "p1" });
    await expect(liveInvoke("update_profile", {
      id: "p1", name: "Ada", display_name: "Ada", email: null, bio: null, avatar_path: null,
    })).resolves.toBeUndefined();
    expect(last()).toEqual({
      url: "/api/profile",
      method: "PUT",
      body: { name: "Ada", display_name: "Ada", email: null, bio: null, avatar_path: null },
    });
  });

  it("reads and sets telemetry consent through the daemon", async () => {
    const status = { enabled: true, available: true, pending_operations: 2 };
    const last = stubDaemon(status);
    await expect(liveInvoke("get_telemetry_status")).resolves.toEqual(status);
    expect(last()).toMatchObject({ url: "/api/telemetry", method: "GET" });
    await expect(liveInvoke("set_telemetry_enabled", { enabled: true })).resolves.toEqual(status);
    expect(last()).toEqual({ url: "/api/telemetry", method: "PUT", body: { enabled: true } });
    await expect(liveInvoke("set_telemetry_enabled", {})).rejects.toThrow("Invalid telemetry setting");
  });

  it("reads and writes the menu bar panel destination through app config", async () => {
    const last = stubDaemon({ open_in: "app" });
    await expect(liveInvoke("get_open_in")).resolves.toBe("app");
    expect(last()).toMatchObject({ url: "/api/config", method: "GET" });

    await expect(liveInvoke("set_open_in", { openIn: "web" })).resolves.toBeUndefined();
    expect(last()).toEqual({ url: "/api/config", method: "PUT", body: { open_in: "web" } });
    await expect(liveInvoke("set_open_in", { openIn: "bad" })).rejects.toThrow("Invalid menu bar panel setting");
  });

  it("returns null when the daemon has no saved panel destination", async () => {
    stubDaemon({});
    await expect(liveInvoke("get_open_in")).resolves.toBeNull();
  });

  it("reads and writes setup completion", async () => {
    const last = stubDaemon({ setup_completed: true });
    await expect(liveInvoke("get_setup_completed")).resolves.toBe(true);
    expect(last()).toMatchObject({ url: "/api/setup/status", method: "GET" });
    await expect(liveInvoke("set_setup_completed", { completed: false })).resolves.toBeUndefined();
    expect(last()).toEqual({ url: "/api/config", method: "PUT", body: { setup_completed: false } });
  });

  it("updates and deletes an agent by its encoded name", async () => {
    const last = stubDaemon({ deleted: "a b" });
    await liveInvoke("update_agent", {
      name: "a b", agent_type: null, description: null, enabled: false, trust_level: "review", display_name: null,
    });
    expect(last()).toEqual({
      url: "/api/agents/a%20b",
      method: "PUT",
      body: { agent_type: null, description: null, enabled: false, trust_level: "review", display_name: null },
    });
    await expect(liveInvoke("delete_agent", { name: "a b" })).resolves.toBeUndefined();
    expect(last()).toMatchObject({ url: "/api/agents/a%20b", method: "DELETE" });
    // Only the person turns a tool on or off, renames or removes it.
    const calls = (globalThis.fetch as unknown as { mock: { calls: [string, RequestInit][] } }).mock.calls;
    for (const [, init] of calls.slice(-2)) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("lists pending imports and registered sources from the daemon", async () => {
    const last = stubDaemon([]);
    await expect(liveInvoke("list_pending_imports")).resolves.toEqual([]);
    expect(last()).toMatchObject({ url: "/api/import/state", method: "GET" });
    await expect(liveInvoke("list_registered_sources")).resolves.toEqual([]);
    expect(last()).toMatchObject({ url: "/api/sources", method: "GET" });
  });

  it("syncs a registered source for real instead of the preview simulation", async () => {
    const last = stubDaemon({ files_found: 3, ingested: 2, skipped: 1, errors: 0, left_out: 4, queued_files: 5 });
    await expect(liveInvoke("sync_registered_source", { id: "src/1" })).resolves.toEqual({
      files_found: 3, ingested: 2, skipped: 1, errors: 0, error_detail: null, skipped_files: [], left_out: 4, queued_files: 5,
    });
    expect(last()).toMatchObject({ url: "/api/sources/src%2F1/sync", method: "POST" });
  });

  it("asks the daemon which files of a source it could not read", async () => {
    const last = stubDaemon([{ path: "/notes/big.md", reason: "too_large_kept" }]);
    await expect(liveInvoke("list_unreadable_files", { id: "src/1" })).resolves.toEqual([{ path: "/notes/big.md", reason: "too_large_kept" }]);
    expect(last()).toMatchObject({ url: "/api/sources/src%2F1/unreadable-files", method: "GET" });
  });

  it("deletes a folder as the person, so pages they wrote may go", async () => {
    stubDaemon({ path: "Work", archived_pages: 1 });
    await liveInvoke("knowledge_folder_delete", { path: "Work", shownPages: ["note"] });
    const calls = vi.mocked(fetch).mock.calls as unknown as [string, RequestInit][];
    const [url, init] = calls[calls.length - 1];
    expect(url).toBe("/api/knowledge/folders/delete");
    expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
    expect(JSON.parse(String(init.body))).toEqual({ path: "Work", ask_first: false, archive_pages: true, shown_pages: ["note"] });
  });

  it("checks a typed folder path as the person, with the key", async () => {
    sessionStorage.setItem("wenlan-person-key", "ab".repeat(32));
    try {
      const answer = { exists: true, is_dir: true, path: "/Users/me/My Drive", readable: true };
      stubDaemon(answer);
      await expect(liveInvoke("check_folder", { path: "~/My Drive" })).resolves.toEqual(answer);
      const calls = vi.mocked(fetch).mock.calls as unknown as [string, RequestInit][];
      const [url, init] = calls[calls.length - 1];
      expect(url).toBe("/api/fs/folder-check?path=~%2FMy%20Drive");
      expect(init.method).toBe("GET");
      expect(init.headers).toMatchObject({ "x-wenlan-caller": "person", "x-wenlan-person-key": "ab".repeat(32) });
    } finally {
      sessionStorage.clear();
    }
  });

  it("keeps the preview fixtures outside the web build", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    await expect(liveInvoke("get_telemetry_status")).resolves.toEqual({ enabled: false, available: false, pending_operations: 0 });
    await expect(liveInvoke("sync_registered_source", { id: "folder-1" })).resolves.toMatchObject({ files_found: 12 });
    expect(fetch).not.toHaveBeenCalled();
  });
});

describe("person key (UX-SKILL-13)", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    sessionStorage.clear();
    document.head.innerHTML = "";
    window.history.replaceState(null, "", "/");
  });
  const KEY = "ab".repeat(32);

  it("ux_skill_13 web page path: takes the session token from the page once and drops the pass", async () => {
    const { takePersonKeyFromPage, readPersonKey, PERSON_SESSION_META } = await import("./live-invoke");
    window.history.replaceState(null, "", "/?pass=" + "cd".repeat(32) + "&x=1");
    const meta = document.createElement("meta");
    meta.name = PERSON_SESSION_META;
    meta.content = KEY;
    document.head.appendChild(meta);
    takePersonKeyFromPage();
    expect(readPersonKey()).toBe(KEY);
    expect(document.querySelector(`meta[name="${PERSON_SESSION_META}"]`)).toBeNull();
    expect(window.location.search).toBe("?x=1");
  });

  it("ux_skill_13 a page with no key keeps none", async () => {
    const { takePersonKeyFromPage, readPersonKey } = await import("./live-invoke");
    takePersonKeyFromPage();
    expect(readPersonKey()).toBeNull();
  });

  it("UX-SKILL-2 sends the person mark on page reads and edits", async () => {
    const { liveInvoke, PERSON_KEY_HEADER } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    sessionStorage.setItem("wenlan-person-key", KEY);
    await liveInvoke("get_page_links", { pageId: "p" });
    await liveInvoke("remove_page_look", { pageId: "p" });
    await liveInvoke("get_note_proposal", { id: "n1" });
    const [read, edit, other] = fetch.mock.calls as unknown as [string, RequestInit][];
    for (const [, init] of [read, edit]) {
      expect(init.headers).toMatchObject({ "x-wenlan-caller": "person", [PERSON_KEY_HEADER]: KEY });
    }
    expect(other[1].headers ?? {}).not.toHaveProperty(PERSON_KEY_HEADER);
  });

  it("UX-SKILL-2 reads a stopped page's file as the person in a tab that has only the cookie", async () => {
    const { liveInvoke, PERSON_KEY_HEADER } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async (_path: string, init?: RequestInit) =>
      init?.method === "HEAD" ? new Response(null, { status: 403 }) : new Response("bytes"),
    );
    vi.stubGlobal("fetch", fetch);
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:shown");
    sessionStorage.removeItem("wenlan-person-key");
    expect(await liveInvoke("show_page_file", { pageId: "p", path: "a.png", name: "a.png" })).toBe("blob:shown");
    const [, read] = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(read[1].headers).toMatchObject({ "x-wenlan-caller": "person" });
    expect(read[1].headers).not.toHaveProperty(PERSON_KEY_HEADER);
  });

  it("ux_skill_13 sends the key only on the person's own gestures", async () => {
    const { liveInvoke, PERSON_KEY_HEADER } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    sessionStorage.setItem("wenlan-person-key", KEY);
    await liveInvoke("accept_note_proposal", { id: "n1" });
    await liveInvoke("get_note_proposal", { id: "n1" });
    const [gesture, read] = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(gesture[1].headers).toMatchObject({ "x-wenlan-caller": "person", [PERSON_KEY_HEADER]: KEY });
    expect(read[1].headers ?? {}).not.toHaveProperty(PERSON_KEY_HEADER);
  });

  it("UX-RULE-SHARE-4: the owner's offers list and decision go out as the person", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("[]"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_rules_proposals");
    await liveInvoke("team_rules_decide", { id: "a/b", accept: true });
    await liveInvoke("team_rules_decide", { id: "c", accept: false });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url, init]) => [url, init.method, init.body ? JSON.parse(String(init.body)) : undefined])).toEqual([
      ["/api/team/rules/proposals", "POST", {}],
      ["/api/team/rules/proposals/a%2Fb/decision", "POST", { accept: true }],
      ["/api/team/rules/proposals/c/decision", "POST", { accept: false }],
    ]);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("accepting or dismissing a suggested change goes out as the person", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("accept_pending_revision", { sourceId: "m1" });
    await liveInvoke("dismiss_pending_revision", { sourceId: "m1" });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls).toHaveLength(2);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("declining a suggested note change goes out as the person", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("dismiss_note_proposal", { id: "n1" });
    const [[path, init]] = fetch.mock.calls as unknown as [string, RequestInit][];
    expect([path, init.method]).toEqual(["/api/notes/proposals/n1", "DELETE"]);
    expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("joining a team, and following one of its Spaces, goes out as the person", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_remember_membership", { code: "x" });
    await liveInvoke("join_team_space", { localSpace: "Notes", serverSpace: "Notes", code: "x" });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls).toHaveLength(2);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("UX-RULE-SHARE-6: making someone an admin, and taking it back, goes out as the person", async () => {
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_set_admin", { id: "m/1", admin: true });
    await liveInvoke("team_set_admin", { id: "m2", admin: false });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url, init]) => [url, init.method, init.body ? JSON.parse(String(init.body)) : undefined])).toEqual([
      ["/daemon/api/team/members/m%2F1/admin", "PUT", { admin: true }],
      ["/daemon/api/team/members/m2/admin", "PUT", { admin: false }],
    ]);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("UX-RULE-SHARE-8: lock and unlock go out as the person with the lock they saw, naming a team elsewhere only when there is one", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_rules_lock", { space: "everyone", heading: "Never push to main", reason: "safety", head: "h1", team: null, undo: "" });
    await liveInvoke("team_rules_lock", { space: "Roadmap", heading: "Keys", reason: "permissions", head: "h2", team: "https://team.example.test", undo: "" });
    await liveInvoke("team_rules_unlock", { space: "everyone", heading: "Never push to main", team: null, undo: "2026-12-11T09:00:00Z", copies: [] });
    await liveInvoke("team_rules_unlock", { space: "everyone", heading: "Keys", team: null, undo: "2026-12-11T09:00:00Z", copies: ["2026-12-11T09:00:00Z", "2026-12-12T09:00:00Z"] });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url, init]) => [url, init.method, init.body ? JSON.parse(String(init.body)) : undefined])).toEqual([
      ["/api/team/rules/locks", "POST", { space: "everyone", heading: "Never push to main", reason: "safety", head: "h1", undo: "" }],
      ["/api/team/rules/locks", "POST", { space: "Roadmap", heading: "Keys", reason: "permissions", head: "h2", team: "https://team.example.test", undo: "" }],
      ["/api/team/rules/unlock", "POST", { space: "everyone", heading: "Never push to main", undo: "2026-12-11T09:00:00Z" }],
      ["/api/team/rules/unlock", "POST", { space: "everyone", heading: "Keys", undo: "2026-12-11T09:00:00Z", copies: ["2026-12-11T09:00:00Z", "2026-12-12T09:00:00Z"] }],
    ]);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("UX-SKILL-SHARE-3: the owner's skill share, stop and list go out as the person", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_skills_shared");
    await liveInvoke("team_skills_share", { name: "ship", space: "everyone" });
    await liveInvoke("team_skills_share", { name: "ship", space: "everyone", replace: true });
    await liveInvoke("team_skills_unshare", { name: "ship" });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url, init]) => [url, init.method ?? "GET", init.body ? JSON.parse(String(init.body)) : undefined])).toEqual([
      ["/api/team/skills/shared", "GET", undefined],
      ["/api/team/skills/share", "POST", { name: "ship", space: "everyone" }],
      ["/api/team/skills/share", "POST", { name: "ship", space: "everyone", replace: true }],
      ["/api/team/skills/unshare", "POST", { name: "ship" }],
    ]);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("UX-SKILL-SHARE-4: the owner's answer to a skill offer goes out as the person", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_skills_decide", { id: "a/b", accept: true });
    await liveInvoke("team_skills_decide", { id: "c", accept: false });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls.map(([url, init]) => [url, init.method, init.body ? JSON.parse(String(init.body)) : undefined])).toEqual([
      ["/api/team/skills/offers/a%2Fb/decision", "POST", { accept: true }],
      ["/api/team/skills/offers/c/decision", "POST", { accept: false }],
    ]);
    for (const [, init] of calls) expect(init.headers).toMatchObject({ "x-wenlan-caller": "person" });
  });

  it("ux_skill_13 without a key the gesture goes out with the marker only", async () => {
    const { liveInvoke, PERSON_KEY_HEADER } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("accept_note_proposal", { id: "n1" });
    const [gesture] = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(gesture[1].headers ?? {}).not.toHaveProperty(PERSON_KEY_HEADER);
  });

  it("asks whether this tab is the person as the person, and reads a failure as unknown", async () => {
    const { askPersonHere, PERSON_KEY_HEADER } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    sessionStorage.setItem("wenlan-person-key", KEY);
    const fetch = vi.fn(async () => new Response(JSON.stringify({ person: false })));
    vi.stubGlobal("fetch", fetch);
    await expect(askPersonHere()).resolves.toBe(false);
    const [[path, init]] = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(path).toBe("/api/person/here");
    expect(init.headers).toMatchObject({ "x-wenlan-caller": "person", [PERSON_KEY_HEADER]: KEY });
    vi.stubGlobal("fetch", vi.fn(async () => { throw new TypeError("offline"); }));
    await expect(askPersonHere()).resolves.toBeNull();
  });

  it("does not cache joined team library reads", async () => {
    const { liveInvoke } = await import("./live-invoke");
    vi.stubGlobal("__WENLAN_WEB__", true);
    const fetch = vi.fn(async () => new Response(JSON.stringify({ teams: [] })));
    vi.stubGlobal("fetch", fetch);
    await liveInvoke("team_joined_library");
    await liveInvoke("team_joined_page", { teamId: "t1", pageId: "p1" });
    const calls = fetch.mock.calls as unknown as [string, RequestInit][];
    expect(calls[0]?.[1]).toMatchObject({ cache: "no-store" });
    expect(calls[1]?.[1]).toMatchObject({ cache: "no-store" });
  });
});

describe("pageFromWire", () => {
  it("folds the pages a page relies on into it, as the desktop app does", async () => {
    const { pageFromWire } = await import("./live-invoke");
    const page = pageFromWire({
      page: { id: "p1" },
      basis: [{ page_id: "b1", state: "ok" }],
      code_basis: [{ file: "a.rs" }],
    }) as Record<string, unknown>;
    expect(page.basis).toEqual([{ page_id: "b1", state: "ok" }]);
    expect(page.code_basis).toEqual([{ file: "a.rs" }]);
    expect(pageFromWire({ page: { id: "p2", basis: [] }, basis: [{ page_id: "x" }] })).toEqual({ id: "p2", basis: [] });
    expect(pageFromWire({ page: null })).toBeNull();
    expect(pageFromWire({})).toBeNull();
  });
});
