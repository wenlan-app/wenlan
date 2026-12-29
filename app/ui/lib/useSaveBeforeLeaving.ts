// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect } from "react";

/** Typing saves after a short pause, so a tab closed or reloaded within that
 *  pause would lose the last words. This saves them at once when the tab is
 *  left or put away, and still has the browser ask first while they are
 *  unsaved. A phone never asks, it only hides the tab. */
export function useSaveBeforeLeaving(unsaved: () => boolean, save: () => unknown): void {
  useEffect(() => {
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      if (!unsaved()) return;
      event.preventDefault();
      event.returnValue = "";
      void save();
    };
    const onHidden = () => {
      if (document.visibilityState === "hidden" && unsaved()) void save();
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    document.addEventListener("visibilitychange", onHidden);
    return () => {
      window.removeEventListener("beforeunload", onBeforeUnload);
      document.removeEventListener("visibilitychange", onHidden);
    };
  }, [unsaved, save]);
}
