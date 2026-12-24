// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { activityVisitStart, forgetPagesShown, isNewSave, LAST_LOOKED_STORAGE_PREFIX, markPageShown, markSavesShown, pageLastShown, subscribeLastLooked } from "./lastLooked";

const key = `${LAST_LOOKED_STORAGE_PREFIX}private\npage`;

describe("last looked persistence", () => {
  beforeEach(() => { localStorage.clear(); sessionStorage.clear(); });

  it("keeps a visit's starting point for the tab, until the next person", () => {
    markPageShown("private", "activity-id", 7);
    expect(activityVisitStart()).toBe(7);
    markPageShown("private", "activity-id", 9);
    expect(activityVisitStart()).toBe(7);

    forgetPagesShown();
    expect(activityVisitStart()).toBeUndefined();
  });

  it("keeps a visit's new saves for the tab, until the next person", () => {
    markSavesShown([]);
    markSavesShown(["page:2"]);
    expect(isNewSave("page:2")).toBe(true);

    forgetPagesShown();
    expect(isNewSave("page:2")).toBe(false);
  });

  it("keeps page versions independent by side", () => {
    markPageShown("private", "page-a", 4);
    markPageShown("team:one", "page-a", 2);

    expect(pageLastShown("private", "page-a")).toBe(4);
    expect(pageLastShown("team:one", "page-a")).toBe(2);
    expect(pageLastShown("private", "page-b")).toBeUndefined();
  });

  it("tells its subscribers when another tab records a visit", () => {
    const listener = vi.fn();
    const stop = subscribeLastLooked(listener);
    window.dispatchEvent(new StorageEvent("storage", { key }));
    window.dispatchEvent(new StorageEvent("storage", { key: "another-key" }));
    expect(listener).toHaveBeenCalledTimes(1);
    stop();
    window.dispatchEvent(new StorageEvent("storage", { key }));
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("never moves a page's recorded version backwards", () => {
    markPageShown("private", "page", 4);
    markPageShown("private", "page", 2);
    expect(pageLastShown("private", "page")).toBe(4);
  });

  it("keeps a higher version another tab wrote", () => {
    markPageShown("private", "page", 3);
    localStorage.setItem(key, "5");
    markPageShown("private", "page", 3);
    expect(pageLastShown("private", "page")).toBe(5);
  });

  it("remembers a page however many others are opened after it", () => {
    markPageShown("private", "page", 4);
    for (let i = 0; i < 200; i += 1) markPageShown("private", `p${i}`, i);
    expect(pageLastShown("private", "page")).toBe(4);
  });

  it("reads a corrupt value as never shown", () => {
    for (const raw of ["", "{not-json", "-1", "1.5"]) {
      localStorage.setItem(key, raw);
      expect(pageLastShown("private", "page"), raw).toBeUndefined();
      markPageShown("private", "page", 1);
      expect(pageLastShown("private", "page"), raw).toBe(1);
    }
  });

  it("does not write an invalid page version", () => {
    markPageShown("private", "page", -1);
    markPageShown("private", "page", Number.NaN);
    markPageShown("private", "", 1);
    expect(localStorage.length).toBe(0);
  });
});
