// @vitest-environment node
import { createHash } from "node:crypto";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, resolve, sep } from "node:path";
import { spawnSync } from "node:child_process";
import { afterEach, describe, expect, it } from "vitest";
import { resolveTestBash } from "./lib/test-bash";

const TEST_BASH = resolveTestBash();
const SCRIPT = resolve(__dirname, "real-data-copy.sh");
const DAEMON = resolve(__dirname, "real-data-daemon.sh");
const CHECK = resolve(__dirname, "product-check.sh");
const homes: string[] = [];
// Windows needs a privilege to make links, and the script runs on the person's Mac or Linux.
const unix = it.skipIf(process.platform === "win32");
afterEach(() => { for (const h of homes.splice(0)) rmSync(h, { recursive: true, force: true }); });

// A tree as it stands: every path with its mode, and its content's hash or its link.
const snapshot = (root: string) => [".", ...readdirSync(root, { recursive: true }).map(String)].sort().map((path) => {
  const full = join(root, path);
  const info = lstatSync(full);
  const content = info.isSymbolicLink() ? readlinkSync(full) : info.isFile() ? createHash("sha256").update(readFileSync(full)).digest("hex") : "";
  return `${path} ${info.mode.toString(8)} ${content}`;
});

// Every link under a folder.
const links = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
  e.isSymbolicLink() ? [join(dir, e.name)] : e.isDirectory() ? links(join(dir, e.name)) : []);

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

  unix("moves a source's indexed file ids to the copy's path and leaves the real database alone", () => {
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

  unix("says loudly when the database refuses the indexed file id rewrite", () => {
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

  unix("holds no link: a link is copied only from inside the source folders", () => {
    const { home, outside, dataDirs, make } = fixture();
    const skills = join(home, ".agents/skills");
    mkdirSync(join(skills, "own"), { recursive: true });
    writeFileSync(join(skills, "own/SKILL.md"), "# Own skill\n");
    mkdirSync(join(home, ".claude/skills"), { recursive: true });
    symlinkSync(join(skills, "own"), join(home, ".claude/skills/shared")); // into another tool folder
    symlinkSync("own/SKILL.md", join(skills, "file.md")); // relative, as dotfile managers write them
    mkdirSync(join(outside, "folder"));
    writeFileSync(join(outside, "folder/SKILL.md"), "# Outside\n");
    symlinkSync(join(outside, "folder"), join(skills, "folder"));
    symlinkSync(join(outside, "folder/SKILL.md"), join(skills, "outside.md"));
    symlinkSync(join(outside, "gone"), join(skills, "broken"));
    symlinkSync(home, join(skills, "home")); // holds the source folders, and the copy
    for (const dir of dataDirs) symlinkSync(relative(dir, join(outside, "folder/SKILL.md")), join(dir, "note.md"));
    mkdirSync(join(home, ".wenlan"));
    symlinkSync(join(outside, "folder"), join(home, ".wenlan/pages"));
    const before = snapshot(outside);
    const run = make();
    expect(snapshot(outside)).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    const copy = run.copy();
    expect(links(copy)).toEqual([]);
    expect(readdirSync(join(copy, "ai-tools/home/.agents/skills")).sort()).toEqual(["file.md", "own"]);
    expect(readFileSync(join(copy, "ai-tools/home/.agents/skills/file.md"), "utf8")).toBe("# Own skill\n");
    expect(readFileSync(join(copy, "ai-tools/home/.claude/skills/shared/SKILL.md"), "utf8")).toBe("# Own skill\n");
    for (const path of ["data/note.md", "data/pages"]) expect(existsSync(join(copy, path))).toBe(false);
    const summary = readFileSync(join(copy, "copy-summary.txt"), "utf8");
    expect(summary).toContain("links copied as what they lead to: 2\n");
    expect(summary).toContain("links left out (they lead outside the source folders, or nowhere): 6\n");
    for (const path of [".agents/skills/folder", ".agents/skills/outside.md", ".agents/skills/broken", ".agents/skills/home", "data/note.md", "data/pages"]) {
      expect(summary).toContain(`\n  ${path} -> `);
    }
  }, 60_000);

  unix("follows a data folder and a ~/.wenlan that are themselves links, under the same rules", () => {
    const { home, outside, dataDirs, make } = fixture();
    const data = join(outside, "data");
    mkdirSync(join(data, "memorydb/fastembed_cache/blobs"), { recursive: true });
    mkdirSync(join(data, "memorydb/fastembed_cache/snapshots"));
    writeFileSync(join(data, "memorydb/origin_memory.db-wal"), "log\n");
    writeFileSync(join(data, "memorydb/origin_memory.backup"), "old\n");
    writeFileSync(join(data, "memorydb/fastembed_cache/blobs/abc"), "model\n");
    symlinkSync("../blobs/abc", join(data, "memorydb/fastembed_cache/snapshots/model.onnx"));
    writeFileSync(join(data, "person.key"), "x\n");
    writeFileSync(join(data, "kept.txt"), "kept\n");
    for (const dir of dataDirs) {
      rmSync(dir, { recursive: true });
      symlinkSync(data, dir);
    }
    for (const dir of ["wenlan/bin", "wenlan/pages", "wenlan/specs"]) mkdirSync(join(outside, dir), { recursive: true });
    for (const file of ["wenlan/bin/tool", "wenlan/pages/page.md", "wenlan/specs/plan.md"]) writeFileSync(join(outside, file), "x\n");
    symlinkSync(join(outside, "wenlan"), join(home, ".wenlan"));
    const before = snapshot(outside);
    const run = make();
    expect(snapshot(outside)).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    const copy = run.copy();
    expect(links(copy)).toEqual([]);
    expect(readdirSync(join(copy, "data")).sort()).toEqual(["kept.txt", "memorydb", "pages"]);
    expect(readdirSync(join(copy, "data/memorydb"), { recursive: true }).map(String).sort()).toEqual(
      ["fastembed_cache", "fastembed_cache/blobs", "fastembed_cache/blobs/abc", "fastembed_cache/snapshots", "fastembed_cache/snapshots/model.onnx", "origin_memory.db-wal"]);
    expect(readdirSync(join(copy, "ai-tools/home/.wenlan"))).toEqual(["specs"]);
  }, 60_000);

  // The pages link and a settings link must not send a write to the person's own files.
  unix("writes nothing through links that lead back into the data folder", () => {
    const { home, dataDirs, make } = fixture();
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "pages"));
      writeFileSync(join(dir, "pages/config.json"), JSON.stringify({ sources: [{ id: "a", path: "/elsewhere" }] }));
      symlinkSync(join(dir, "pages/config.json"), join(dir, "config.json"));
    }
    mkdirSync(join(home, ".wenlan"));
    symlinkSync(dataDirs[process.platform === "darwin" ? 1 : 0], join(home, ".wenlan/pages"));
    const before = dataDirs.map(snapshot);
    const run = make();
    expect(dataDirs.map(snapshot)).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    expect(links(run.copy())).toEqual([]);
  }, 60_000);

  // macOS disks cannot hold such a pair, so this runs where the disk can.
  unix("stops, and keeps no copy, when a folder holds two names a disk may take as one", (ctx) => {
    const { home, outside, make } = fixture();
    const skills = join(home, ".agents/skills");
    mkdirSync(skills, { recursive: true });
    writeFileSync(join(outside, "kept"), "kept\n");
    symlinkSync(join(outside, "kept"), join(skills, "a"));
    if (existsSync(join(skills, "A"))) ctx.skip();
    writeFileSync(join(skills, "A"), "new\n");
    const before = snapshot(outside);
    const run = make();
    expect(snapshot(outside)).toEqual(before);
    expect(run.status).not.toBe(0);
    expect(run.stderr).toMatch(/holds both '[aA]' and '[aA]'/);
    expect(readdirSync(join(home, "copies"))).toEqual([]);
  }, 60_000);

  unix("filters every folder, skill folders included: no logins, secrets or .git", () => {
    const { home, make } = fixture();
    const secrets = ["auth.json", ".env", ".Env.local", "Credentials", "credentials.md", "sub/.credentials.json", ".GIT/config", "Keychains/login.keychain"];
    const folders = [".claude/skills/own", ".agents/skills/own", ".codex/skills/own"];
    for (const folder of folders) {
      for (const file of [...secrets, "SKILL.md", "environment.md", "old-credentials.md"]) {
        mkdirSync(join(home, folder, file, ".."), { recursive: true });
        writeFileSync(join(home, folder, file), "x\n");
      }
    }
    // Links inside the source folders that lead straight to one of them.
    for (const [name, target] of [["login.txt", "auth.json"], ["repo.txt", ".GIT/config"], ["key.txt", "Keychains/login.keychain"]]) {
      symlinkSync(join(home, ".agents/skills/own", target), join(home, ".agents/skills", name));
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    for (const folder of folders) {
      expect(readdirSync(join(run.copy(), "ai-tools/home", folder), { recursive: true }).map(String).sort()).toEqual(["SKILL.md", "environment.md", "old-credentials.md", "sub"]);
    }
    expect(readdirSync(join(run.copy(), "ai-tools/home/.agents/skills"))).toEqual(["own"]);
    const summary = readFileSync(join(run.copy(), "copy-summary.txt"), "utf8");
    expect(summary).toContain("links left out (they lead outside the source folders, or nowhere): 3\n");
    expect(summary).toContain("\n  .codex/skills/own/sub/.credentials.json\n");
  }, 60_000);

  unix("never copies a tool login or links the keychain, and takes no option that would", () => {
    const { home, make } = fixture();
    mkdirSync(join(home, "Library/Keychains"), { recursive: true });
    for (const file of [".codex/auth.json", ".config/muse/auth.json"]) {
      mkdirSync(join(home, file, ".."), { recursive: true });
      writeFileSync(join(home, file), "x\n");
    }
    const dest = join(home, "with");
    const asked = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest, "--with-tool-logins"], { cwd: home, env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
    expect(asked.status).toBe(2);
    expect(existsSync(dest)).toBe(false);
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(readdirSync(run.copy(), { recursive: true }).map(String).filter((path) => /auth\.json|Library/.test(path))).toEqual([]);
  }, 60_000);

  unix("leaves no stored path that sends the daemon outside the copy", () => {
    const { home, outside, dataDirs, make } = fixture();
    const repo = join(outside, "repo");
    const own = join(home, ".wenlan/specs");
    mkdirSync(repo);
    mkdirSync(own, { recursive: true });
    writeFileSync(join(home, ".wenlan/spaces.toml"), `[[mapping]]\nprefix = "${repo}"\nspace = "a"\n[[mapping]]\nprefix = '${repo}'\nspace = "b"\n[[mapping]]\nprefix = "~/work"\nspace = "c"\n`);
    for (const dir of dataDirs) {
      writeFileSync(join(dir, "config.json"), JSON.stringify({
        sources: [{ id: "out", path: repo }, { id: "own", path: own }, { id: "relative", path: "../../notes" }],
        watch_paths: [repo, own], linked_vaults: [{ id: "vault", path: repo }], pending_knowledge_path: repo,
      }));
      mkdirSync(join(dir, "rulesync"));
      mkdirSync(join(dir, "checkouts"));
      writeFileSync(join(dir, "checkouts/aa.json"), JSON.stringify({ format: 1, checkout: { repo } }));
      writeFileSync(join(dir, "rulesync/project-checkouts.json"), JSON.stringify([repo]));
      writeFileSync(join(dir, "rulesync/project-checkout-blocks.json"), JSON.stringify({ [repo]: "blocked" }));
      mkdirSync(join(dir, "memorydb"));
      const made = spawnSync("python3", ["-c", [
        "import sqlite3,sys",
        "c=sqlite3.connect(sys.argv[1])",
        "c.executescript('''create table memories (id text, source text, source_id text);",
        "create table document_enrichment_queue (source_id text, file_path text not null, primary key (source_id, file_path));",
        "create table import_state (source_path text not null);",
        "create table source_sync_state (source_id text, file_path text, primary key (source_id, file_path));",
        "create table page_code_basis (repo_root text);",
        "create table agent_sessions (cwd text, repo_root text, transcript_path text);",
        "create table profiles (avatar_path text);",
        "create table app_metadata (key text, value text);''')",
        "r=sys.argv[2]",
        "c.execute('insert into document_enrichment_queue values (?,?)',('s',r+'/a.md'))",
        "c.execute('insert into import_state values (?)',(r+'/chats.zip',))",
        "c.executemany('insert into source_sync_state values (?,?)',[('d',r+'/a.md'),('ai-memory','codex\\t'+r+'\\thash'),('ai-memory','codex\\t\\thash'),('ai-memory','codex\\tnotes\\thash'),('skills','own')])",
        "c.execute('insert into page_code_basis values (?)',(r,))",
        "c.execute('insert into agent_sessions values (?,?,?)',(r,r,None))",
        "c.execute('insert into profiles values (?)',(r+'/me.png',))",
        "c.execute('insert into app_metadata values (?,?)',('shared_space.held:x.folder',r))",
        "c.commit()",
      ].join("\n"), join(dir, "memorydb/origin_memory.db"), repo], { encoding: "utf8" });
      expect(made.status, made.stderr).toBe(0);
    }
    const before = snapshot(outside);
    const run = make();
    expect(snapshot(outside)).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    const copy = realpathSync(run.copy());
    const json = (path: string) => JSON.parse(readFileSync(join(copy, "data", path), "utf8"));
    const config = json("config.json");
    const paths = [...config.sources, ...config.linked_vaults].map((s) => s.path as string).concat(config.watch_paths, config.knowledge_path);
    expect(paths.filter((path) => !path.startsWith(copy + sep))).toEqual([]);
    expect(config.sources[0].path).toBe(`${copy}/outside${repo}`);
    expect(config.sources[1].path).toBe(join(copy, "ai-tools/home/.wenlan/specs"));
    expect(existsSync(join(copy, "outside"))).toBe(false);
    expect(config.pending_knowledge_path).toBeUndefined();
    expect(readdirSync(join(copy, "data/checkouts"))).toEqual([]);
    expect(json("rulesync/project-checkouts.json")).toEqual([]);
    expect(json("rulesync/project-checkout-blocks.json")).toEqual({});
    const spaces = readFileSync(join(copy, "ai-tools/home/.wenlan/spaces.toml"), "utf8");
    const prefixes = [...spaces.matchAll(/prefix = ["'](.*)["']/g)].map((m) => m[1]);
    expect(prefixes.filter((path) => !path.startsWith(copy + sep))).toEqual(["~/work"]);
    const stored = JSON.parse(spawnSync("python3", ["-c", [
      "import sqlite3,sys,json",
      "c=sqlite3.connect(sys.argv[1])",
      "tables=['document_enrichment_queue','import_state','source_sync_state','page_code_basis','agent_sessions','profiles','app_metadata']",
      "print(json.dumps([v for t in tables for row in c.execute('select * from '+t) for v in row if v]))",
    ].join("\n"), join(copy, "data/memorydb/origin_memory.db")], { encoding: "utf8" }).stdout) as string[];
    expect(stored).toContain("codex\tnotes\thash"); // not a path, so left as it is
    const stills = stored.flatMap((v) => v.split("\t")).filter((v) => v.startsWith("/"));
    expect(stills.length).toBe(9);
    expect(stills.filter((path) => !path.startsWith(`${copy}/outside/`))).toEqual([]);
  }, 60_000);

  unix("does not seal, and keeps no copy, when the database refuses to give up a path", () => {
    const { home, outside, dataDirs, make } = fixture();
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      const made = spawnSync("python3", ["-c", [
        "import sqlite3,sys",
        "c=sqlite3.connect(sys.argv[1])",
        "c.execute('create table import_state (source_path text)')",
        "c.execute(\"create trigger no_update before update on import_state begin select raise(abort, 'refused'); end\")",
        "c.execute('insert into import_state values (?)',(sys.argv[2],))",
        "c.commit()",
      ].join("\n"), join(dir, "memorydb/origin_memory.db"), join(outside, "chats.zip")], { encoding: "utf8" });
      expect(made.status, made.stderr).toBe(0);
    }
    const run = make();
    expect(run.status).not.toBe(0);
    expect(run.stderr).toMatch(/database could not be updated: refused/);
    expect(readdirSync(join(home, "copies"))).toEqual([]);
  }, 60_000);

  unix("rewrites a settings file that sits in a read-only folder", () => {
    const { home, make } = fixture();
    const kept = join(home, ".agents/kept");
    mkdirSync(kept, { recursive: true });
    writeFileSync(join(kept, "config.json"), JSON.stringify({ at: join(home, ".agents") }));
    chmodSync(kept, 0o555);
    const run = make();
    chmodSync(kept, 0o755);
    expect(run.status, run.stderr).toBe(0);
    const copied = join(run.copy(), "ai-tools/home/.agents/kept");
    expect(lstatSync(copied).mode & 0o777).toBe(0o555);
    chmodSync(copied, 0o755);
    expect(JSON.parse(readFileSync(join(copied, "config.json"), "utf8")).at).toBe(realpathSync(join(run.copy(), "ai-tools/home/.agents")));
  }, 60_000);

  unix("writes nothing outside when the data folder links pages to ..", () => {
    const { home, outside, dataDirs, make } = fixture();
    for (const dir of dataDirs) symlinkSync("..", join(dir, "pages"));
    writeFileSync(join(outside, "log"), "kept\n");
    mkdirSync(join(home, ".wenlan/pages"), { recursive: true });
    symlinkSync(join(outside, "log"), join(home, ".wenlan/pages/copy-summary.txt"));
    const before = snapshot(outside);
    const run = make();
    expect(snapshot(outside)).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    expect(lstatSync(join(run.copy(), "copy-summary.txt")).isFile()).toBe(true);
    expect(existsSync(join(run.copy(), ".sealed"))).toBe(true);
  }, 60_000);

  unix("filters a managed file that is a link like any other link", () => {
    const { home, outside, dataDirs, make } = fixture();
    mkdirSync(join(home, ".claude/rules/credentials"), { recursive: true });
    writeFileSync(join(home, ".claude/rules/credentials/token"), "x\n");
    writeFileSync(join(home, ".claude/rules/own.md"), "# Rules\n");
    writeFileSync(join(outside, "rules.md"), "# Outside\n");
    symlinkSync(join(home, ".claude/rules/credentials/token"), join(home, ".claude/login.md"));
    symlinkSync(join(home, ".claude/rules/own.md"), join(home, ".claude/extra.md"));
    symlinkSync(join(outside, "rules.md"), join(home, ".claude/away.md"));
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "rulesync"));
      writeFileSync(join(dir, "rulesync/personal.json"), JSON.stringify({ files: [".claude/login.md", ".claude/extra.md", ".claude/away.md"] }));
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    const claude = join(run.copy(), "ai-tools/home/.claude");
    expect(links(claude)).toEqual([]);
    expect(readdirSync(claude, { recursive: true }).map(String).sort()).toEqual(["extra.md", "rules", "rules/own.md"]);
    expect(readFileSync(join(claude, "extra.md"), "utf8")).toBe("# Rules\n");
    const summary = readFileSync(join(run.copy(), "copy-summary.txt"), "utf8");
    for (const name of ["login.md", "away.md"]) expect(summary).toContain(`\n  .claude/${name} -> `);
  }, 60_000);

  unix("reads .. after a linked folder as the disk does", () => {
    const { home, make } = fixture();
    const skills = join(home, ".agents/skills");
    mkdirSync(join(home, ".agents/deep/folder"), { recursive: true });
    mkdirSync(skills, { recursive: true });
    writeFileSync(join(home, ".agents/deep/notes"), "right\n");
    writeFileSync(join(skills, "notes"), "wrong\n");
    symlinkSync(join(home, ".agents/deep/folder"), join(skills, "a-hop"));
    symlinkSync("a-hop/../notes", join(skills, "z-alias"));
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(readFileSync(join(run.copy(), "ai-tools/home/.agents/skills/z-alias"), "utf8")).toBe("right\n");
  }, 60_000);

  unix("keeps a name that ends in a newline apart from the name without it", () => {
    const { home, dataDirs, make } = fixture();
    mkdirSync(join(home, ".wenlan/notes"), { recursive: true });
    writeFileSync(join(home, ".wenlan/notes/kept"), "kept\n");
    for (const dir of dataDirs) {
      symlinkSync(join(home, ".wenlan/notes/kept"), join(dir, "a"));
      writeFileSync(join(dir, "a\n"), "new\n");
      symlinkSync(join(home, ".wenlan/notes"), join(dir, "b"));
      mkdirSync(join(dir, "b\n"));
      writeFileSync(join(dir, "b\n/inner"), "new\n");
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    for (const [path, text] of [["data/a", "kept\n"], ["data/a\n", "new\n"], ["data/b/kept", "kept\n"], ["data/b\n/inner", "new\n"]]) {
      expect(readFileSync(join(run.copy(), path), "utf8")).toBe(text);
    }
  }, 60_000);

  unix("leaves out a link the disk cannot follow, though a shorter spelling reaches a file", () => {
    const { home, make } = fixture();
    const skills = join(home, ".agents/skills");
    mkdirSync(skills, { recursive: true });
    writeFileSync(join(home, ".agents/notes.md"), "real notes\n");
    symlinkSync(`${home}/.agents/missing/../notes.md`, join(skills, "notes.md")); // join() would drop the ".."
    symlinkSync("looped", join(skills, "looped"));
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(readdirSync(join(run.copy(), "ai-tools/home/.agents/skills"))).toEqual([]);
    expect(readFileSync(join(run.copy(), "copy-summary.txt"), "utf8")).toContain("links left out (they lead outside the source folders, or nowhere): 2\n");
  }, 60_000);

  it.skipIf(process.platform === "win32")("seals product-check.sh's fresh setups only after every copy, the embedding cache included", () => {
    const { home, outside } = fixture();
    // Stand-ins that start nothing: the setups are built, and kept, all the same.
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    writeFileSync(join(outside, "weights"), "real\n");
    const embed = join(home, "embed");
    mkdirSync(join(embed, "blobs"), { recursive: true });
    mkdirSync(join(embed, "snapshots"));
    writeFileSync(join(embed, "blobs/abc"), "model\n");
    symlinkSync("../blobs/abc", join(embed, "snapshots/model.onnx")); // as the model cache links its files
    symlinkSync(join(outside, "weights"), join(embed, "weights"));
    symlinkSync(`${outside}/missing/../weights`, join(embed, "gone"));
    const before = snapshot(outside);
    const out = join(home, "out");
    const run = spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin, "--out", out, "--embed-cache", embed], { cwd: home, env: { ...process.env, HOME: home, PRODUCT_CHECK_KEEP: "1" }, encoding: "utf8", timeout: 60_000 });
    for (const name of ["fresh", "teammate"]) {
      const setup = join(out, "setups", name);
      expect(lstatSync(join(setup, ".sealed")).isFile(), run.stderr).toBe(true);
      expect(links(setup)).toEqual([]);
      const cache = join(setup, "data/memorydb/fastembed_cache");
      expect(readdirSync(cache).sort()).toEqual(["blobs", "snapshots"]);
      expect(readFileSync(join(cache, "snapshots/model.onnx"), "utf8")).toBe("model\n");
    }
    expect(snapshot(outside)).toEqual(before);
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
    writeFileSync(join(home, "mark"), "");
    symlinkSync(join(home, "mark"), join(copy, ".sealed"));
    expect(start().stderr).toMatch(/has no \.sealed/);
    rmSync(join(copy, ".sealed"));
    writeFileSync(join(copy, ".sealed"), "");
    expect(start().stderr).toMatch(/missing \S*wenlan-server/);
  });
});
