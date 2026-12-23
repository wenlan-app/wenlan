// @vitest-environment node
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, resolve, sep } from "node:path";
import { spawnSync } from "node:child_process";
import { afterEach, describe, expect, it } from "vitest";
import { resolveTestBash } from "./lib/test-bash";

const TEST_BASH = resolveTestBash();
const SCRIPT = resolve(__dirname, "real-data-copy.sh");
const DAEMON = resolve(__dirname, "real-data-daemon.sh");
const homes: string[] = [];
afterEach(() => { for (const h of homes.splice(0)) rmSync(h, { recursive: true, force: true }); });

// A fake home with an empty data folder, a folder beside it, and one run of the script.
function fixture() {
  const home = mkdtempSync(join(tmpdir(), "real-copy-"));
  const outside = mkdtempSync(join(tmpdir(), "real-copy-outside-"));
  homes.push(home, outside);
  const dataDirs = [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")];
  for (const dir of dataDirs) mkdirSync(dir, { recursive: true });
  const make = () => {
    const dest = join(home, "copies");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    return { ...run, copy: () => join(dest, readdirSync(dest)[0]) };
  };
  return { home, outside, dataDirs, make };
}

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

  // Windows needs a privilege to make links, and the script runs on the person's Mac or Linux.
  it.skipIf(process.platform === "win32" || spawnSync("rsync", ["--version"]).error !== undefined)("leaves no link that reaches outside the copy: a real copy, or nothing", () => {
    const home = mkdtempSync(join(tmpdir(), "real-copy-"));
    const outside = mkdtempSync(join(tmpdir(), "real-copy-outside-"));
    homes.push(home, outside);
    const dataDirs = [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")];
    for (const dir of dataDirs) mkdirSync(dir, { recursive: true });
    mkdirSync(join(home, "Library/Keychains"));
    const skills = join(home, ".agents/skills");
    mkdirSync(join(skills, "own"), { recursive: true });
    mkdirSync(join(outside, "folder"));
    writeFileSync(join(outside, "folder/SKILL.md"), "# Real skill\n");
    writeFileSync(join(outside, "notes.md"), "real notes\n");
    symlinkSync(join(outside, "notes.md"), join(outside, "folder/ref.md")); // a link inside a linked folder
    symlinkSync(join(outside, "folder"), join(skills, "folder"));
    symlinkSync(relative(skills, join(outside, "notes.md")), join(skills, "file.md")); // relative, as dotfile managers write them
    symlinkSync(join(outside, "gone"), join(skills, "broken"));
    symlinkSync(join(skills, "own"), join(skills, "inside"));
    // Relative links the data folder reaches: one inside it, and ~/.wenlan/pages.
    for (const dir of dataDirs) symlinkSync(relative(dir, join(outside, "notes.md")), join(dir, "note.md"));
    mkdirSync(join(outside, "pages"));
    writeFileSync(join(outside, "pages/page.md"), "# Page\n");
    mkdirSync(join(home, ".wenlan"));
    symlinkSync(relative(join(home, ".wenlan"), join(outside, "pages")), join(home, ".wenlan/pages"));
    for (const asked of [false, true]) {
    const dest = join(home, asked ? "with" : "without");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest, ...(asked ? ["--with-tool-logins"] : [])], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    expect(run.status, run.stderr).toBe(0);
    const copy = realpathSync(join(dest, readdirSync(dest)[0]));
    const copied = join(copy, "ai-tools/home/.agents/skills");
    expect(lstatSync(join(copied, "folder")).isDirectory()).toBe(true);
    expect(readFileSync(join(copied, "folder/SKILL.md"), "utf8")).toBe("# Real skill\n");
    for (const file of ["file.md", "folder/ref.md"]) {
      expect(lstatSync(join(copied, file)).isFile()).toBe(true);
      expect(readFileSync(join(copied, file), "utf8")).toBe("real notes\n");
    }
    expect(readdirSync(copied).sort()).toEqual(["file.md", "folder", "inside", "own"]);
    expect(lstatSync(join(copied, "inside")).isSymbolicLink()).toBe(true);
    expect(realpathSync(join(copied, "inside"))).toBe(join(copied, "own"));
    for (const [file, text] of [["data/note.md", "real notes\n"], ["data/pages/page.md", "# Page\n"]]) {
      expect(readFileSync(join(copy, file), "utf8")).toBe(text);
      expect(realpathSync(join(copy, file))).toBe(join(copy, file));
    }
    // The only link that may still lead out is the keychain one --with-tool-logins makes on macOS.
    const links = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
      e.isSymbolicLink() ? [join(dir, e.name)] : e.isDirectory() ? links(join(dir, e.name)) : []);
    expect(links(copy).filter((link) => !realpathSync(link).startsWith(copy + sep)))
      .toEqual(asked && process.platform === "darwin" ? [join(copy, "ai-tools/home/Library/Keychains")] : []);
    const summary = readFileSync(join(copy, "copy-summary.txt"), "utf8");
    for (const said of [summary, run.stdout]) {
      expect(said.includes("\nNOT sealed: links to the real keychain for logins\n")).toBe(asked && process.platform === "darwin");
    }
    expect(summary).toMatch(/links replaced by a real copy: 5\n {2}\.agents\/skills\/file\.md -> .*\n {2}\.agents\/skills\/folder -> .*\n {2}\.wenlan\/pages -> .*\n {2}data\/note\.md -> .*\n {2}data\/pages -> /);
    expect(summary).toMatch(/removed \(missing, unreadable or looping\): 1\n {2}\.agents\/skills\/broken -> /);
    }
  }, 60_000);

  it.skipIf(process.platform === "win32" || spawnSync("rsync", ["--version"]).error !== undefined)("brings no .git with a linked folder, and logins only with --with-tool-logins", () => {
    const home = mkdtempSync(join(tmpdir(), "real-copy-"));
    const outside = mkdtempSync(join(tmpdir(), "real-copy-outside-"));
    homes.push(home, outside);
    for (const dir of [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")]) mkdirSync(dir, { recursive: true });
    const skills = join(home, ".agents/skills");
    mkdirSync(skills, { recursive: true });
    const folder = join(outside, "folder");
    const files = ["auth.json", ".env", ".env.local", "credentials", "sub/.credentials.json"];
    const logins = [...files, "Keychains"];
    const plain = ["SKILL.md", "environment.md"];
    mkdirSync(join(folder, ".git"), { recursive: true });
    mkdirSync(join(folder, "sub"));
    mkdirSync(join(folder, "Keychains"));
    for (const file of [...files, ...plain, ".git/config", "sub/.git"]) writeFileSync(join(folder, file), "x\n");
    symlinkSync(folder, join(skills, "folder"));
    symlinkSync(join(folder, "auth.json"), join(skills, "login.txt")); // a link straight to a login
    mkdirSync(join(outside, "credentials"));
    writeFileSync(join(outside, "credentials/token"), "x\n");
    symlinkSync(join(outside, "credentials/token"), join(skills, "token.txt")); // into a secret folder
    symlinkSync(join(folder, ".git/config"), join(skills, "repo.txt")); // into .git
    for (const asked of [false, true]) {
      const dest = join(home, asked ? "with" : "without");
      const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest, ...(asked ? ["--with-tool-logins"] : [])], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
      expect(run.status, run.stderr).toBe(0);
      const copy = join(dest, readdirSync(dest)[0]);
      const brought = readdirSync(join(copy, "ai-tools/home/.agents/skills"), { recursive: true }).map(String).sort();
      const expected = ["folder", "folder/sub", ...plain.map((f) => `folder/${f}`), ...(asked ? [...logins.map((f) => `folder/${f}`), "login.txt", "token.txt"] : [])];
      expect(brought).toEqual(expected.sort());
      const summary = readFileSync(join(copy, "copy-summary.txt"), "utf8");
      const leftOut = ["folder/.git", "folder/sub/.git", "repo.txt", ...(asked ? [] : [...logins.map((f) => `folder/${f}`), "login.txt", "token.txt"])];
      for (const path of leftOut) expect(summary).toContain(`\n  .agents/skills/${path} -> `);
      expect(summary).toContain(`left out of what was copied in (.git, logins, secrets): ${leftOut.length}\n`);
    }
  }, 60_000);

  it.skipIf(process.platform === "win32" || spawnSync("rsync", ["--version"]).error !== undefined)("writes nothing through a linked folder while it makes the copy", () => {
    const home = mkdtempSync(join(tmpdir(), "real-copy-"));
    const outside = mkdtempSync(join(tmpdir(), "real-copy-outside-"));
    homes.push(home, outside);
    for (const dir of ["db/fastembed_cache", "pages", "muse"]) mkdirSync(join(outside, dir), { recursive: true });
    for (const file of ["db/origin_memory.db", "db/origin_memory.backup", "db/fastembed_cache/model", "muse/auth.json"]) writeFileSync(join(outside, file), "x\n");
    for (const dir of [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")]) {
      mkdirSync(dir, { recursive: true });
      symlinkSync(join(outside, "db"), join(dir, "memorydb"));
      symlinkSync(join(outside, "pages"), join(dir, "pages"));
    }
    mkdirSync(join(home, ".wenlan/pages"), { recursive: true });
    writeFileSync(join(home, ".wenlan/pages/page.md"), "# Page\n");
    mkdirSync(join(home, ".config"));
    symlinkSync(join(outside, "muse"), join(home, ".config/muse"));
    const before = readdirSync(outside, { recursive: true }).map(String).sort();
    const dest = join(home, "copies");
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest, "--with-tool-logins"], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    expect(readdirSync(outside, { recursive: true }).map(String).sort()).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    const copy = join(dest, readdirSync(dest)[0]);
    for (const dir of ["data/memorydb", "data/pages", "ai-tools/home/.config/muse"]) expect(lstatSync(join(copy, dir)).isDirectory()).toBe(true);
    expect(readdirSync(join(copy, "data/memorydb"), { recursive: true }).map(String).sort()).toEqual(["fastembed_cache", "fastembed_cache/model", "origin_memory.db"]);
    expect(existsSync(join(copy, "ai-tools/home/.config/muse/auth.json"))).toBe(true);
  }, 60_000);

  it.skipIf(process.platform === "win32" || spawnSync("rsync", ["--version"]).error !== undefined)("writes nothing outside when the data folder links pages to ..", () => {
    const { home, outside, dataDirs, make } = fixture();
    for (const dir of dataDirs) symlinkSync("..", join(dir, "pages"));
    writeFileSync(join(outside, "log"), "kept\n");
    mkdirSync(join(home, ".wenlan/pages"), { recursive: true });
    symlinkSync(join(outside, "log"), join(home, ".wenlan/pages/copy-summary.txt"));
    const run = make();
    expect(readFileSync(join(outside, "log"), "utf8")).toBe("kept\n");
    expect(run.status, run.stderr).toBe(0);
    expect(lstatSync(join(run.copy(), "copy-summary.txt")).isFile()).toBe(true);
    expect(existsSync(join(run.copy(), ".sealed"))).toBe(true);
  }, 60_000);

  it.skipIf(process.platform === "win32" || spawnSync("rsync", ["--version"]).error !== undefined)("filters a managed file that is a link like any other link", () => {
    const { home, outside, dataDirs, make } = fixture();
    mkdirSync(join(outside, "credentials"));
    writeFileSync(join(outside, "credentials/token"), "x\n");
    writeFileSync(join(outside, "rules.md"), "# Rules\n");
    mkdirSync(join(home, ".claude"));
    symlinkSync(join(outside, "credentials/token"), join(home, ".claude/login.md"));
    symlinkSync(join(outside, "rules.md"), join(home, ".claude/extra.md"));
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "rulesync"));
      writeFileSync(join(dir, "rulesync/personal.json"), JSON.stringify({ files: [".claude/login.md", ".claude/extra.md"] }));
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    const claude = join(run.copy(), "ai-tools/home/.claude");
    expect(readdirSync(claude)).toEqual(["extra.md"]);
    expect(lstatSync(join(claude, "extra.md")).isFile()).toBe(true);
    expect(readFileSync(join(claude, "extra.md"), "utf8")).toBe("# Rules\n");
    expect(readFileSync(join(run.copy(), "copy-summary.txt"), "utf8")).toContain("\n  .claude/login.md -> ");
  }, 60_000);

  it.skipIf(process.platform === "win32" || spawnSync("rsync", ["--version"]).error !== undefined)("reads .. after a linked folder as the disk does", () => {
    const { home, outside, make } = fixture();
    const skills = join(home, ".agents/skills");
    mkdirSync(skills, { recursive: true });
    mkdirSync(join(outside, "folder"));
    writeFileSync(join(outside, "notes"), "right\n");
    writeFileSync(join(skills, "notes"), "wrong\n");
    symlinkSync(join(outside, "folder"), join(skills, "a-hop"));
    symlinkSync("a-hop/../notes", join(skills, "z-alias"));
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(readFileSync(join(run.copy(), "ai-tools/home/.agents/skills/z-alias"), "utf8")).toBe("right\n");
  }, 60_000);

  it.skipIf(process.platform === "win32")("starts no daemon on a copy that was never sealed", () => {
    const { home } = fixture();
    const copy = join(home, "copy");
    mkdirSync(join(copy, "data"), { recursive: true });
    mkdirSync(join(copy, "ai-tools/home"), { recursive: true });
    // No binaries there, so a copy that passes the check still starts nothing.
    const start = () => spawnSync(TEST_BASH, [DAEMON, copy], { env: { ...process.env, WENLAN_BIN_DIR: join(home, "none") }, encoding: "utf8", timeout: 20_000 });
    const unsealed = start();
    expect(unsealed.status).not.toBe(0);
    expect(unsealed.stderr).toMatch(/has no \.sealed/);
    writeFileSync(join(copy, ".sealed"), "");
    expect(start().stderr).toMatch(/missing \S*wenlan-server/);
  });
});
