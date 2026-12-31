import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import { createElement, type PropsWithChildren } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  createPageDraft,
  discardPageDraft,
  updatePageDraft,
  type Page,
} from "../../../lib/tauri";
import {
  usePageDraftAutosave,
  type PageDraftSnapshot,
} from "./usePageDraftAutosave";

vi.mock("../../../lib/tauri", () => ({
  createPageDraft: vi.fn(),
  discardPageDraft: vi.fn(),
  updatePageDraft: vi.fn(),
}));

const EMPTY: PageDraftSnapshot = { title: "", content: "", space: null };

function page(
  overrides: Partial<Page> & Pick<Page, "id" | "title" | "content" | "version">,
): Page {
  return {
    summary: null,
    entity_id: null,
    domain: null,
    space: null,
    source_memory_ids: [],
    status: "draft",
    creation_kind: "authored",
    review_status: "unconfirmed",
    created_at: "2026-07-16T00:00:00Z",
    last_compiled: "2026-07-16T00:00:00Z",
    last_modified: "2026-07-16T00:00:00Z",
    ...overrides,
  };
}

function wrapper({ children }: PropsWithChildren) {
  return createElement(
    QueryClientProvider,
    { client: new QueryClient({ defaultOptions: { queries: { retry: false } } }) },
    children,
  );
}

