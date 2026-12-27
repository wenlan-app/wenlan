import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

describe("Spaces overview responsive contract", () => {
  it("uses the final inventory cascade for compact row geometry without collapsing rename", () => {
    const component = readFileSync(resolve("app/ui/components/memory/spaces/SpacesOverview.tsx"), "utf8");
    const baseImport = component.indexOf('import "./spaces.css"');
    const inventoryImport = component.indexOf('import "./spacesInventory.css"');
    const inventoryCss = readFileSync(resolve("app/ui/components/memory/spaces/spacesInventory.css"), "utf8");

    expect(baseImport).toBeGreaterThanOrEqual(0);
    expect(inventoryImport).toBeGreaterThan(baseImport);
    expect(inventoryCss).toMatch(
      /\.spaces-overview \.spaces-row:not\(\.spaces-row-suggested\):not\(\.spaces-row-edit\)\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\) 36px;/s,
    );
    expect(inventoryCss).toMatch(
      /@media \(pointer:\s*coarse\),\s*\(hover:\s*none\)[\s\S]*?\.spaces-overview \.spaces-row:not\(\.spaces-row-suggested\):not\(\.spaces-row-edit\)\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\) 44px;/s,
    );
    expect(inventoryCss).toMatch(
      /@media \(pointer:\s*coarse\),\s*\(hover:\s*none\)[\s\S]*?\.spaces-overview \.spaces-row:not\(\.spaces-row-suggested\) \.spaces-menu-trigger\s*\{[^}]*width:\s*44px;[^}]*height:\s*44px;/s,
    );
    expect(inventoryCss).toMatch(
      /\.spaces-overview \.spaces-row-edit\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)/s,
    );
    expect(inventoryCss).toMatch(
      /\.spaces-row-edit\s*>\s*\.spaces-editor\s*\{[^}]*grid-column:\s*1 \/ -1;[^}]*width:\s*100%/s,
    );
  });
});
