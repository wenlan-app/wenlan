// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect } from "react";
import { useExperiment } from "../../../lib/experiments";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { useDaemonStartupPhase } from "../../../lib/daemonStartup";
import { isWebBuild } from "../../../web/runtime";
import { useGettingStartedState } from "../../onboarding/useGettingStartedState";
import { useScope, type ScopeState } from "../team/scope";
import { isTeamMemberMode } from "../../../web/team";
import { useLibraryInventory } from "./useLibraryInventory";
import { useHomeLook } from "./HomeLook";

export type HomeRetiredInputs = {
  readonly team: boolean;
  readonly example: boolean;
  readonly empty: boolean;
  /** Fewer pages than an established library: home still helps it start. */
  readonly newLibrary: boolean;
  /** The getting-started card is open (not collapsed to its line). */
  readonly gettingStartedOpen: boolean;
  /** "What you're working on" is on. */
  readonly thingsOn: boolean;
  /** An AI tool drew home a view of its own (UX-LOOK-10). */
  readonly homeLook: boolean;
};

/**
 * Home has a job only while there is something no other screen does: a
 * library still getting started (fewer than ten pages, or the card open), a team's side (what waits on you there), the example wiki, the
 * "What you're working on" experiment, or a view an AI tool drew for home.
 * Otherwise there is no home (UX-HOME-8): the app opens where you left off.
 */
export function homeRetired(inputs: HomeRetiredInputs): boolean {
  return !inputs.team && !inputs.example && !inputs.empty && !inputs.newLibrary && !inputs.gettingStartedOpen
    && !inputs.thingsOn && !inputs.homeLook;
}

const LAST_ANSWER_KEY = "wenlan-home-retired";

function lastAnswer(): boolean | undefined {
  try {
    const raw = window.localStorage.getItem(LAST_ANSWER_KEY);
    return raw === "1" ? true : raw === "0" ? false : undefined;
  } catch {
    return undefined;
  }
}

function rememberAnswer(answer: boolean): void {
  try {
    window.localStorage.setItem(LAST_ANSWER_KEY, answer ? "1" : "0");
  } catch {
    // Without storage the next start waits for the library, as the first did.
  }
}

/**
 * `undefined` until every input has loaded, so nothing jumps on the way.
 * Until then the last start's answer stands in, so a library that had no home
 * yesterday does not show it for the seconds a big library takes to list.
 */
export function useHomeRetired(shown?: ScopeState): boolean | undefined {
  // `shown` is the side on screen, for a caller above the scope provider.
  const provided = useScope();
  // A team member's browser holds only the team's Spaces: its home says who
  // changed what there, so it stays.
  const team = !!(shown ?? provided).team || isTeamMemberMode();
  const example = useExampleWikiActive();
  const { pages, ready, empty, failed: pagesFailed } = useLibraryInventory();
  const checklist = useGettingStartedState();
  const [things] = useExperiment("things");
  const phase = useDaemonStartupPhase();
  const daemonReady = phase === "ready";
  const gettingStartedOpen = !team && !isWebBuild() && checklist.visible && !checklist.dismissed;
  const homeLook = useHomeLook({
    supported: !isWebBuild() && !team && !example && !gettingStartedOpen && daemonReady,
    pages,
  });
  // A service that could not start, or a read home waits on that failed,
  // keeps home: it says what went wrong there, and nothing stays blank.
  const failed = phase === "failed" || pagesFailed || checklist.failed;
  const decided = team || example || failed ? false
    : !daemonReady || !ready || !checklist.loaded || !homeLook.settled ? undefined
    : homeRetired({ team, example, empty, newLibrary: checklist.newLibrary, gettingStartedOpen, thingsOn: things, homeLook: homeLook.hasLook });
  // The team side, the example wiki and a failure are not the library's answer.
  const ownAnswer = !team && !example && !failed ? decided : undefined;
  useEffect(() => { if (ownAnswer !== undefined) rememberAnswer(ownAnswer); }, [ownAnswer]);
  if (decided !== undefined) return decided;
  // The last start's answer stands in, but leaves home only once the service
  // is up: before that it may yet fail, and home is where that is said.
  return standInAnswer(lastAnswer(), daemonReady);
}

/** What the last start's answer says before this start's is known. */
export function standInAnswer(last: boolean | undefined, daemonReady: boolean): boolean | undefined {
  if (last === false) return false;
  return last === true && daemonReady ? true : undefined;
}
