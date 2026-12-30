// SPDX-License-Identifier: AGPL-3.0-only
import type { Page, UpdatePageInput, UpdatePageOutcome } from "../../../lib/tauri";
import type { UnsavedPageWords } from "../../../lib/unsavedPageWords";
import {
  beginPageSave,
  settlePageSave,
  type PageEditBaseline,
  type PageSaveCoordinatorState,
  type PendingPageSave,
} from "./pageSaveCoordinator";

export interface PageAutosaveSnapshot {
  baseline: PageEditBaseline | null;
  state: PageSaveCoordinatorState;
  dirty: boolean;
  readOnly: boolean;
  validation: "empty" | null;
  latest: Page | null;
}

interface PageAutosaveOptions {
  write(input: UpdatePageInput): Promise<UpdatePageOutcome>;
  read(id: string): Promise<Page | null>;
  operationId(): string;
  onChange(snapshot: PageAutosaveSnapshot): void;
  onCanonical(page: Page): void;
  onMissing?(pageId: string): void;
  /**
   * Brings a newer page into the open editor beside what was typed here, and
   * returns the editor's text; null, changing nothing, when the two changes
   * meet or the editor cannot take it now.
   */
  merge?(startedFrom: string, page: Page): string | null;
  delayMs?: number;
}

/** Nonstop typing never waits longer than this for a save. */
const MAX_WAIT_MS = 5000;
/** Waits between automatic retries of a save that did not go through. */
const RETRY_DELAYS_MS = [2000, 5000, 10000];

/** Serial snapshot writes. The editor document and its undo history stay outside. */
export class PageAutosave {
  private baseline: PageEditBaseline | null = null;
  private source = "";
  private state: PageSaveCoordinatorState = { phase: "idle" };
  private latest: Page | null = null;
  private validation: "empty" | null = null;
  private composing = false;
  private readOnly = false;
  private observedVersion = 0;
  private awaitingCanonical: PendingPageSave | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private running: Promise<boolean> | null = null;
  private generation = 0;
  /** When the oldest text not yet sent was typed. */
  private dirtySince: number | null = null;
  /** The running save stops after one snapshot, so nonstop typing cannot chain saves. */
  private oneSnapshot = false;
  private failedAttempts = 0;
  /** When the next automatic retry is due; typing does not move it. */
  private retryAt = 0;

  constructor(private options: PageAutosaveOptions) {}

  setObserver(onChange: PageAutosaveOptions["onChange"]): void {
    this.options.onChange = onChange;
  }

  snapshot(): PageAutosaveSnapshot {
    return {
      baseline: this.baseline,
      readOnly: this.readOnly,
      state: this.state,
      dirty: this.baseline !== null && (
        this.source !== this.baseline.content ||
        // A retryable operation may already have committed remotely, even if
        // the user has since undone local text back to the old baseline.
        this.state.phase !== "idle" || this.awaitingCanonical !== null
      ),
      validation: this.validation,
      latest: this.latest,
    };
  }

  reset(page: Page | null): void {
    this.cancelTimer();
    this.generation += 1;
    this.running = null;
    this.baseline = page ? { pageId: page.id, content: page.content, version: page.version } : null;
    this.source = page?.content ?? "";
    this.readOnly = !!page && page.status !== "active";
    this.observedVersion = page?.version ?? 0;
    this.state = { phase: "idle" };
    this.latest = null;
    this.awaitingCanonical = null;
    this.validation = null;
    this.composing = false;
    this.dirtySince = null;
    this.failedAttempts = 0;
    this.emit();
  }

  /** What is typed and not known to be saved, to keep when the window closes. */
  unsaved(): UnsavedPageWords | null {
    if (!this.baseline || !this.snapshot().dirty) return null;
    return {
      baseline: this.baseline,
      source: this.source,
      pending: this.awaitingCanonical ?? (this.state.phase === "pending" || this.state.phase === "retryable" ? this.state.pending : null),
    };
  }

