import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  createPageDraft,
  discardPageDraft,
  updatePageDraft,
  type Page,
} from "../../../lib/tauri";
import { isDaemonUnreachableError } from "../../../lib/setupErrors";
import { followFolder, onFolderMove } from "./folderMoves";

export type PageDraftSnapshot = {
  readonly title: string;
  readonly content: string;
  readonly space: string | null;
};

export type PageDraftAutosaveStatus =
  | "idle"
  | "saving"
  | "saved"
  | "error"
  | "conflict";

type RemoteDraft = {
  readonly draftId: string;
  readonly version: number;
  readonly snapshot: PageDraftSnapshot;
};

type PendingCreate = {
  readonly clientDraftId: string;
  readonly snapshot: PageDraftSnapshot;
};

type PendingDiscard = {
  readonly draftId: string;
  readonly version: number;
  readonly snapshot: PageDraftSnapshot;
};

type UsePageDraftAutosaveOptions = {
  readonly draftId?: string;
  readonly folderPath?: string;
  readonly enabled?: boolean;
  /** An IME composition is in progress: hold autosave until its text is committed. */
  readonly composing?: boolean;
  readonly initial: PageDraftSnapshot;
  readonly initialVersion?: number;
  readonly onDraftIdentity?: (draftId: string) => void;
  readonly onSpaceReconciled?: (space: string | null) => void;
  readonly snapshot: PageDraftSnapshot;
};

const SAVE_PAUSE_MS = 700;
/** Nonstop typing never waits longer than this for a save. */
const MAX_WAIT_MS = 5000;
/** The pause before a save that Wenlan did not answer is tried again. */
const SAVE_AGAIN_MS = 10_000;

const INVENTORY_QUERY_KEYS = [
  ["pages"],
  ["pages", "active"],
  ["pages", "draft"],
  ["recent-concepts"],
  ["recent-pages"],
  ["space-pages"],
  ["spaces-page-counts"],
  ["sidebar-space-page-counts"],
] as const;

function sameText(left: PageDraftSnapshot, right: PageDraftSnapshot): boolean {
  return left.title === right.title && left.content === right.content;
}

function sameSnapshot(left: PageDraftSnapshot, right: PageDraftSnapshot): boolean {
  return sameText(left, right) && left.space === right.space;
}

/** Nothing answered. A refusal can hold any words, a Space's name say, so
 *  only what the request itself says counts: a browser's TypeError, or the
 *  app's line about the request that never got an answer. */
function wentUnanswered(error: Error): boolean {
  return error instanceof TypeError
    || (/^HTTP [A-Z]+ [^\s:]+: /.test(error.message) && isDaemonUnreachableError(error));
}

function isMeaningful(snapshot: PageDraftSnapshot): boolean {
  return snapshot.title.trim().length > 0 || snapshot.content.trim().length > 0;
}

function newClientDraftId(): string {
  return `page_${crypto.randomUUID()}`;
}

function snapshotFromPage(page: Page): PageDraftSnapshot {
  return {
    title: page.title,
    content: page.content,
    space: page.space === undefined ? page.domain ?? null : page.space,
  };
}

function errorCode(error: unknown): string | null {
  if (!error || typeof error !== "object" || !("code" in error)) return null;
  const code = (error as { code?: unknown }).code;
  return typeof code === "string" ? code : null;
}

