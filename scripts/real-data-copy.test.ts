// @vitest-environment node
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { afterEach, describe, expect, it } from "vitest";
import { resolveTestBash } from "./lib/test-bash";

const TEST_BASH = resolveTestBash();
const SCRIPT = resolve(__dirname, "real-data-copy.sh");
const homes: string[] = [];
afterEach(() => { for (const h of homes.splice(0)) rmSync(h, { recursive: true, force: true }); });

describe("real-data-copy.sh", () => {
  it("refuses a destination inside a Git folder, even one whose .git is empty, and writes nothing", () => {
    const home = mkdtempSync(join(tmpdir(), "real-copy-"));
    homes.push(home);
    mkdirSync(join(home, ".local/share/wenlan"), { recursive: true });
    mkdirSync(join(home, "Library/Application Support/wenlan"), { recursive: true });
    mkdirSync(join(home, "Repos/.git"), { recursive: true });
    const dest = join(home, "Repos/copies");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest], { env: { ...process.env, HOME: home }, encoding: "utf8" });
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("is inside the Git folder");
    expect(existsSync(dest)).toBe(false);
  });
});