  /**
   * Carries on with words an earlier window could not save. Its last save may
   * have gone through unheard, so that same one is asked about first.
   */
  resume(words: UnsavedPageWords): void {
    if (!this.baseline || this.readOnly || words.baseline.pageId !== this.baseline.pageId) return;
    this.baseline = words.baseline;
    this.source = words.source;
    this.observedVersion = words.baseline.version;
    this.state = words.pending
      ? { phase: "retryable", pending: words.pending, failure: { outcome: "transport" } }
      : { phase: "idle" };
    // The caller saves once its editor is ready to take in a newer page.
    this.dirtySince = Date.now();
    this.retryAt = Date.now() + MAX_WAIT_MS;
    this.emit();
  }

  dispose(): void {
    this.cancelTimer();
    this.generation += 1;
    this.running = null;
  }

  setSource(source: string): void {
    if (!this.baseline || source === this.source) return;
    this.source = source;
    this.dirtySince ??= Date.now();
    this.validation = null;
    this.emit();
    this.schedule();
  }

  setComposing(composing: boolean): void {
    this.composing = composing;
    if (composing) this.cancelTimer();
    else {
      // Nothing may move under a word being composed, so a change that arrived
      // meanwhile is taken in now.
      if (this.state.phase === "conflict" && this.running === null && this.latest && this.mergePage(this.latest)) {
        this.state = { phase: "idle" };
        this.emit();
      }
      this.schedule();
    }
  }

  /**
   * Returns "adopt" when the page changed elsewhere and nothing was typed
   * here since: the caller then opens the newer page instead of a conflict.
   */
  observeCanonical(page: Page | null): "adopt" | void {
    const baseline = this.baseline;
    if (!baseline) return;
    if (page === null) {
      // A confirmed deletion is a conflict even when an older write is still
      // completing. Its late response cannot make this local draft clean.
      this.cancelTimer();
      this.generation += 1;
      this.running = null;
      this.awaitingCanonical = null;
      this.latest = null;
      this.state = {
        phase: "conflict",
        pending: this.state.phase === "idle"
          ? { operationId: this.options.operationId(), content: this.source, expectedVersion: baseline.version }
          : this.state.pending,
        message: "The canonical page no longer exists.",
      };
      this.emit();
      return;
    }
    if (page.id !== baseline.pageId || page.version < Math.max(this.observedVersion, baseline.version)) return;
    if (page.status !== "active") {
      const dirty = this.snapshot().dirty;
      this.cancelTimer();
      // Retire any old response without erasing the local document or its recovery state.
      if (!this.readOnly) { this.generation += 1; this.running = null; }
      this.readOnly = true;
      this.observedVersion = page.version;
      this.awaitingCanonical = null;
      this.latest = page;
      if (dirty) {
        this.state = {
          phase: "conflict",
          pending: this.state.phase === "idle"
            ? { operationId: this.options.operationId(), content: this.source, expectedVersion: baseline.version }
            : this.state.pending,
          message: "The canonical page is no longer active. The local draft is retained.",
        };
      }
      this.emit();
      return;
    }
    // A stale active cache cannot unlock a subsequently archived version.
    if (this.readOnly && page.version <= this.observedVersion) return;
    this.readOnly = false;
    this.observedVersion = page.version;
    if (this.state.phase === "conflict") {
      this.observeConflictLatest(page, this.state.pending.operationId);
      return;
    }
    if (this.state.phase !== "idle") return;
    if (page.version < baseline.version) return;
    if (page.content === baseline.content) {
      if (page.version !== baseline.version) {
        this.baseline = { ...baseline, version: page.version };
        this.emit();
      }
      return;
    }
    if (
      this.source === baseline.content && !this.composing && this.timer === null &&
      this.running === null && this.awaitingCanonical === null
    ) return "adopt";
    this.cancelTimer();
    this.latest = page;
    this.state = {
      phase: "conflict",
      pending: { operationId: this.options.operationId(), content: this.source, expectedVersion: baseline.version },
      message: "The canonical page changed while its editor was open.",
    };
    this.emit();
  }

