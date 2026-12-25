// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { isWebBuild } from "./runtime";
import { isTeamMemberMode } from "./team";
import "./notConnected.css";

const COMMAND = "wenlan open";
const SPLIT = "\u0000";
const NotConnectedContext = createContext(false);

/** The frame already explains a person-only read refused in this tab. */
export function usePersonReadRefused(error: unknown): boolean {
  return useContext(NotConnectedContext) && error instanceof Error && "status" in error && error.status === 422;
}

/**
 * Whether this tab of the owner's web build is known not to count as the
 * person: it was not opened from Wenlan (`wenlan open`), so the person's own
 * actions would be refused here. Asked again when the tab comes back into
 * view, since opening Wenlan elsewhere connects this browser too. Never true
 * on the desktop app, for a team member, or when the daemon did not answer.
 */
export function useNotConnected(): boolean {
  return usePersonAnswer() === false;
}

/**
 * Whether the person's own actions work in this tab: always on the desktop
 * app; in the owner's web build only once the daemon said this tab counts
 * as the person; never for a team member.
 */
export function usePersonHere(): boolean {
  const answer = usePersonAnswer();
  if (!isWebBuild()) return true;
  return !isTeamMemberMode() && answer === true;
}

/** The daemon's answer to whether this tab is the person, asked again when it comes back into view. */
/** The last real answer, kept for a page drawn again (leaving for another
 * section and coming back) and while a check goes unanswered. */
let lastPersonAnswer: boolean | null = null;

function usePersonAnswer(): boolean | null {
  const asks = isWebBuild() && !isTeamMemberMode();
  const [answer, setAnswer] = useState<boolean | null>(() => lastPersonAnswer);
  useEffect(() => {
    if (!asks) return;
    let live = true;
    const ask = () => {
      void import("./live-invoke")
        .then(({ askPersonHere }) => askPersonHere())
        .then((person) => {
          // No answer keeps the last one: a check that failed is not a no.
          if (person === null) return;
          lastPersonAnswer = person;
          if (live) setAnswer(person);
        }, () => {});
    };
    const onVisible = () => {
      if (document.visibilityState === "visible") ask();
    };
    ask();
    window.addEventListener("focus", ask);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      live = false;
      window.removeEventListener("focus", ask);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [asks]);
  return answer;
}

/** One calm line: this tab isn't connected, open Wenlan from the app. */
export function NotConnectedNote() {
  const { t } = useTranslation();
  const [before, after = ""] = t("ownerWeb.notConnected", {
    command: SPLIT,
    interpolation: { escapeValue: false },
  }).split(SPLIT);
  return (
    <p className="web-not-connected" role="status" data-testid="web-not-connected">
      {before}
      <code>{COMMAND}</code>
      {after}
    </p>
  );
}

/** The web build's frame: the note floats over the workspace when not connected. */
export function WebFrame({ children }: { readonly children: ReactNode }) {
  const notConnected = useNotConnected();
  return (
    <div
      className="w-screen min-h-screen bg-[var(--bg-secondary)]"
    >
      {notConnected && <NotConnectedNote />}
      <NotConnectedContext.Provider value={notConnected}>{children}</NotConnectedContext.Provider>
    </div>
  );
}
