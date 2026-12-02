import { describe, expect, it } from "vitest";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { dropAnswered, refreshRulesSetup } from "./useRulesSetup";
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

describe("dropAnswered", () => {
  it("UX-SKILL-42: an answer given while the list's first read is on its way leaves that read running, so the list never waits forever", async () => {
    const client = new QueryClient();
    let answer!: (list: { items: never[]; review_tools: Record<string, never> }) => void;
    const observer = new QueryObserver(client, {
      queryKey: ["rules-setup-review"],
      queryFn: () => new Promise((resolve) => { answer = resolve; }),
    });
    const unsubscribe = observer.subscribe(() => {});
    await Promise.resolve();
    expect(client.getQueryState(["rules-setup-review"])?.fetchStatus).toBe("fetching");
    await dropAnswered(client, () => true);
    // Not cancelled: still fetching, then answered.
    expect(client.getQueryState(["rules-setup-review"])?.fetchStatus).toBe("fetching");
    answer({ items: [], review_tools: {} });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(client.getQueryState(["rules-setup-review"])?.status).toBe("success");
    unsubscribe();
  });

  it("UX-SKILL-42: with a list on screen it cancels the old refetch and takes the answered row off at once", async () => {
    const client = new QueryClient();
    client.setQueryData(["rules-setup-review"], { items: [{ id: "a" }, { id: "b" }], review_tools: {} });
    await dropAnswered(client, (item) => item.id === "a");
    expect(client.getQueryData<{ items: { id: string }[] }>(["rules-setup-review"])?.items.map((item) => item.id)).toEqual(["b"]);
  });
});