  /**
   * Carries a newer canonical page into the local draft when `rewrite` turns
   * the baseline into exactly that page: the change is one this app made
   * itself (a rename's link rewrite), not an edit made elsewhere. `rewrite`
   * only checks that; the draft is rewritten once, in the editor:
   * `applyToEditor` applies the rewrite to the editor document and returns
   * that document serialized, or null when the editor cannot take it now.
   * The serialized document becomes the draft, so what is saved is what the
   * editor shows. Returns false, changing nothing, when the change is
   * anything more, or a save or composition is in progress; the caller then
   * goes on to `observeCanonical`.
   */
  rebaseOnto(page: Page, rewrite: (text: string) => string, applyToEditor: () => string | null): boolean {
    const baseline = this.baseline;
    if (
      !baseline || this.readOnly || page.id !== baseline.pageId || page.status !== "active" ||
      page.version <= baseline.version || page.version < this.observedVersion ||
      this.state.phase !== "idle" || this.composing || this.running !== null ||
      this.awaitingCanonical !== null || rewrite(baseline.content) !== page.content
    ) return false;
    const source = applyToEditor();
    if (source === null) return false;
    this.baseline = { pageId: page.id, content: page.content, version: page.version };
    this.source = source;
    this.observedVersion = page.version;
    this.latest = null;
    this.validation = null;
    this.emit();
    this.schedule();
    return true;
  }

  /**
   * Takes in a page changed elsewhere while text here waits to be saved, when
   * the two changed different paragraphs. Returns false, changing nothing,
   * otherwise; the caller then goes on to `observeCanonical`. `keepOpen` takes
   * it in with nothing typed too, so a caret resting in the text stays there.
   */
  mergeOnto(page: Page, keepOpen = false): boolean {
    if (
      page.version < this.observedVersion || this.state.phase !== "idle" ||
      this.running !== null || this.awaitingCanonical !== null ||
      (this.source === this.baseline?.content && (!keepOpen || page.content === this.source)) || !this.mergePage(page)
    ) return false;
    if (this.source === page.content) this.dirtySince = null;
    this.emit();
    this.schedule();
    return true;
  }

  private mergePage(page: Page): boolean {
    const baseline = this.baseline;
    if (
      !baseline || this.readOnly || this.composing || page.id !== baseline.pageId || page.status !== "active" ||
      page.version <= baseline.version
    ) return false;
    const source = this.options.merge?.(baseline.content, page) ?? null;
    if (source === null) return false;
    this.baseline = { pageId: page.id, content: page.content, version: page.version };
    this.source = source;
    this.observedVersion = Math.max(this.observedVersion, page.version);
    this.latest = null;
    this.validation = null;
    return true;
  }

  /** Conflict recovery reads and query observations share one monotonic owner. */
  observeConflictLatest(page: Page | null, operationId: string): Page | null {
    if (
      this.state.phase !== "conflict" ||
      this.state.pending.operationId !== operationId ||
      !this.baseline
    ) return null;
    if (page && page.id === this.baseline.pageId && page.status !== "active") {
      this.observeCanonical(page);
      return this.latest;
    }
    if (
      page && page.id === this.baseline.pageId &&
      page.version >= this.baseline.version &&
      (!this.latest || page.version > this.latest.version)
    ) {
      this.latest = page;
      this.emit();
    }
    return this.latest;
  }

  async readConflictLatest(operationId: string): Promise<Page | null> {
    if (
      !this.baseline || this.state.phase !== "conflict" ||
      this.state.pending.operationId !== operationId
    ) return null;
    const generation = this.generation;
    const pageId = this.baseline.pageId;
    const page = await this.options.read(pageId);
    // A confirmed deletion/reset invalidates an already-started recovery read.
    if (generation !== this.generation) return null;
    if (page === null) {
      this.confirmMissing(generation, pageId, operationId);
      return null;
    }
    return this.observeConflictLatest(page, operationId);
  }

  flush(): Promise<boolean> {
    this.cancelTimer();
    if (this.composing) return Promise.resolve(false);
    if (this.readOnly) return Promise.resolve(!this.snapshot().dirty);
    if (this.running) {
      this.oneSnapshot = false;
      return this.running;
    }
    if (this.state.phase === "retryable" || this.changedAfterRefusal()) return this.retry();
    if (this.state.phase !== "idle") return Promise.resolve(false);
    return this.start();
  }

