// @vitest-environment node
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
    // A relative --dest from outside any checkout: the walk must reach Repos.
    const posixHome = home.replace(/\\/g, "/");
    const dest = join(home, "Repos", "copies");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", "Repos/copies"], { cwd: home, env: { ...process.env, HOME: posixHome }, encoding: "utf8", timeout: 20_000 });
    expect(run.status).not.toBe(0);
    expect(run.stderr).toMatch(/is inside the Git folder \S*Repos;/);
    expect(existsSync(dest)).toBe(false);
  });

  it.skipIf(spawnSync("rsync", ["--version"]).error !== undefined)("moves a source's indexed file ids to the copy's path and leaves the real database alone", () => {
    const home = mkdtempSync(join(tmpdir(), "real-copy-"));
    homes.push(home);
    const posixHome = home.replace(/\\/g, "/");
    const dataDirs = [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")];
    for (const dir of dataDirs) mkdirSync(join(dir, "memorydb"), { recursive: true });
    mkdirSync(join(home, ".wenlan/specs"), { recursive: true });
    const oldPath = `${posixHome}/.wenlan/specs/plan.md`;
    writeFileSync(oldPath, "# Plan\n");
    const id = `directory-plan::${oldPath}`;
    for (const dir of dataDirs) {
      writeFileSync(join(dir, "config.json"), JSON.stringify({ sources: [{ id: "directory-plan", source_type: "directory", path: oldPath }] }));
      const make = spawnSync("python3", ["-c", [
        "import sqlite3,sys",
        "c=sqlite3.connect(sys.argv[1])",
        "c.execute('create table memories (id text, source text, source_id text)')",
        "c.executemany('insert into memories values (?,?,?)',[('a','memory',sys.argv[2]),('b','memory',sys.argv[2]+'::1'),('c','memory','directory-planet::'+sys.argv[3]),('d','memory','other::/x/y.md')])",
        "c.commit()",
      ].join("\n"), join(dir, "memorydb/origin_memory.db"), id, oldPath], { encoding: "utf8" });
      expect(make.status).toBe(0);
    }
    const dest = join(home, "copies");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest], { cwd: home, env: { ...process.env, HOME: posixHome, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    expect(run.status, run.stderr).toBe(0);
    const copy = join(dest, readdirSync(dest)[0]);
    const newPath = JSON.parse(readFileSync(join(copy, "data/config.json"), "utf8")).sources[0].path as string;
    expect(newPath).toContain(copy);
    const read = (db: string) => JSON.parse(spawnSync("python3", ["-c",
      "import sqlite3,sys,json;print(json.dumps([r[0] for r in sqlite3.connect(sys.argv[1]).execute('select source_id from memories order by id')]))", db], { encoding: "utf8" }).stdout) as string[];
    expect(read(join(copy, "data/memorydb/origin_memory.db"))).toEqual([
      `directory-plan::${newPath}`, `directory-plan::${newPath}::1`, `directory-planet::${oldPath}`, "other::/x/y.md",
    ]);
    for (const dir of dataDirs) expect(read(join(dir, "memorydb/origin_memory.db"))[0]).toBe(id);
  });

  it.skipIf(spawnSync("rsync", ["--version"]).error !== undefined)("says loudly when the database refuses the indexed file id rewrite", () => {
    const home = mkdtempSync(join(tmpdir(), "real-copy-"));
    homes.push(home);
    const posixHome = home.replace(/\\/g, "/");
    const dataDirs = [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")];
    for (const dir of dataDirs) mkdirSync(join(dir, "memorydb"), { recursive: true });
    mkdirSync(join(home, ".wenlan/specs"), { recursive: true });
    const oldPath = `${posixHome}/.wenlan/specs/plan.md`;
    writeFileSync(oldPath, "# Plan\n");
    for (const dir of dataDirs) {
      writeFileSync(join(dir, "config.json"), JSON.stringify({ sources: [{ id: "directory-plan", source_type: "directory", path: oldPath }] }));
      // Stock sqlite3 cannot build the real vector index, so a trigger stands
      // in for the way it refuses to update a row of the memories table.
      const make = spawnSync("python3", ["-c", [
        "import sqlite3,sys",
        "c=sqlite3.connect(sys.argv[1])",
        "c.execute('create table memories (id text, source text, source_id text)')",
        "c.execute(\"create trigger no_update before update on memories begin select raise(abort, 'vector index refused the update'); end\")",
        "c.execute('insert into memories values (?,?,?)',('a','memory',sys.argv[2]))",
        "c.commit()",
      ].join("\n"), join(dir, "memorydb/origin_memory.db"), `directory-plan::${oldPath}`], { encoding: "utf8" });
      expect(make.status).toBe(0);
    }
    const dest = join(home, "copies");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest], { cwd: home, env: { ...process.env, HOME: posixHome, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    expect(run.status, run.stderr).toBe(0);
    expect(`${run.stdout}${run.stderr}`).toMatch(/indexed file ids NOT rewritten.*vector index refused the update/);
  });
});
