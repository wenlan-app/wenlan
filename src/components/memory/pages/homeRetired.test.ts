// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { homeRetired, type HomeRetiredInputs } from "./homeRetired";

const own: HomeRetiredInputs = {
  team: false, example: false, empty: false, newLibrary: false,
  gettingStartedOpen: false, thingsOn: false, homeLook: false,
};

describe("homeRetired", () => {
  it("UX-HOME-8 an established library of your own has no home", () => {
    expect(homeRetired(own)).toBe(true);
  });

  it.each([
    ["a team's side", { team: true }],
    ["the example wiki", { example: true }],
    ["an empty library", { empty: true }],
    ["a library with fewer than ten pages", { newLibrary: true }],
    ["an open getting-started card", { gettingStartedOpen: true }],
    ["the What you're working on experiment", { thingsOn: true }],
    ["a view an AI tool drew for home", { homeLook: true }],
  ])("UX-HOME-8 keeps home for %s", (_name, change) => {
    expect(homeRetired({ ...own, ...change })).toBe(false);
  });
});