  retry(oneSnapshot = false): Promise<boolean> {
    this.cancelTimer();
    if (this.readOnly || this.composing || this.state.phase === "conflict") return Promise.resolve(false);
    if (this.running) return this.running;
    let replay: PendingPageSave | undefined;
    if (this.state.phase !== "idle" && this.state.phase !== "pending") {
      // An ambiguous transport/server failure must resolve the exact operation
      // before a newer draft gets a fresh operation id and canonical version.
      if (this.state.phase === "retryable") replay = this.state.pending;
    }
    this.state = { phase: "idle" };
    return this.start(replay, oneSnapshot);
  }

  /** The person chose their text over the newer page, which stays in its history. */
  saveOverLatest(): Promise<boolean> {
    const latest = this.latest;
    if (this.state.phase !== "conflict" || !latest || latest.status !== "active" || this.readOnly || this.composing || this.running) {
      return Promise.resolve(false);
    }
    this.baseline = { pageId: latest.id, content: latest.content, version: latest.version };
    this.latest = null;
    this.awaitingCanonical = null;
    this.state = { phase: "idle" };
    this.emit();
    return this.start();
  }

  private start(replay?: PendingPageSave, oneSnapshot = false): Promise<boolean> {
    const generation = this.generation;
    this.oneSnapshot = oneSnapshot;
    const run = this.drain(generation, replay).finally(() => {
      if (this.running === run) {
        this.running = null;
        if (generation !== this.generation) return;
        if (this.state.phase === "retryable") {
          this.retryAt = Date.now() + RETRY_DELAYS_MS[Math.min(this.failedAttempts, RETRY_DELAYS_MS.length - 1)];
          this.failedAttempts += 1;
        } else {
          this.failedAttempts = 0;
        }
        this.schedule();
      }
    });
    this.running = run;
    return run;
  }

  private async drain(generation: number, replay?: PendingPageSave): Promise<boolean> {
    if (this.awaitingCanonical) {
      const pending = this.awaitingCanonical;
      this.state = { phase: "pending", pending };
      this.emit();
      if (!await this.reconcile(generation, pending)) return false;
      replay = undefined;
    }
    while (generation === this.generation && this.baseline) {
      if (this.readOnly || this.composing || this.state.phase !== "idle") return false;
      if (!replay && this.source === this.baseline.content) {
        // A retry can find nothing left to save: the refused text was undone.
        this.emit();
        return true;
      }
      const attempt = replay
        ? {
            kind: "request" as const,
            input: {
              id: this.baseline.pageId,
              content: replay.content,
              expectedVersion: replay.expectedVersion,
              operationId: replay.operationId,
              callerId: "wenlan-app" as const,
            },
            state: { phase: "pending" as const, pending: replay },
          }
        : beginPageSave(this.state, this.baseline, this.source, this.options.operationId);
      replay = undefined;
      if (attempt.kind !== "request") {
        if (attempt.kind === "invalid") this.validation = "empty";
        this.emit();
        return attempt.kind === "unchanged";
      }
      const pending = attempt.state.pending;
      this.dirtySince = null;
      this.state = attempt.state;
      this.emit();
      let outcome: UpdatePageOutcome;
      try {
        outcome = await this.options.write(attempt.input);
      } catch {
        if (generation !== this.generation) return false;
        this.state = settlePageSave(this.state, { outcome: "transport" });
        this.emit();
        return false;
      }
      if (generation !== this.generation) return false;
      if (outcome.outcome !== "saved") {
        this.state = settlePageSave(this.state, outcome);
        // A conflict shows once the newer page is read: it may be only a rename,
        // or a change to another paragraph.
        if (outcome.outcome !== "conflict") this.emit();
        if (outcome.outcome === "conflict" || (outcome.outcome === "failure" && outcome.kind === "not_found")) {
          try {
            const latest = await this.options.read(attempt.input.id);
            if (generation !== this.generation) return false;
            if (latest === null) {
              this.confirmMissing(generation, attempt.input.id, pending.operationId);
              return false;
            }
            const baseline = this.baseline;
            if (
              baseline && this.state.phase === "conflict" && latest.id === baseline.pageId && latest.status === "active" &&
              latest.content === baseline.content && latest.version > baseline.version
            ) {
              // Only the title or other details moved on (a rename): the text
              // this draft started from is still the page's text.
              this.baseline = { ...baseline, version: latest.version };
              this.observedVersion = Math.max(this.observedVersion, latest.version);
              this.state = { phase: "idle" };
              continue;
            }
            if (this.state.phase === "conflict" && this.mergePage(latest)) {
              this.state = { phase: "idle" };
              continue;
            }
            this.observeConflictLatest(latest, pending.operationId);
          } catch { /* The local draft remains available if latest cannot load. */ }
          if (generation === this.generation) this.emit();
        }
        return false;
      }
      this.awaitingCanonical = pending;
      if (!await this.reconcile(generation, pending)) return false;
      if (this.oneSnapshot && this.source !== this.baseline.content) {
        this.dirtySince = Date.now();
        return false;
      }
    }
    return generation === this.generation;
  }

