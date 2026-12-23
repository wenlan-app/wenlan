// SPDX-License-Identifier: AGPL-3.0-only
import { useCallback, useSyncExternalStore } from "react";

/**
 * Experiments: screens still being tried, switched in Settings. Off until the
 * person turns one on, unless it is listed in ON_BY_DEFAULT. Only the screen is switched; what Wenlan does in the
 * background keeps running, so turning one on shows everything at once.
 * The choice is this app's, kept in this window's storage.
 */
export type Experiment = "things" | "new-sidebar";

const KEY_PREFIX = "wenlan-experiment-";
/** Screens already on for everyone; the person can still turn one off. */
const ON_BY_DEFAULT: readonly Experiment[] = ["new-sidebar"];
const CHANGED = "wenlan-experiment-changed";

function read(name: Experiment): boolean {
  try {
    const kept = window.localStorage.getItem(KEY_PREFIX + name);
    return kept === null ? ON_BY_DEFAULT.includes(name) : kept === "on";
  } catch {
    return ON_BY_DEFAULT.includes(name);
  }
}

// The new sidebar reshapes the whole window, so a running app keeps the value
// it loaded with: a change, here or in another tab, shows after a reload and
// never pulls an open editor out from under someone typing.
let loadedNewSidebar: boolean | undefined;

/** Tests start each case as a fresh load. */
export function forgetLoadedExperiments(): void {
  loadedNewSidebar = undefined;
}

export function setExperiment(name: Experiment, on: boolean): void {
  try {
    if (on === ON_BY_DEFAULT.includes(name)) window.localStorage.removeItem(KEY_PREFIX + name);
    else window.localStorage.setItem(KEY_PREFIX + name, on ? "on" : "off");
  } catch {
    // Storage refused: the switch keeps its old value.
  }
  window.dispatchEvent(new Event(CHANGED));
}

function subscribe(onChange: () => void): () => void {
  window.addEventListener(CHANGED, onChange);
  window.addEventListener("storage", onChange);
  return () => {
    window.removeEventListener(CHANGED, onChange);
    window.removeEventListener("storage", onChange);
  };
}

function shown(name: Experiment): boolean {
  if (name !== "new-sidebar") return read(name);
  loadedNewSidebar ??= read(name);
  return loadedNewSidebar;
}

/** Whether an experiment is on in this running app, for code outside React; the new sidebar as it loaded. */
export function experimentShown(name: Experiment): boolean {
  return shown(name);
}

/** Whether an experiment is on in this running app, and a way to switch it. */
export function useExperiment(name: Experiment): [boolean, (on: boolean) => void] {
  const on = useSyncExternalStore(subscribe, () => shown(name), () => false);
  const set = useCallback((next: boolean) => setExperiment(name, next), [name]);
  return [on, set];
}

/** The stored choice, which Settings shows; it can be ahead of what is shown until a reload. */
export function useExperimentChoice(name: Experiment): [boolean, (on: boolean) => void] {
  const on = useSyncExternalStore(subscribe, () => read(name), () => false);
  const set = useCallback((next: boolean) => setExperiment(name, next), [name]);
  return [on, set];
}
