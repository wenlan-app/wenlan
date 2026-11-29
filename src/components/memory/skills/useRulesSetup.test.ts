import { describe, expect, it } from "vitest";
import { QueryClient } from "@tanstack/react-query";
import { refreshRulesSetup } from "./useRulesSetup";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./FindSkillsView";

describe("refreshRulesSetup", () => {
  it("UX-SKILL-12: adopting, restoring or reviewing skills refreshes the held list and the tools' own skills", async () => {
    const client = new QueryClient();
    client.setQueryData(HELD_SKILLS_KEY, []);
    client.setQueryData(LOCAL_SKILLS_KEY, []);
    await refreshRulesSetup(client);
    expect(client.getQueryState(HELD_SKILLS_KEY)?.isInvalidated).toBe(true);
    expect(client.getQueryState(LOCAL_SKILLS_KEY)?.isInvalidated).toBe(true);
  });
});
