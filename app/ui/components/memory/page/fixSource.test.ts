// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from "vitest";
import { i18n } from "../../../i18n";
import { fixSourceUndoProblem } from "./fixSource";

it("ux_who_19_an_undo_after_a_stop_says_the_list_may_not_be_all", () => {
  const left = [{ kind: "memory", id: "m", title: "Atlas ships Monday.", why: "stopped" } as const];
  const said = (items: typeof left | [], more: boolean) => fixSourceUndoProblem({ left: items, left_may_be_incomplete: more }, i18n.t, "en");
  expect(said(left, true)).toMatch(/Atlas ships Monday.*this may not be all/);
  expect(said(left, false)).not.toContain("may not be all");
  expect(said([], true)).toContain("something else may have changed too");
  expect(said([], false)).toBeNull();
});