describe("usePageDraftAutosave", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(createPageDraft).mockReset();
    vi.mocked(updatePageDraft).mockReset();
    vi.mocked(discardPageDraft).mockReset();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("pauses pending autosave and explicit flush during composition, then saves committed text", async () => {
    vi.mocked(createPageDraft).mockImplementation(async (input) =>
      page({ id: input.clientDraftId, title: input.title, content: input.content, version: 1 }));
    const changed = { title: "中文 title", content: "輸入中", space: null };
    const { result, rerender } = renderHook(
      ({ snapshot, composing }) => usePageDraftAutosave({ initial: EMPTY, snapshot, composing }),
      { initialProps: { snapshot: EMPTY, composing: false }, wrapper },
    );
    rerender({ snapshot: changed, composing: false });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    rerender({ snapshot: changed, composing: true });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
      expect(await result.current.flush()).toBe(false);
    });
    expect(createPageDraft).not.toHaveBeenCalled();
    rerender({ snapshot: { ...changed, content: "輸入完成" }, composing: false });
    await act(async () => { await vi.advanceTimersByTimeAsync(701); });
    expect(createPageDraft).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ content: "輸入完成" }));
  });

  it("flushes the snapshot it is given before React has rendered the latest content", async () => {
    vi.mocked(createPageDraft).mockImplementation(async (input) =>
      page({ id: input.clientDraftId, title: input.title, content: input.content, version: 1 }));
    const { result } = renderHook(() => usePageDraftAutosave({ initial: EMPTY, snapshot: EMPTY }), { wrapper });
    await act(async () => {
      expect(await result.current.flush({ title: "Latest", content: "same-task text", space: null })).toBe(true);
    });
    expect(createPageDraft).toHaveBeenCalledWith(expect.objectContaining({ title: "Latest", content: "same-task text" }));
  });

  it("does not write an untouched or Space-only draft", async () => {
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );

    rerender({ snapshot: { ...EMPTY, space: "Research" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(701);
    });

    expect(createPageDraft).not.toHaveBeenCalled();
    expect(result.current.draftId).toBeNull();
  });

  it("passes folder destination only on creation and keeps it through later text and Space edits", async () => {
    vi.mocked(createPageDraft).mockImplementation(async input => page({id:input.clientDraftId,title:input.title,content:input.content,version:1,folder_path:input.folderPath,space:input.space}));
    vi.mocked(updatePageDraft).mockImplementation(async input => page({id:input.id,title:input.title,content:input.content,version:input.expectedVersion+1,folder_path:"Work/Research",space:input.space}));
    const { result, rerender } = renderHook(({snapshot}) => usePageDraftAutosave({initial:EMPTY,snapshot,folderPath:"Work/Research"}), {initialProps:{snapshot:EMPTY},wrapper});
    rerender({snapshot:{title:"Research",content:"",space:null}});
    await act(async()=>{await vi.advanceTimersByTimeAsync(701);});
    expect(createPageDraft).toHaveBeenCalledWith(expect.objectContaining({folderPath:"Work/Research"}));
    rerender({snapshot:{title:"Research",content:"More",space:"Personal"}});
    await act(async()=>{await result.current.flush();});
    expect(updatePageDraft).toHaveBeenCalledWith(expect.objectContaining({space:"Personal",content:"More"}));
    expect(updatePageDraft).toHaveBeenCalledWith(expect.not.objectContaining({folderPath:expect.anything()}));
  });

  it("persists a genuine title-only draft after 700ms", async () => {
    vi.mocked(createPageDraft).mockResolvedValue(page({
      id: "draft-1",
      title: "Working title",
      content: "",
      version: 1,
    }));
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );

    rerender({ snapshot: { title: "Working title", content: "", space: null } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(699);
    });
    expect(createPageDraft).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(createPageDraft).toHaveBeenCalledWith({
      clientDraftId: expect.stringMatching(/^page_[0-9a-f-]+$/),
      title: "Working title",
      content: "",
      space: null,
    });
    expect(result.current.draftId).toBe("draft-1");
    expect(result.current.status).toBe("saved");
  });

  it("saves every five seconds while the person types without a pause", async () => {
    let version = 0;
    const save = async (input: PageDraftSnapshot & { clientDraftId?: string }) =>
      page({ id: "draft-1", title: input.title, content: input.content, version: ++version });
    vi.mocked(createPageDraft).mockImplementation(save);
    vi.mocked(updatePageDraft).mockImplementation(save);
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );
    let typed = EMPTY;
    for (let key = 1; key <= 120; key += 1) {
      typed = { ...EMPTY, content: "x".repeat(key) };
      rerender({ snapshot: typed });
      await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    }
    expect(createPageDraft).toHaveBeenCalledTimes(1);
    expect(updatePageDraft).toHaveBeenCalledTimes(1);
    expect(result.current.hasUnsaved(typed)).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    expect(result.current.hasUnsaved(typed)).toBe(false);
  });

  it("saves the last words when a slow save outlasts the typing", async () => {
    let version = 0;
    const save = async (input: PageDraftSnapshot) => {
      await new Promise((resolve) => setTimeout(resolve, 6000));
      return page({ id: "draft-1", title: input.title, content: input.content, version: ++version });
    };
    vi.mocked(createPageDraft).mockImplementation(save);
    vi.mocked(updatePageDraft).mockImplementation(save);
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );
    let typed = EMPTY;
    for (let key = 1; key <= 105; key += 1) {
      typed = { ...EMPTY, content: "x".repeat(key) };
      rerender({ snapshot: typed });
      await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    }
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(result.current.hasUnsaved(typed)).toBe(false);
  });

  it("flushes text typed inside the debounce window without waiting 700ms", async () => {
    vi.mocked(createPageDraft).mockResolvedValue(page({
      id: "draft-quit",
      title: "Last keystroke",
      content: "",
      version: 1,
    }));
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );

    rerender({ snapshot: { title: "Last keystroke", content: "", space: null } });
    await act(async () => {
      expect(await result.current.flush()).toBe(true);
    });

    expect(createPageDraft).toHaveBeenCalledWith({
      clientDraftId: expect.stringMatching(/^page_[0-9a-f-]+$/),
      title: "Last keystroke",
      content: "",
      space: null,
    });
    expect(result.current.draftId).toBe("draft-quit");
  });

  it("persists a body-only draft while preserving raw body whitespace", async () => {
    vi.mocked(createPageDraft).mockResolvedValue(page({
      id: "draft-1",
      title: "",
      content: "  body\n",
      version: 1,
    }));
    const { rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );

    rerender({ snapshot: { title: "", content: "  body\n", space: null } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });

    expect(createPageDraft).toHaveBeenCalledWith({
      clientDraftId: expect.stringMatching(/^page_[0-9a-f-]+$/),
      title: "",
      content: "  body\n",
      space: null,
    });
  });

  it("serializes an edit made during an in-flight create into one ordered update", async () => {
    let resolveCreate!: (value: Page) => void;
    vi.mocked(createPageDraft).mockReturnValue(new Promise((resolve) => {
      resolveCreate = resolve;
    }));
    vi.mocked(updatePageDraft).mockResolvedValue(page({
      id: "draft-1",
      title: "Second",
      content: "Body",
      version: 2,
    }));
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );

    rerender({ snapshot: { title: "First", content: "Body", space: null } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(createPageDraft).toHaveBeenCalledTimes(1);

    rerender({ snapshot: { title: "Second", content: "Body", space: null } });
    await act(async () => {
      resolveCreate(page({
        id: "draft-1",
        title: "First",
        content: "Body",
        version: 1,
      }));
      await Promise.resolve();
    });

    expect(updatePageDraft).toHaveBeenCalledTimes(1);
    expect(updatePageDraft).toHaveBeenCalledWith({
      id: "draft-1",
      expectedVersion: 1,
      title: "Second",
      content: "Body",
      space: null,
    });
    expect(result.current.version).toBe(2);
  });

  it("discards a persisted draft when both title and body become empty", async () => {
    vi.mocked(discardPageDraft).mockResolvedValue();
    const initial = { title: "Draft", content: "Body", space: "Work" };
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({
        draftId: "draft-1",
        initial,
        initialVersion: 4,
        snapshot,
      }),
      { initialProps: { snapshot: initial }, wrapper },
    );

    rerender({ snapshot: { title: " ", content: "\n", space: "Work" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });

    expect(discardPageDraft).toHaveBeenCalledWith({
      id: "draft-1",
      expectedVersion: 4,
    });
    expect(result.current.draftId).toBeNull();
  });

  it("stops saying a save failed once the refused text is undone", async () => {
    vi.mocked(createPageDraft).mockResolvedValue(page({ id: "draft-1", title: "", content: "Saved", version: 1 }));
    vi.mocked(updatePageDraft).mockRejectedValue(new Error("offline"));
    const saved = { ...EMPTY, content: "Saved" };
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: saved }, wrapper },
    );
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    rerender({ snapshot: { ...EMPTY, content: "Saved and more" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    expect(result.current.status).toBe("error");
    rerender({ snapshot: saved });
    expect(result.current.status).toBe("saved");

    // Undone while the save is still failing.
    let fail: (cause: Error) => void = () => {};
    vi.mocked(updatePageDraft).mockImplementation(() => new Promise((_, reject) => { fail = reject; }));
    rerender({ snapshot: { ...EMPTY, content: "Saved and more" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    rerender({ snapshot: saved });
    await act(async () => { fail(new Error("offline")); });
    expect(result.current.status).toBe("saved");

    // A draft deleted elsewhere is not saved, whatever the fields hold.
    vi.mocked(updatePageDraft).mockRejectedValue(Object.assign(new Error("gone"), { code: "page_draft_not_found" }));
    rerender({ snapshot: { ...EMPTY, content: "Saved and more" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    rerender({ snapshot: saved });
    expect(result.current.status).toBe("error");
    expect(result.current.hasUnsaved(saved)).toBe(true);
    vi.mocked(updatePageDraft).mockRejectedValue(new Error("offline"));
    await act(async () => { expect(await result.current.retry()).toBe(false); });
    expect(result.current.status).toBe("error");
    expect(result.current.hasUnsaved(saved)).toBe(true);
  });

  it("preserves fields after a network error and retries the latest snapshot", async () => {
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(page({
        id: "draft-1",
        title: "Keep me",
        content: "Still here",
        version: 1,
      }));
    const snapshot = { title: "Keep me", content: "Still here", space: null };
    const { result } = renderHook(
      () => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(result.current.status).toBe("error");
    expect(result.current.error?.message).toBe("offline");

    await act(async () => {
      expect(await result.current.retry()).toBe(true);
    });
    expect(createPageDraft).toHaveBeenCalledTimes(2);
    const [firstAttempt, secondAttempt] = vi.mocked(createPageDraft).mock.calls.map(
      ([input]) => input,
    );
    expect(firstAttempt?.clientDraftId).toMatch(/^page_[0-9a-f-]+$/);
    expect(secondAttempt?.clientDraftId).toBe(firstAttempt?.clientDraftId);
    expect(result.current.status).toBe("saved");
  });

  it("UX-SAVE-5 tries a save again by itself when Wenlan was away, a restart long", async () => {
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))
      .mockRejectedValueOnce(new Error("HTTP POST /api/pages/drafts: error sending request"))
      .mockResolvedValueOnce(page({ id: "draft-1", title: "Garden plan", content: "Sow peas", version: 1 }));
    const snapshot = { title: "Garden plan", content: "Sow peas", space: null };
    const { result } = renderHook(() => usePageDraftAutosave({ initial: EMPTY, snapshot }), { wrapper });
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    expect(result.current.status).toBe("error");
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(result.current.status).toBe("error");
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(result.current.status).toBe("saved");
    expect(createPageDraft).toHaveBeenCalledTimes(3);
  });

  it("UX-SAVE-5 leaves what another window wrote when the answer to the first save was lost", async () => {
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))
      .mockImplementationOnce(async (input) => page({
        id: input.clientDraftId, title: "Garden plan", content: "Written in the other window", version: 2,
      }));
    const snapshot = { title: "Garden plan", content: "Sow peas", space: null };
    const { result } = renderHook(() => usePageDraftAutosave({ initial: EMPTY, snapshot }), { wrapper });
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(result.current.status).toBe("conflict");
    // The notice's button loads the other text from here.
    expect(result.current.getIdentity().draftId).toBe(vi.mocked(createPageDraft).mock.calls[0]?.[0].clientDraftId);
    await act(async () => { await vi.advanceTimersByTimeAsync(20_000); });
    expect(updatePageDraft).not.toHaveBeenCalled();
  });

  it.each([
    'Space "missing" is not registered',
    'Space "Network errors" is not registered',
    'HTTP POST /api/pages/drafts returned 400: {"error":"Space \\"Network errors\\" is not registered"}',
  ])("stops autosaving after a Space validation rejection until explicitly retried: %s", async (refusal) => {
    const validation = new Error(refusal);
    vi.mocked(createPageDraft).mockRejectedValue(validation);
    const snapshot = {
      title: "Strictly scoped",
      content: "Body",
      space: "missing",
    };
    const { result } = renderHook(
      () => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_100);
    });

    expect(createPageDraft).toHaveBeenCalledTimes(1);
    expect(result.current.status).toBe("error");
    expect(result.current.error).toBe(validation);
  });

  it("updates newer edits after an idempotent retry returns the earlier committed snapshot", async () => {
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockImplementationOnce(async (input) => page({
        id: input.clientDraftId,
        title: "First title",
        content: "First body",
        space: "Wenlan Core",
        version: 1,
      }));
    vi.mocked(updatePageDraft).mockImplementation(async (input) => page({
      id: input.id,
      title: input.title,
      content: input.content,
      space: input.space,
      version: 2,
    }));
    const first: PageDraftSnapshot = {
      title: "First title",
      content: "First body",
      space: "Wenlan",
    };
    const second: PageDraftSnapshot = {
      title: "Newer title",
      content: "Newer body",
      space: "Research",
    };
    const onSpaceReconciled = vi.fn();
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({
        initial: EMPTY,
        onSpaceReconciled,
        snapshot,
      }),
      { initialProps: { snapshot: first }, wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(result.current.status).toBe("error");

    rerender({ snapshot: second });
    await act(async () => {
      expect(await result.current.retry()).toBe(true);
    });

    const [firstAttempt, secondAttempt] = vi.mocked(createPageDraft).mock.calls.map(
      ([input]) => input,
    );
    expect(secondAttempt?.clientDraftId).toBe(firstAttempt?.clientDraftId);
    expect(secondAttempt).toMatchObject(first);
    expect(updatePageDraft).toHaveBeenCalledWith({
      id: firstAttempt?.clientDraftId,
      expectedVersion: 1,
      ...second,
    });
    expect(result.current.status).toBe("saved");
    expect(result.current.version).toBe(2);
    expect(onSpaceReconciled).not.toHaveBeenCalled();
  });

  it("adopts a renamed server Space after create replay instead of PUTting the obsolete name", async () => {
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockImplementationOnce(async (input) => page({
        id: input.clientDraftId,
        title: input.title,
        content: input.content,
        space: "Wenlan Core",
        version: 2,
      }));
    const snapshot: PageDraftSnapshot = {
      title: "Replay identity",
      content: "Body",
      space: "Wenlan",
    };
    const onSpaceReconciled = vi.fn();
    const { result } = renderHook(
      () => usePageDraftAutosave({
        initial: EMPTY,
        onSpaceReconciled,
        snapshot,
      }),
      { wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(result.current.status).toBe("error");

    await act(async () => {
      expect(await result.current.retry()).toBe(true);
    });

    expect(updatePageDraft).not.toHaveBeenCalled();
    expect(onSpaceReconciled).toHaveBeenCalledWith("Wenlan Core");
    expect(result.current.status).toBe("saved");
    expect(result.current.version).toBe(2);
  });

  it("reconciles and discards an ambiguous create after the editor is cleared", async () => {
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockImplementationOnce(async (input) => page({
        id: input.clientDraftId,
        title: "Transient title",
        content: "Transient body",
        version: 1,
      }));
    vi.mocked(discardPageDraft).mockResolvedValue();
    const first: PageDraftSnapshot = {
      title: "Transient title",
      content: "Transient body",
      space: null,
    };
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: first }, wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(result.current.status).toBe("error");

    rerender({ snapshot: EMPTY });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });

    const recoveredId = vi.mocked(createPageDraft).mock.calls[0]?.[0].clientDraftId;
    expect(createPageDraft).toHaveBeenCalledTimes(2);
    expect(discardPageDraft).toHaveBeenCalledWith({
      id: recoveredId,
      expectedVersion: 1,
    });
    expect(result.current.draftId).toBeNull();
    expect(result.current.status).toBe("idle");
  });

  it("finishes an ambiguous discard before saving replacement content", async () => {
    const missing = Object.assign(new Error("gone"), {
      code: "page_draft_not_found",
    });
    vi.mocked(discardPageDraft)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockRejectedValueOnce(missing);
    vi.mocked(createPageDraft).mockImplementation(async (input) => page({
      id: input.clientDraftId,
      title: input.title,
      content: input.content,
      version: 1,
    }));
    const initial: PageDraftSnapshot = {
      title: "Discard me",
      content: "Body",
      space: null,
    };
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({
        draftId: "draft-1",
        initial,
        initialVersion: 3,
        snapshot,
      }),
      { initialProps: { snapshot: initial }, wrapper },
    );

    rerender({ snapshot: EMPTY });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(result.current.status).toBe("error");
    expect(result.current.draftId).toBe("draft-1");

    rerender({ snapshot: { title: "Replacement", content: "", space: null } });
    await act(async () => {
      expect(await result.current.retry()).toBe(true);
    });

    expect(createPageDraft).toHaveBeenCalledWith({
      clientDraftId: expect.stringMatching(/^page_[0-9a-f-]+$/),
      title: "Replacement",
      content: "",
      space: null,
    });
    expect(updatePageDraft).not.toHaveBeenCalled();
    expect(result.current.status).toBe("saved");
    expect(result.current.draftId).toMatch(/^page_[0-9a-f-]+$/);
  });

  it("rotates a collided client draft id once before surfacing an error", async () => {
    const collision = Object.assign(new Error("collision"), {
      code: "page_draft_id_conflict",
    });
    vi.mocked(createPageDraft)
      .mockRejectedValueOnce(collision)
      .mockImplementationOnce(async (input) => page({
        id: input.clientDraftId,
        title: input.title,
        content: input.content,
        version: 1,
      }));
    const snapshot = { title: "Unique draft", content: "", space: null };
    const { result } = renderHook(
      () => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });

    const [collided, replacement] = vi.mocked(createPageDraft).mock.calls.map(
      ([input]) => input.clientDraftId,
    );
    expect(collided).toMatch(/^page_[0-9a-f-]+$/);
    expect(replacement).toMatch(/^page_[0-9a-f-]+$/);
    expect(replacement).not.toBe(collided);
    expect(result.current.status).toBe("saved");
  });

  it("surfaces save state after React StrictMode replays mount effects", async () => {
    vi.mocked(createPageDraft).mockRejectedValue(new Error("offline"));
    const snapshot = { title: "Keep me", content: "", space: null };
    const { result } = renderHook(
      () => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { reactStrictMode: true, wrapper },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });

    expect(result.current.status).toBe("error");
    expect(result.current.error?.message).toBe("offline");
  });

  it("blocks a stale CAS generic retry until a remote snapshot is adopted", async () => {
    const conflict = Object.assign(new Error("stale"), {
      code: "draft_version_conflict",
      currentVersion: 8,
    });
    vi.mocked(updatePageDraft).mockRejectedValueOnce(conflict);
    const initial = { title: "Draft", content: "Old", space: null };
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({
        draftId: "draft-1",
        initial,
        initialVersion: 7,
        snapshot,
      }),
      { initialProps: { snapshot: initial }, wrapper },
    );

    rerender({ snapshot: { ...initial, content: "Mine" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    expect(result.current.status).toBe("conflict");

    await act(async () => {
      expect(await result.current.retry()).toBe(false);
    });
    expect(updatePageDraft).toHaveBeenCalledTimes(1);

    act(() => {
      result.current.adoptRemote({
        draftId: "draft-1",
        version: 8,
        snapshot: { title: "Draft", content: "Latest", space: null },
      });
    });
    expect(result.current.status).toBe("saved");
    expect(result.current.version).toBe(8);
  });

  it("flush waits for the in-flight write and its ordered follow-up", async () => {
    let resolveCreate!: (value: Page) => void;
    vi.mocked(createPageDraft).mockReturnValue(new Promise((resolve) => {
      resolveCreate = resolve;
    }));
    vi.mocked(updatePageDraft).mockResolvedValue(page({
      id: "draft-1",
      title: "Second",
      content: "Body",
      version: 2,
    }));
    const { result, rerender } = renderHook(
      ({ snapshot }) => usePageDraftAutosave({ initial: EMPTY, snapshot }),
      { initialProps: { snapshot: EMPTY }, wrapper },
    );

    rerender({ snapshot: { title: "First", content: "Body", space: null } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(700);
    });
    rerender({ snapshot: { title: "Second", content: "Body", space: null } });

    let flushResult: boolean | undefined;
    await act(async () => {
      const flushing = result.current.flush().then((value) => {
        flushResult = value;
      });
      resolveCreate(page({
        id: "draft-1",
        title: "First",
        content: "Body",
        version: 1,
      }));
      await flushing;
    });

    expect(flushResult).toBe(true);
    expect(updatePageDraft).toHaveBeenCalledWith(expect.objectContaining({
      expectedVersion: 1,
      title: "Second",
    }));
  });
});
