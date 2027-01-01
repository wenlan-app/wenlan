// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from "vitest";
import { i18n } from "../../../i18n";
import { fixSourceUndoProblem } from "./fixSource";

it("ux_who_19_an_undo_after_a_stop_says_to_check_other_pages_too", () => {
  const left = (why: string) => [{ kind: "memory", id: "m", title: "Atlas ships Monday.", why } as const];
  const more = "so check pages that use it too";
  expect(fixSourceUndoProblem(left("stopped"), i18n.t, "en")).toContain(more);
  expect(fixSourceUndoProblem(left("changed_since"), i18n.t, "en")).not.toContain(more);
});
