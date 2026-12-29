// SPDX-License-Identifier: AGPL-3.0-only
import { renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useSaveBeforeLeaving } from "./useSaveBeforeLeaving";

afterEach(() => vi.restoreAllMocks());

it("saves unsaved words at once when the tab closes or is put away, and asks before closing", () => {
  let unsaved = false;
  const save = vi.fn();
  const { unmount } = renderHook(() => useSaveBeforeLeaving(() => unsaved, save));
  const close = () => {
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  };
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  const change = () => document.dispatchEvent(new Event("visibilitychange"));

  expect(close()).toBe(false);
  change();
  expect(save).not.toHaveBeenCalled();

  unsaved = true;
  expect(close()).toBe(true);
  expect(save).toHaveBeenCalledTimes(1);
  change();
  expect(save).toHaveBeenCalledTimes(2);
  visibility.mockReturnValue("visible");
  change();
  expect(save).toHaveBeenCalledTimes(2);

  unmount();
  expect(close()).toBe(false);
});
