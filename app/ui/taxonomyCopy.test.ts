// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { resources } from "./i18n/resources";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

function read(path: string): string {
  return readFileSync(resolve(root, path), "utf8");
}

describe("taxonomy and product copy", () => {
  it("advertises canonical Wenlan v0.9 memory types without legacy goal", () => {
    const tauri = read("app/ui/lib/tauri.ts");

    expect(tauri).toContain(
      "export type MemoryType = 'identity' | 'preference' | 'decision' | 'lesson' | 'gotcha' | 'fact';",
    );
    expect(tauri).toContain("{ type: 'lesson', label: 'Lesson'");
    expect(tauri).toContain("{ type: 'gotcha', label: 'Gotcha'");
    expect(tauri).not.toContain("{ type: 'goal', label: 'Goal'");
  });

  it("keeps legacy goal compatibility only outside advertised facets", () => {
    const tauri = read("app/ui/lib/tauri.ts");

    expect(tauri).toContain("goal: \"bg-emerald-500/20");
    expect(tauri).toContain("goal: \"protected\"");
  });

  it("does not advertise goal in import or agent-trust copy", () => {
    const importView = read("app/ui/components/memory/importCopy.ts");
    const agents = read("app/ui/lib/agents.ts");

    expect(importView).toContain(
      "TYPE must be exactly one of: identity, preference, decision, lesson, gotcha, fact",
    );
    expect(importView).not.toContain(
      "TYPE must be exactly one of: identity, preference, decision, fact, goal",
    );
    expect(importView).not.toContain("[goal]");
    expect(agents).not.toMatch(/\bgoals?\b/i);
  });

  it("keeps user-facing page copy out of legacy concept wording", () => {
    const productOwnedFiles = [
      "app/ui/components/onboarding/FirstPageModal.tsx",
      "app/ui/components/onboarding/GhostPagesRow.tsx",
      "app/ui/components/intelligence/IntelligenceSetup.tsx",
      "app/ui/components/memory/ActivityFeed.tsx",
      "app/ui/components/memory/PageDetail.tsx",
      "app/ui/components/memory/SpaceDetail.tsx",
      "app/ui/components/memory/sources/SourcesSection.tsx",
    ];

    for (const file of productOwnedFiles) {
      const content = read(file).replaceAll("#concept:", "#legacy-page-anchor:");
      expect(content, file).not.toMatch(/\b[Cc]oncepts?\b/);
      expect(content, file).not.toMatch(/\bconcept files\b/i);
      expect(content, file).not.toMatch(/\bOpen concept\b/i);
      expect(content, file).not.toMatch(/\bEdit concept\b/i);
      expect(content, file).not.toMatch(/\bDelete this concept\b/i);
    }
  });

  it("uses space language in product-owned UI while preserving domain wire fields", () => {
    const productOwnedFiles = [
      "app/ui/components/memory/MemoryDetail.tsx",
      "app/ui/components/memory/PageDetail.tsx",
      "app/ui/components/memory/MemoryCard.tsx",
      "app/ui/components/memory/MemorySearchResult.tsx",
    ];

    for (const file of productOwnedFiles) {
      const content = read(file);
      expect(content, file).not.toMatch(/\bDomain\b/);
      expect(content, file).not.toMatch(/\bdomain tag\b/i);
    }

    const tauri = read("app/ui/lib/tauri.ts");
    expect(tauri).toContain("domain?: string");
    expect(tauri).toContain("type DomainCompat");
  });

  it("keeps remaining graph surfaces on page/theme copy while preserving legacy keys", () => {
    const legacyWireKey = "con" + "cept";
    const legacyLabel = "Con" + "cept";

    const atlas = read("app/ui/components/memory/AtlasView.tsx");
    expect(atlas).not.toContain(
      `{ label: "${legacyLabel}", key: "${legacyWireKey}" }`,
    );
    // The former inline legend lived in the localized entity filter, which is
    // no longer in the Display menu; its labels stay localized.
    expect(read("app/ui/components/memory/AtlasTypeFilters.tsx")).toContain("atlas.entityType.${type}");
    expect(resources.en.translation.atlas.entityType.concept).toBe("Concept");
    expect(resources["zh-Hant"].translation.atlas.entityType.concept).toBe("概念");
    expect(resources["zh-Hans"].translation.atlas.entityType.concept).toBe("概念");
    // The wire key itself lives in the palette map, not the legend.
    expect(read("app/ui/lib/graph/palette.ts")).toContain(legacyWireKey + ":");
  });
});