  private async reconcile(generation: number, pending: PendingPageSave): Promise<boolean> {
    const baseline = this.baseline;
    if (!baseline) return false;
    let canonical: Page | null;
    try {
      canonical = await this.options.read(baseline.pageId);
      if (canonical && canonical.id !== baseline.pageId) throw new Error("Mismatched canonical page");
    } catch {
      if (generation !== this.generation) return false;
      this.state = { phase: "retryable", pending, failure: { outcome: "transport" } };
      this.emit();
      return false;
    }
    if (generation !== this.generation) return false;
    if (canonical === null) {
      this.confirmMissing(generation, baseline.pageId, pending.operationId);
      return false;
    }
    if (canonical.status !== "active") {
      this.observeCanonical(canonical);
      this.options.onCanonical(canonical);
      return false;
    }
    this.awaitingCanonical = null;
    if (canonical.content !== pending.content || canonical.version <= pending.expectedVersion) {
      // Saved, and then changed elsewhere before it was read back.
      this.baseline = { pageId: baseline.pageId, content: pending.content, version: pending.expectedVersion + 1 };
      if (this.mergePage(canonical)) {
        this.state = { phase: "idle" };
        this.emit();
        this.options.onCanonical(canonical);
        return true;
      }
      // What was saved stays the starting point, unless this read is an old one.
      if (canonical.version <= pending.expectedVersion) this.baseline = baseline;
      this.latest = canonical;
      this.state = { phase: "conflict", pending, message: "The canonical source does not match the saved snapshot." };
      this.emit();
      return false;
    }
    this.baseline = { pageId: canonical.id, content: canonical.content, version: canonical.version };
    this.state = { phase: "idle" };
    this.validation = null;
    this.emit();
    this.options.onCanonical(canonical);
    return true;
  }

  private confirmMissing(generation: number, pageId: string, operationId: string): void {
    if (
      generation !== this.generation || this.baseline?.pageId !== pageId ||
      this.state.phase === "idle" || this.state.pending.operationId !== operationId
    ) return;
    this.observeCanonical(null);
    this.options.onMissing?.(pageId);
  }

  private schedule(): void {
    this.cancelTimer();
    if (this.readOnly || this.composing || this.running || this.validation || !this.snapshot().dirty) return;
    if (this.state.phase === "retryable") {
      this.timer = setTimeout(() => {
        this.timer = null;
        void this.retry(true);
      }, Math.max(0, this.retryAt - Date.now()));
      return;
    }
    const changedAfterRefusal = this.changedAfterRefusal();
    if (this.state.phase !== "idle" && !changedAfterRefusal) return;
    const pause = this.options.delayMs ?? 650;
    const left = (this.dirtySince ?? Date.now()) + MAX_WAIT_MS - Date.now();
    this.timer = setTimeout(() => {
      this.timer = null;
      if (changedAfterRefusal) void this.retry(true);
      else void this.start(undefined, true);
    }, Math.max(0, Math.min(pause, left)));
  }

  /** Refused text is tried again once the person has changed it. */
  private changedAfterRefusal(): boolean {
    return this.state.phase === "failed" && this.state.pending.content !== this.source;
  }

  private cancelTimer(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  private emit(): void { this.options.onChange(this.snapshot()); }
}