export function usePageDraftAutosave({
  draftId: initialDraftId,
  folderPath,
  enabled = true,
  composing = false,
  initial,
  initialVersion,
  onDraftIdentity,
  onSpaceReconciled,
  snapshot,
}: UsePageDraftAutosaveOptions) {
  const queryClient = useQueryClient();
  const [draftId, setDraftId] = useState<string | null>(initialDraftId ?? null);
  const [version, setVersion] = useState<number | null>(initialVersion ?? null);
  const [status, setStatus] = useState<PageDraftAutosaveStatus>(
    initialDraftId ? "saved" : "idle",
  );
  const [error, setError] = useState<Error | null>(null);

  const mountedRef = useRef(true);
  const latestRef = useRef(snapshot);
  // The folder may be renamed or deleted before the first word is saved.
  const folderPathRef = useRef(folderPath);
  useEffect(() => { folderPathRef.current = folderPath; }, [folderPath]);
  useEffect(() => onFolderMove((move) => {
    if (folderPathRef.current !== undefined) folderPathRef.current = followFolder(folderPathRef.current, move);
  }), []);
  const composingRef = useRef(composing);
  composingRef.current = composing;
  const persistedRef = useRef(initial);
  const draftIdRef = useRef<string | null>(initialDraftId ?? null);
  const clientDraftIdRef = useRef<string | null>(null);
  const versionRef = useRef<number | null>(initialVersion ?? null);
  const pendingCreateRef = useRef<PendingCreate | null>(null);
  const pendingDiscardRef = useRef<PendingDiscard | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const loopRef = useRef<Promise<boolean> | null>(null);
  const conflictRef = useRef(false);
  /** The draft was deleted elsewhere: the text is only on this screen. */
  const goneRef = useRef(false);
  /** When the oldest text not yet sent was typed. */
  const dirtySinceRef = useRef<number | null>(null);
  /** The running save stops after one snapshot: the five-second save during nonstop typing. */
  const oneSnapshotRef = useRef(false);

  latestRef.current = snapshot;
  if (clientDraftIdRef.current === null) {
    clientDraftIdRef.current = newClientDraftId();
  }

  const updateState = useCallback((
    nextStatus: PageDraftAutosaveStatus,
    nextError: Error | null = null,
  ) => {
    if (!mountedRef.current) return;
    setStatus(nextStatus);
    setError(nextError);
  }, []);

  const invalidateInventories = useCallback(async (pageId?: string | null) => {
    const invalidations = INVENTORY_QUERY_KEYS.map((queryKey) =>
      queryClient.invalidateQueries({ queryKey: [...queryKey] })
    );
    if (pageId) {
      invalidations.push(queryClient.invalidateQueries({ queryKey: ["page", pageId] }));
      invalidations.push(queryClient.invalidateQueries({ queryKey: ["page-draft", pageId] }));
    }
    await Promise.all(invalidations);
  }, [queryClient]);

  const saveLatest = useCallback(async (oneSnapshot = false): Promise<boolean> => {
    if (conflictRef.current || composingRef.current) return false;
    if (loopRef.current) {
      // Whoever joins a running save waits for text newer than its snapshot.
      oneSnapshotRef.current = false;
      return loopRef.current;
    }
    oneSnapshotRef.current = oneSnapshot;

    const loop = (async () => {
      let idCollisionRetries = 0;
      let savedOne = false;
      while (enabled) {
        if (composingRef.current) return false;
        if (savedOne && oneSnapshotRef.current) return sameSnapshot(latestRef.current, persistedRef.current);
        dirtySinceRef.current = null;
        const next = latestRef.current;
        const currentId = draftIdRef.current;
        const pendingCreate = pendingCreateRef.current;
        const pendingDiscard = pendingDiscardRef.current;

        if (
          sameSnapshot(next, persistedRef.current)
          && !pendingCreate
          && !pendingDiscard
          && !goneRef.current
        ) {
          if (mountedRef.current && currentId) updateState("saved");
          return true;
        }

        if (!isMeaningful(next) && !currentId && !pendingCreate && !pendingDiscard) {
          // A Space selection alone is only local editor context.
          persistedRef.current = next;
          updateState("idle");
          return true;
        }

        updateState("saving");
        try {
          if (pendingDiscard) {
            try {
              await discardPageDraft({
                id: pendingDiscard.draftId,
                expectedVersion: pendingDiscard.version,
              });
            } catch (cause) {
              if (errorCode(cause) !== "page_draft_not_found") throw cause;
            }
            pendingDiscardRef.current = null;
            draftIdRef.current = null;
            goneRef.current = false;
            clientDraftIdRef.current = newClientDraftId();
            versionRef.current = null;
            persistedRef.current = pendingDiscard.snapshot;
            if (mountedRef.current) {
              setDraftId(null);
              setVersion(null);
            }
            await invalidateInventories(pendingDiscard.draftId);
            updateState("idle");
            continue;
          }

          if (pendingCreate) {
            const saved = await createPageDraft({
              clientDraftId: pendingCreate.clientDraftId,
              ...(folderPathRef.current !== undefined ? { folderPath: folderPathRef.current } : {}),
              ...pendingCreate.snapshot,
            });
            pendingCreateRef.current = null;
            draftIdRef.current = saved.id;
            versionRef.current = saved.version;
            // Publish ownership before inventory invalidation can expose the
            // new draft to another editor group.
            onDraftIdentity?.(saved.id);
            const savedSnapshot = saved.id === pendingCreate.clientDraftId
              ? snapshotFromPage(saved)
              : pendingCreate.snapshot;
            // The answer to the first save was lost and another window has
            // written since: its words are not this window's to replace.
            if (
              saved.id === pendingCreate.clientDraftId
              && saved.version > 1
              && !sameText(savedSnapshot, pendingCreate.snapshot)
              && !sameText(savedSnapshot, latestRef.current)
            ) {
              conflictRef.current = true;
              if (mountedRef.current) {
                setDraftId(saved.id);
                setVersion(saved.version);
              }
              await invalidateInventories(saved.id);
              updateState("conflict", new Error("The page changed in another window."));
              return false;
            }
            if (
              saved.id === pendingCreate.clientDraftId
              && latestRef.current.space === pendingCreate.snapshot.space
              && savedSnapshot.space !== pendingCreate.snapshot.space
            ) {
              latestRef.current = {
                ...latestRef.current,
                space: savedSnapshot.space,
              };
              if (mountedRef.current) onSpaceReconciled?.(savedSnapshot.space);
            }
            persistedRef.current = savedSnapshot;
            if (mountedRef.current) {
              setDraftId(saved.id);
              setVersion(saved.version);
            }
            await invalidateInventories(saved.id);
            updateState("saved");
            savedOne = true;
            continue;
          }

          if (!isMeaningful(next) && currentId) {
            const currentVersion = versionRef.current;
            if (currentVersion == null) throw new Error("Draft version is unavailable.");
            pendingDiscardRef.current = {
              draftId: currentId,
              version: currentVersion,
              snapshot: next,
            };
            continue;
          }

          let saved: Page;
          let savedSnapshot = next;
          if (!currentId) {
            const clientDraftId = clientDraftIdRef.current ?? newClientDraftId();
            clientDraftIdRef.current = clientDraftId;
            pendingCreateRef.current = {
              clientDraftId,
              snapshot: next,
            };
            saved = await createPageDraft({
              clientDraftId,
              ...(folderPathRef.current !== undefined ? { folderPath: folderPathRef.current } : {}),
              ...next,
            });
            pendingCreateRef.current = null;
            if (saved.id === clientDraftId) {
              savedSnapshot = snapshotFromPage(saved);
            }
          } else {
            const currentVersion = versionRef.current;
            if (currentVersion == null) throw new Error("Draft version is unavailable.");
            saved = await updatePageDraft({
              id: currentId,
              expectedVersion: currentVersion,
              ...next,
            });
            savedSnapshot = snapshotFromPage(saved);
          }

          draftIdRef.current = saved.id;
          versionRef.current = saved.version;
          if (!currentId) onDraftIdentity?.(saved.id);
          persistedRef.current = savedSnapshot;
          goneRef.current = false;
          if (mountedRef.current) {
            setDraftId(saved.id);
            setVersion(saved.version);
          }
          await invalidateInventories(saved.id);
          updateState("saved");
          savedOne = true;
        } catch (cause) {
          const nextError = cause instanceof Error ? cause : new Error(String(cause));
          const code = errorCode(cause);
          if (code === "page_draft_not_found") goneRef.current = true;
          if (
            code === "page_draft_id_conflict"
            && !currentId
            && idCollisionRetries < 1
          ) {
            idCollisionRetries += 1;
            pendingCreateRef.current = null;
            clientDraftIdRef.current = newClientDraftId();
            continue;
          }
          if (code === "draft_version_conflict") {
            conflictRef.current = true;
            updateState("conflict", nextError);
          } else if (
            !goneRef.current
            && draftIdRef.current
            && !pendingCreateRef.current
            && !pendingDiscardRef.current
            && sameSnapshot(latestRef.current, persistedRef.current)
          ) {
            // Undone while the save was failing: nothing is unsaved.
            updateState("saved");
            return true;
          } else {
            updateState("error", nextError);
          }
          return false;
        }
      }
      return true;
    })();

    loopRef.current = loop;
    try {
      return await loop;
    } finally {
      if (loopRef.current === loop) loopRef.current = null;
    }
  }, [enabled, invalidateInventories, onDraftIdentity, onSpaceReconciled, updateState]);

  /** Save now. `latest` is what the fields hold when it is newer than the
   *  last render (an editor change and a tab switch in the same task). */
  const flush = useCallback(async (latest?: PageDraftSnapshot): Promise<boolean> => {
    if (latest) latestRef.current = latest;
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    return saveLatest();
  }, [saveLatest]);

  const retry = useCallback(async (): Promise<boolean> => {
    if (conflictRef.current) return false;
    return flush();
  }, [flush]);

  // Wenlan was away, for a restart say: nobody has to press Retry or type on.
  // What it refused waits for the person.
  useEffect(() => {
    if (status !== "error" || !error || !wentUnanswered(error)) return;
    const timer = setTimeout(() => { if (!goneRef.current) void flush(); }, SAVE_AGAIN_MS);
    return () => clearTimeout(timer);
  }, [error, flush, status]);

  const adoptRemote = useCallback((remote: RemoteDraft) => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    conflictRef.current = false;
    goneRef.current = false;
    pendingCreateRef.current = null;
    pendingDiscardRef.current = null;
    draftIdRef.current = remote.draftId;
    versionRef.current = remote.version;
    persistedRef.current = remote.snapshot;
    latestRef.current = remote.snapshot;
    if (mountedRef.current) {
      setDraftId(remote.draftId);
      setVersion(remote.version);
      updateState("saved");
    }
  }, [updateState]);

  /** Whether closing the page now would lose anything typed. */
  const hasUnsaved = useCallback((live: PageDraftSnapshot): boolean => (
    loopRef.current !== null
    || pendingCreateRef.current !== null
    || pendingDiscardRef.current !== null
    || goneRef.current
    || (!sameSnapshot(live, persistedRef.current) && (draftIdRef.current !== null || isMeaningful(live)))
  ), []);

  const getIdentity = useCallback(() => ({
    draftId: draftIdRef.current,
    version: versionRef.current,
  }), []);

  /** What the last save that went through holds. */
  const getSaved = useCallback(() => persistedRef.current, []);

  useEffect(() => {
    if (!enabled || composing || conflictRef.current) return;
    if (
      sameSnapshot(snapshot, persistedRef.current)
      && !pendingCreateRef.current
      && !pendingDiscardRef.current
    ) {
      // The text that could not be saved was undone: nothing is unsaved.
      if (draftIdRef.current && !loopRef.current && !goneRef.current) updateState("saved");
      return;
    }
    if (timerRef.current) clearTimeout(timerRef.current);
    dirtySinceRef.current ??= Date.now();
    const left = dirtySinceRef.current + MAX_WAIT_MS - Date.now();
    timerRef.current = setTimeout(() => {
      timerRef.current = null;
      void saveLatest(left < SAVE_PAUSE_MS);
    }, Math.max(0, Math.min(SAVE_PAUSE_MS, left)));
    return () => {
      if (timerRef.current) {
        clearTimeout(timerRef.current);
        timerRef.current = null;
      }
    };
  }, [enabled, composing, saveLatest, snapshot.content, snapshot.space, snapshot.title]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (timerRef.current) clearTimeout(timerRef.current);
    };
  }, []);

  return {
    adoptRemote,
    draftId,
    error,
    flush,
    getIdentity,
    getSaved,
    hasUnsaved,
    retry,
    status,
    version,
  };
}
