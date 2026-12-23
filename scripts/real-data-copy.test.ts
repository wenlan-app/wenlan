// @vitest-environment node
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync, linkSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { execFile, spawnSync } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";
import { afterEach, describe, expect, it } from "vitest";
import { resolveTestBash } from "./lib/test-bash";

const TEST_BASH = resolveTestBash();
const SCRIPT = resolve(__dirname, "real-data-copy.sh");
const DAEMON = resolve(__dirname, "real-data-daemon.sh");
const SEAL = resolve(__dirname, "real-data-copy-seal.py");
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

// When a pid started, empty once it is gone. Cleanup signals a pid only while this is unchanged.
const bornAt = (id: number) => (spawnSync("ps", ["-o", "lstart=", "-p", `${id}`], { env: { ...process.env, LC_ALL: "C", TZ: "UTC0" }, encoding: "utf8" }).stdout ?? "").trim().split(/\s+/).join(" ");
const reap = (id: number, born: string) => { if (born && bornAt(id) === born) spawnSync("kill", [`${id}`]); };

// Small files, and the folders they need.
const write = (root: string, ...paths: string[]) => {
  for (const path of paths) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), "x\n");
  }
};

// Every file and link under a folder, as paths from it.
const files = (dir: string) => readdirSync(dir, { recursive: true }).map(String).filter((path) => !lstatSync(join(dir, path)).isDirectory()).sort();

// Runs python on a database, `c`, and keeps what it wrote.
const sql = (code: string, db: string) => {
  const run = spawnSync("python3", ["-c", `import sqlite3,sys,json\nc=sqlite3.connect(sys.argv[1])\n${code}\nc.commit()`, db], { encoding: "utf8" });
  expect(run.status, run.stderr).toBe(0);
  return run.stdout;
};

// The one model the daemon loads, as a cache holds it: each file a link to a blob.
const MODEL = "models--Qdrant--bge-base-en-v1.5-onnx-Q";
const COMMIT = "738cad1c108e2f23649db9e44b2eab988626493b";
const MODEL_FILES = ["config.json", "model_optimized.onnx", "special_tokens_map.json", "tokenizer.json", "tokenizer_config.json"];
const model = (cache: string) => {
  const at = join(cache, MODEL);
  write(at, ...MODEL_FILES.map((name) => `blobs/${name}`));
  mkdirSync(join(at, "snapshots", COMMIT), { recursive: true });
  for (const name of MODEL_FILES) symlinkSync(`../../blobs/${name}`, join(at, "snapshots", COMMIT, name));
  mkdirSync(join(at, "refs"));
  writeFileSync(join(at, "refs/main"), COMMIT);
};
// All that a copy holds of a cache.
const COPIED = [`${MODEL}/refs/main`, ...MODEL_FILES.map((name) => `${MODEL}/snapshots/${COMMIT}/${name}`)];

// A fake home with an empty data folder, a folder beside it, and one run of the script.
function fixture() {
  const home = mkdtempSync(join(tmpdir(), "real-copy-"));
  const outside = mkdtempSync(join(tmpdir(), "real-copy-outside-"));
  homes.push(home, outside);
  const dataDirs = [join(home, ".local/share/wenlan"), join(home, "Library/Application Support/wenlan")];
  for (const dir of dataDirs) mkdirSync(dir, { recursive: true });
  const make = (dest = join(home, "copies")) => {
    const run = spawnSync(TEST_BASH, [SCRIPT, "--dest", dest], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    return { ...run, copy: () => join(dest, readdirSync(dest)[0]) };
  };
  return { home, outside, dataDirs, make };
}

// A sealed, empty copy, and stand-in programs that only say what they were started with.
function standIn() {
  const { home, outside } = fixture();
  const copy = join(home, "a copy é"); // a space, as in "Application Support", and a name beyond ASCII
  mkdirSync(join(copy, "data"), { recursive: true });
  mkdirSync(join(copy, "ai-tools/home"), { recursive: true });
  writeFileSync(join(copy, ".sealed"), "");
  mkdirSync(join(home, "bin"));
  for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(home, "bin", name), '#!/bin/sh\nenv > "$TMPDIR/env"\n', { mode: 0o755 });
  const env = join(copy, "daemon/env");
  // "none" holds no programs, so a copy that passes the checks still starts nothing.
  const start = (bin = "bin") => spawnSync(TEST_BASH, [DAEMON, copy, "--port", "17975"], { env: { ...process.env, HOME: home, WENLAN_BIN_DIR: join(home, bin) }, encoding: "utf8", timeout: 20_000 });
  const refused = (why: RegExp) => {
    expect(start().stderr).toMatch(why);
    expect(existsSync(env), String(why)).toBe(false);
  };
  return { home, outside, copy, env, start, refused };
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

  unix("copies only what it names: the database, pages, the embedding model and three settings", () => {
    const { home, outside, dataDirs, make } = fixture();
    for (const dir of dataDirs) {
      write(dir, "person.key", "publisher.key", "rulesync/personal.json", "checkouts/aa.json", "logs/daemon.log", "memorydb/origin_memory.backup", "memorydb/fastembed_cache/token");
      model(join(dir, "memorydb/fastembed_cache"));
      writeFileSync(join(dir, "shared-spaces.json"), "{}");
      sql("c.execute('create table memories (source text, url text)')", join(dir, "memorydb/origin_memory.db"));
      writeFileSync(join(dir, "config.json"), JSON.stringify({ setup_completed: true, ui_language: "zh-TW", space_folders: true, knowledge_path: join(home, "Notes"), sources: [{ id: "s", path: outside }], external_llm_api_key: "x", background_ai_enabled: true }));
    }
    write(join(home, "Notes"), "page.md", "sub/image.png", ".wenlan/state.json", ".wenlan/run.lock", ".git/config", "api.key", "Keychains/login.md", "notes.txt");
    write(home, ".wenlan/pages/not-in-use.md", ".wenlan/specs/plan.md", ".agents/skills/own/SKILL.md", ".claude/rules/own.md", ".codex/auth.json", "Library/Keychains/login.keychain-db");
    write(outside, "secret.md");
    symlinkSync(join(outside, "secret.md"), join(home, "Notes/away.md"));
    const before = [outside, ...dataDirs].map(snapshot);
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect([outside, ...dataDirs].map(snapshot)).toEqual(before);
    const copy = realpathSync(run.copy());
    expect(files(copy)).toEqual([
      ".sealed", "copy-summary.txt", "data/config.json",
      ...COPIED.map((path) => `data/memorydb/fastembed_cache/${path}`), "data/memorydb/origin_memory.db",
      "data/pages/.wenlan/state.json", "data/pages/page.md", "data/pages/sub/image.png",
    ]);
    expect(links(copy)).toEqual([]);
    expect(JSON.parse(readFileSync(join(copy, "data/config.json"), "utf8"))).toEqual({ setup_completed: true, ui_language: "zh-TW", space_folders: true, knowledge_path: join(copy, "data/pages"), background_ai_enabled: false });
    expect(lstatSync(join(copy, "data/config.json")).mode & 0o777).toBe(0o600);
    expect(readFileSync(join(copy, "copy-summary.txt"), "utf8")).toContain("links left out (they lead outside their part, or nowhere): 1\n  data/pages/away.md -> ");
  }, 60_000);

  unix("follows a link only inside its part, and lets the data folder and ~/.wenlan be links", () => {
    const { home, outside, dataDirs, make } = fixture();
    const own = join(outside, "wenlan");
    const pages = join(own, "pages");
    for (const dir of dataDirs) {
      rmSync(dir, { recursive: true });
      symlinkSync(join(outside, "data"), dir);
    }
    mkdirSync(join(outside, "data"));
    write(own, "pages/real.md", "specs/plan.md");
    mkdirSync(join(pages, "deep/folder"), { recursive: true });
    writeFileSync(join(pages, "deep/notes.md"), "right\n");
    writeFileSync(join(pages, "notes.md"), "wrong\n");
    symlinkSync(own, join(home, ".wenlan"));
    symlinkSync("real.md", join(pages, "relative.md"));
    symlinkSync(join(pages, "deep/folder"), join(pages, "hop"));
    symlinkSync("hop/../notes.md", join(pages, "through.md")); // ".." after a link, as the disk reads it
    symlinkSync(join(own, "specs/plan.md"), join(pages, "beside.md"));
    symlinkSync("missing/../real.md", join(pages, "gone.md")); // join() would drop the ".."
    symlinkSync("looped.md", join(pages, "looped.md"));
    symlinkSync("..", join(pages, "up"));
    const before = snapshot(outside);
    const run = make();
    expect(snapshot(outside)).toEqual(before);
    expect(run.status, run.stderr).toBe(0);
    const copy = run.copy();
    expect(links(copy)).toEqual([]);
    expect(files(join(copy, "data/pages"))).toEqual(["deep/notes.md", "notes.md", "real.md", "relative.md", "through.md"]);
    expect(readFileSync(join(copy, "data/pages/through.md"), "utf8")).toBe("right\n");
    expect(readFileSync(join(copy, "copy-summary.txt"), "utf8")).toContain("links left out (they lead outside their part, or nowhere): 4\n");
  }, 60_000);

  unix("switches off, in the copy's database, what reaches outside, and leaves the real one", () => {
    const { dataDirs, make } = fixture();
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      sql([
        "c.execute('create table document_enrichment_queue (file_path text, status text)')",
        "c.execute('create table page_code_basis (repo_root text)')",
        "c.execute('create table agent_sessions (cwd text, transcript_path text)')",
        "c.execute('create table source_sync_state (source_id text, file_path text)')",
        "c.execute('create table memories (source text, url text)')",
        "c.executemany('insert into memories values (?,?)', [('local_files','file:///r/a.md'), ('local_files','https://a'), ('memory','file:///r/b.md')])",
        "c.executemany('insert into document_enrichment_queue values (?,?)', [('/r/a','queued'), ('/r/b','failed'), ('/r/c','done')])",
        "c.execute(\"insert into page_code_basis values ('/r')\")",
        "c.executemany('insert into agent_sessions values (?,?)', [('/r','/r/t.jsonl'), ('/r',None)])",
        "c.executemany('insert into source_sync_state values (?,?)', [('ai-memory','codex /r'), ('skills','suggestion:x'), ('skills','own'), ('directory-a','/r/a.md')])",
      ].join("\n"), join(dir, "memorydb/origin_memory.db"));
    }
    const before = dataDirs.map(snapshot);
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(dataDirs.map(snapshot)).toEqual(before);
    const rows = JSON.parse(sql("print(json.dumps({t: c.execute('select * from '+t).fetchall() for t in ['document_enrichment_queue','page_code_basis','agent_sessions','source_sync_state','memories']}))", join(run.copy(), "data/memorydb/origin_memory.db")));
    expect(rows).toEqual({
      document_enrichment_queue: [["/r/a", "done"], ["/r/b", "done"], ["/r/c", "done"]],
      page_code_basis: [],
      agent_sessions: [["/r", null], ["/r", null]],
      source_sync_state: [["skills", "own"], ["directory-a", "/r/a.md"]],
      memories: [["local_files", null], ["local_files", "https://a"], ["memory", "file:///r/b.md"]],
    });
    const summary = readFileSync(join(run.copy(), "copy-summary.txt"), "utf8");
    for (const line of ["queued document jobs closed: 2", "code citations dropped: 1", "session transcripts unlinked: 1", "AI memory import records dropped: 1", "skill file suggestions dropped: 1", "stored file addresses cleared: 1"]) {
      expect(summary).toContain(`\n${line}\n`);
    }
  }, 60_000);

  unix("does not seal, and keeps no copy, when the database refuses to switch something off", () => {
    const { home, dataDirs, make } = fixture();
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      sql([
        "c.execute('create table agent_sessions (transcript_path text)')",
        "c.execute(\"create trigger no_update before update on agent_sessions begin select raise(abort, 'refused'); end\")",
        "c.execute(\"insert into agent_sessions values ('/r/t.jsonl')\")",
      ].join("\n"), join(dir, "memorydb/origin_memory.db"));
    }
    const run = make();
    expect(run.status).not.toBe(0);
    expect(run.stderr).toMatch(/database could not be updated: refused/);
    expect(readdirSync(join(home, "copies"))).toEqual([]);
  }, 60_000);

  unix("refuses a destination inside any folder the real settings name, and writes nothing", () => {
    const { home, outside, dataDirs, make } = fixture();
    const named = ["pages", "next", "vault", "docs", "team"].map((name) => join(outside, name));
    const [pages, next, vault, docs, team] = named;
    for (const folder of named) write(folder, "page.md");
    for (const dir of dataDirs) {
      writeFileSync(join(dir, "config.json"), JSON.stringify({ knowledge_path: pages, pending_knowledge_path: next, linked_vaults: [{ path: vault, folder: "v" }], sources: [{ id: "s", path: docs }] }));
      writeFileSync(join(dir, "shared-spaces.json"), JSON.stringify({ spaces: { a: { folder: team } } }));
    }
    mkdirSync(join(home, ".wenlan"));
    symlinkSync(join(outside, "default"), join(home, ".wenlan/pages"));
    mkdirSync(join(outside, "default"));
    const before = snapshot(outside);
    for (const folder of [...named, join(outside, "default")]) {
      const run = make(join(folder, "copies"));
      expect(run.status, folder).not.toBe(0);
      expect(run.stderr).toMatch(/--dest is, holds or is inside real data/);
    }
    expect(snapshot(outside)).toEqual(before);
  }, 60_000);

  unix("refuses a --dest that is, is inside or holds a folder it reads, links followed, and writes nothing", () => {
    const { home, outside, dataDirs, make } = fixture();
    const [store, cache, weights] = ["store/memorydb", "cache", "weights"].map((path) => join(outside, path));
    for (const folder of [store, cache, weights]) mkdirSync(folder, { recursive: true });
    for (const dir of dataDirs) symlinkSync(store, join(dir, "memorydb"));
    symlinkSync(cache, join(store, "fastembed_cache"));
    symlinkSync(weights, join(cache, MODEL));
    const before = snapshot(outside);
    for (const dest of [store, join(outside, "store"), join(cache, "copies"), join(weights, "copies"), home]) {
      const run = make(dest);
      expect(run.status, dest).not.toBe(0);
      expect(run.stderr).toMatch(/--dest is, holds or is inside real data/);
    }
    expect(snapshot(outside)).toEqual(before);
  }, 60_000);

  // macOS shows one folder under two names, /Users and /System/Volumes/Data/Users.
  it.skipIf(!existsSync("/System/Volumes/Data"))("knows a folder it reads by another of its names, and writes nothing", () => {
    const { home, dataDirs, make } = fixture();
    const alias = (path: string) => join("/System/Volumes/Data", realpathSync(path));
    const data = dataDirs[1];
    const refused = (dest: string) => expect(make(dest).stderr, dest).toMatch(/--dest is, holds or is inside real data/);
    const before = snapshot(home);
    // The data folder itself, a folder inside it, and the one holding it.
    for (const dest of [alias(data), join(alias(data), "copies"), alias(home)]) refused(dest);
    expect(snapshot(home)).toEqual(before);
    // A folder that is named but not there yet.
    for (const dir of dataDirs) writeFileSync(join(dir, "config.json"), JSON.stringify({ knowledge_path: join(home, "later") }));
    refused(join(alias(home), "later/copies"));
    expect(existsSync(join(home, "later"))).toBe(false);
  }, 60_000);

  unix("copies the one model's files out of a cache, even through a link, and nothing else of it", () => {
    const { home, outside, dataDirs, make } = fixture();
    model(outside);
    write(outside, "token", "stored_tokens", `${MODEL}/token`, `${MODEL}/snapshots/${COMMIT}/other.bin`, "models--a/snapshots/1/model.onnx", "weights");
    writeFileSync(join(outside, MODEL, "refs/main"), "../../elsewhere"); // the copy's is written, not copied
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      symlinkSync(outside, join(dir, "memorydb/fastembed_cache"));
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    const cache = join(run.copy(), "data/memorydb/fastembed_cache");
    expect(files(cache)).toEqual(COPIED);
    expect(readFileSync(join(cache, MODEL, "refs/main"), "utf8")).toBe(COMMIT);
    // A file that leads out of the model's folder is not followed: no half a model.
    const onnx = join(outside, MODEL, "snapshots", COMMIT, "model_optimized.onnx");
    unlinkSync(onnx);
    symlinkSync(join(outside, "weights"), onnx);
    const without = make(join(home, "other"));
    expect(without.status, without.stderr).toBe(0);
    expect(existsSync(join(without.copy(), "data/memorydb/fastembed_cache"))).toBe(false);
    expect(readFileSync(join(without.copy(), "copy-summary.txt"), "utf8")).toContain("search in the copy is by keyword only");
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

  it.skipIf(process.platform === "win32")("seals product-check.sh's fresh setups only after every copy, in new folders it keeps", () => {
    const { home } = fixture();
    // Stand-ins that start nothing: the setups are built all the same.
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const embed = join(home, "embed");
    model(embed);
    write(embed, "token");
    const out = join(home, "wenlan-real-copy/product-check/out");
    const run = spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin, "--out", out, "--embed-cache", embed], { cwd: home, env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
    const setups = readdirSync(join(out, "setups")).sort();
    expect(setups, run.stderr).toEqual([expect.stringMatching(/^fresh\./), expect.stringMatching(/^teammate\./)]);
    for (const name of setups) {
      const setup = join(out, "setups", name);
      expect(lstatSync(join(setup, ".sealed")).isFile(), run.stderr).toBe(true);
      expect(links(setup)).toEqual([]);
      expect(files(join(setup, "data/memorydb/fastembed_cache"))).toEqual(COPIED);
    }
  }, 60_000);

  it.skipIf(process.platform === "win32")("product-check.sh refuses an --out that is not a new folder directly under its root, and writes nothing", () => {
    const { home, outside } = fixture();
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const root = join(home, "wenlan-real-copy/product-check");
    const refused = (out: string, why = /--out must be a new folder directly under/) => {
      const before = [snapshot(home), snapshot(outside)];
      const run = spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin, "--out", out], { cwd: home, env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
      expect(run.stderr, out).toMatch(why);
      expect(run.status, out).not.toBe(0);
      expect([snapshot(home), snapshot(outside)], out).toEqual(before);
    };
    refused(join(home, "out"));
    refused(join(root, "a/b"));
    // A linked root leads out of the home folder.
    mkdirSync(join(home, "wenlan-real-copy"));
    symlinkSync(outside, root);
    refused(join(root, "x"));
    unlinkSync(root);
    write(root, "x/keep");
    refused(join(root, "x"), /--out must be a path that does not exist yet/);
  }, 60_000);

  it.skipIf(process.platform === "win32")("product-check.sh keeps the copy it made of your setup", () => {
    const { home, dataDirs } = fixture();
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      sql("c.execute('create table memories (source text, url text)')", join(dir, "memorydb/origin_memory.db"));
    }
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const out = join(home, "wenlan-real-copy/product-check/out");
    const dest = join(out, "setups/your-setup");
    const run = spawnSync(TEST_BASH, [CHECK, "--your-setup", "--bin", bin, "--out", out], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    const copies = readdirSync(dest);
    expect(copies, run.stderr).toHaveLength(1);
    expect(existsSync(join(dest, copies[0], ".sealed"))).toBe(true);
  }, 60_000);

  it.skipIf(process.platform === "win32")("starts no daemon on a copy that was never sealed, or has changed since", () => {
    const { home, outside, copy, env, start, refused } = standIn();
    rmSync(join(copy, ".sealed"));
    const unsealed = start("none");
    expect(unsealed.status).not.toBe(0);
    expect(unsealed.stderr).toMatch(/has no \.sealed/);
    writeFileSync(join(home, "mark"), "");
    symlinkSync(join(home, "mark"), join(copy, ".sealed"));
    expect(start("none").stderr).toMatch(/has no \.sealed/);
    rmSync(join(copy, ".sealed"));
    writeFileSync(join(copy, ".sealed"), "");
    expect(start("none").stderr).toMatch(/missing \S*wenlan-server/);
    const config = join(copy, "data/config.json");
    writeFileSync(config, JSON.stringify({ pending_knowledge_path: join(copy, "data/next") }));
    refused(/a pages folder move is waiting/);
    writeFileSync(config, JSON.stringify({ knowledge_path: outside }));
    refused(/name a folder outside it/);
    rmSync(config);
    const ref = join(copy, "data/memorydb/fastembed_cache/models--a/Refs/main"); // a macOS disk reads Refs as refs
    mkdirSync(dirname(ref), { recursive: true });
    writeFileSync(ref, outside);
    refused(/not the model's commit id/);
    writeFileSync(ref, COMMIT);
    symlinkSync(outside, join(copy, "data/pages"));
    refused(/the copy holds links/);
    unlinkSync(join(copy, "data/pages"));
    start();
    const got = readFileSync(env, "utf8").split("\n");
    expect(got).toContain(`HF_HOME=${join(realpathSync(copy), "data/memorydb/fastembed_cache")}`);
    expect(got).toContain("HF_HUB_OFFLINE=1");
    expect(got).toContain("HF_ENDPOINT=http://127.0.0.1:0");
  }, 60_000);

  it.skipIf(process.platform === "win32")("refuses a relative folder in the copy's settings, at seal and at start", () => {
    const { copy, refused } = standIn();
    // Inside the copy as read from daemon/, where the daemon runs; outside it as read from the copy.
    writeFileSync(join(copy, "data/config.json"), JSON.stringify({ knowledge_path: "../sibling" }));
    refused(/name a relative folder/);
    rmSync(join(copy, ".sealed"));
    const sealed = spawnSync("python3", [SEAL, "seal", copy], { encoding: "utf8", timeout: 20_000 });
    expect(sealed.stderr).toMatch(/name a relative folder/);
    expect(existsSync(join(copy, ".sealed"))).toBe(false);
  }, 60_000);

  it.skipIf(process.platform === "win32")("starts no daemon on a copy with a hard link, or a switched-off row back on", () => {
    const { home, copy, env, start, refused } = standIn();
    writeFileSync(join(home, "real.log"), "real\n");
    linkSync(join(home, "real.log"), join(copy, "data/log"));
    refused(/the copy holds links or special files: data\/log\n/);
    unlinkSync(join(copy, "data/log"));
    mkdirSync(join(copy, "data/memorydb"));
    const db = join(copy, "data/memorydb/origin_memory.db");
    sql([
      "c.execute('create table document_enrichment_queue (file_path text, status text)')",
      "c.execute('create table page_code_basis (repo_root text)')",
      "c.execute('create table agent_sessions (cwd text, transcript_path text)')",
      "c.execute('create table source_sync_state (source_id text, file_path text)')",
      "c.execute('create table memories (source text, url text)')",
    ].join("\n"), db);
    for (const [table, row] of [
      ["document_enrichment_queue", "'/r','queued'"], ["page_code_basis", "'/r'"], ["agent_sessions", "'/r','/r/t.jsonl'"],
      ["source_sync_state", "'ai-memory','codex /r'"], ["source_sync_state", "'skills','suggestion:x'"], ["memories", "'local_files','file:///r/a.md'"],
    ]) {
      sql(`c.execute("insert into ${table} values (${row})")`, db);
      refused(new RegExp(`rows that reach outside it, in: ${table}\n`));
      sql(`c.execute('delete from ${table}')`, db);
    }
    sql(`c.execute("insert into document_enrichment_queue values ('/r','done')")`, db); // off, so it may stay
    start();
    expect(existsSync(env)).toBe(true);
  }, 60_000);

  it.skipIf(process.platform === "win32")("checks the copy before it reads the pid file, and kills only the copy's own daemon", () => {
    const { outside, copy, start } = standIn();
    // Not the copy's daemon, and no child of this process, so a kill would show.
    const other = Number(spawnSync("sh", ["-c", "sleep 30 >/dev/null 2>&1 & echo $!"], { encoding: "utf8" }).stdout);
    const born = bornAt(other);
    const stop = () => spawnSync(TEST_BASH, [DAEMON, copy, "--stop"], { encoding: "utf8", timeout: 20_000 });
    const pidfile = join(copy, "daemon/wenlan-server.pid");
    try {
      // A linked daemon/ leads the pid file out of the copy.
      writeFileSync(join(outside, "wenlan-server.pid"), `${other}`);
      symlinkSync(outside, join(copy, "daemon"));
      for (const run of [stop(), start()]) expect(run.stderr).toMatch(/the copy holds links or special files: daemon\n/);
      expect(files(outside)).toEqual(["wenlan-server.pid"]);
      unlinkSync(join(copy, "daemon"));
      // A pid is reused: this one is someone else's process now.
      mkdirSync(join(copy, "daemon"));
      writeFileSync(pidfile, `${other}`);
      expect(stop().stderr).toMatch(/is not the copy's daemon; nothing was stopped/);
      expect(() => process.kill(other, 0)).not.toThrow();
      expect(existsSync(pidfile)).toBe(true);
    } finally {
      reap(other, born);
    }
  }, 60_000);

  // A sandbox may refuse ps.
  const listing = it.skipIf(process.platform === "win32" || spawnSync("ps", ["-p", "1"]).error !== undefined);

  listing("takes the daemon's command line from the copy, never from the pid file", () => {
    const { copy } = standIn();
    const server = join(realpathSync(copy), "bin/wenlan-server");
    // Another program, listed under the daemon's path and then more; no child of this process, so a kill would show.
    const other = Number(spawnSync(TEST_BASH, ["-c", '(exec -a "$0" /bin/sleep 30) >/dev/null 2>&1 & until ps -ww -o args= -p $! | grep -q " 30$"; do sleep 0.05; done; echo $!', server], { encoding: "utf8", timeout: 10_000 }).stdout);
    const born = bornAt(other);
    try {
      mkdirSync(join(copy, "daemon"));
      // The pid file holds that program's own line, as ps prints it.
      const listed = spawnSync("ps", ["-ww", "-o", "args=", "-p", `${other}`], { env: { ...process.env, LC_ALL: "C" }, encoding: "utf8" }).stdout;
      writeFileSync(join(copy, "daemon/wenlan-server.pid"), `${other} ${born}\n${listed}`);
      const stop = spawnSync(TEST_BASH, [DAEMON, copy, "--stop"], { encoding: "utf8", timeout: 20_000 });
      expect(stop.stderr).toMatch(/is not the copy's daemon; nothing was stopped/);
      expect(bornAt(other)).toBe(born);
      // Cleanup, too, signals a pid only while it is the process the test saw.
      reap(other, "Thu Jan 1 00:00:00 1970");
      expect(bornAt(other)).toBe(born);
    } finally {
      reap(other, born);
    }
  }, 60_000);

  listing("kills a pid only when it is listed as the copy's daemon and started when recorded", async () => {
    const { home, outside, copy } = standIn();
    const pidfile = join(copy, "daemon/wenlan-server.pid");
    const server = join(realpathSync(copy), "bin/wenlan-server");
    const pid = () => parseInt(readFileSync(pidfile, "utf8"), 10);
    const alive = (id: number) => spawnSync("kill", ["-0", `${id}`]).status === 0;
    // Answers for a daemon once the recorded pid is listed as it, with its data under `root`.
    let root = outside;
    const up = () => existsSync(pidfile) && spawnSync("ps", ["-ww", "-o", "args=", "-p", `${pid()}`], { env: { ...process.env, LC_ALL: "C.UTF-8" }, encoding: "utf8" }).stdout.trim() === server;
    const health = createServer((_request, response) => {
      response.statusCode = up() ? 200 : 503;
      response.end(JSON.stringify({ data_root: root, path: join(root, "pages") }));
    });
    await new Promise<void>((done) => health.listen(17975, "127.0.0.1", done));
    // As a daemon is, the stand-in is listed as its own path and nothing else.
    writeFileSync(join(home, "bin/wenlan-server"), '#!/bin/bash\nexec -a "$0" /bin/bash < <(/bin/sleep 30)\n', { mode: 0o755 });
    const start = () => new Promise<string>((done) => execFile(TEST_BASH, [DAEMON, copy, "--port", "17975"], { env: { ...process.env, HOME: home, WENLAN_BIN_DIR: join(home, "bin") }, timeout: 30_000 }, (_error, _out, err) => done(err)));
    const stop = () => spawnSync(TEST_BASH, [DAEMON, copy, "--stop"], { encoding: "utf8", timeout: 20_000 });
    let daemon = 0;
    let born = "";
    try {
      // A failed start stops what it started.
      expect(await start()).toMatch(/REFUSING/);
      expect(existsSync(pidfile)).toBe(false);
      root = join(copy, "data");
      await start();
      daemon = pid();
      born = bornAt(daemon);
      const recorded = readFileSync(pidfile, "utf8");
      // The same pid started at another time.
      writeFileSync(pidfile, `${daemon} Thu Jan 1 00:00:00 1970\n`);
      expect(stop().stderr).toMatch(/is not the copy's daemon; nothing was stopped/);
      expect(alive(daemon)).toBe(true);
      writeFileSync(pidfile, recorded);
      expect(stop().status).toBe(0);
      expect(alive(daemon)).toBe(false);
    } finally {
      health.close();
      reap(daemon, born);
    }
  }, 60_000);

  it.skipIf(process.platform === "win32")("quotes the env file's values, for the shell and for the product check", () => {
    const { home, copy, start } = standIn();
    const name = `bin "$(touch ran)" it's 中`;
    mkdirSync(join(home, name));
    for (const program of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(home, name, program), "#!/bin/sh\n", { mode: 0o755 });
    start(name);
    const env = join(copy, "scratch.env");
    const sourced = spawnSync(TEST_BASH, ["-c", '. "$1"; printf %s "$WENLAN_BIN"', "sh", env], { cwd: home, encoding: "utf8" });
    expect(existsSync(join(home, "ran"))).toBe(false);
    expect(sourced.stdout).toBe(join(home, name));
    const read = spawnSync("python3", ["-c", 'import sys, product_check\nprint(product_check.Setup(sys.argv[1]).env["WENLAN_BIN"])', env],
      { env: { ...process.env, HOME: home, PYTHONPATH: __dirname, PYTHONDONTWRITEBYTECODE: "1" }, encoding: "utf8" });
    expect(read.stdout, read.stderr).toBe(`${join(home, name)}\n`);
  }, 60_000);

  it.skipIf(process.platform === "win32")("finds a table whatever the case of its name, when it seals and before a start", () => {
    const { copy, refused } = standIn();
    mkdirSync(join(copy, "data/memorydb"));
    const db = join(copy, "data/memorydb/origin_memory.db");
    sql("c.execute('create table Memories (source text, url text)')\nc.execute(\"insert into Memories values ('local_files','file:///r/a.md')\")", db);
    rmSync(join(copy, ".sealed"));
    const sealed = spawnSync("python3", [SEAL, "seal", copy], { encoding: "utf8", timeout: 20_000 });
    expect(sealed.status, sealed.stderr).toBe(0);
    expect(sql("print(c.execute('select url from Memories').fetchone()[0])", db)).toBe("None\n");
    sql("c.execute(\"update Memories set url = 'file:///r/a.md'\")", db);
    refused(/rows that reach outside it, in: memories\n/);
  }, 60_000);

  it.skipIf(process.platform === "win32")("starts the daemon with the reranker off, whose download the dead address does not stop", () => {
    const { env, start } = standIn();
    start();
    expect(readFileSync(env, "utf8").split("\n")).toContain("WENLAN_RERANKER_MODE=off");
  }, 60_000);

  // Needs built binaries (WENLAN_BIN_DIR), the embedding model
  // (FASTEMBED_CACHE_DIR) and lsof, so it runs only where both are named.
  const bin = process.env.WENLAN_BIN_DIR;
  const embed = process.env.FASTEMBED_CACHE_DIR;
  const live = it.skipIf(process.platform === "win32" || !bin || !embed || spawnSync("lsof", ["-v"]).error !== undefined);

  // The samples miss what is open only briefly, and the start itself: finding
  // nothing outside does not prove the copy is isolated.
  live("a daemon on a copy of a running one has its data, and a minute of samples sees nothing open outside it", async () => {
    const { home, outside, dataDirs, make } = fixture();
    const setup = join(home, "setup");
    mkdirSync(join(setup, "ai-tools/home"), { recursive: true });
    // The person's data folder is this hand-built setup's.
    for (const dir of dataDirs) {
      rmSync(dir, { recursive: true });
      symlinkSync(join(setup, "data"), dir);
    }
    for (const args of [["model", setup, embed!], ["seal", setup]]) {
      const run = spawnSync("python3", [SEAL, ...args], { env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
      expect(run.status, run.stderr).toBe(0);
    }
    // Only a .jsonl under .claude/projects is read as a transcript.
    const transcript = join(outside, ".claude/projects/p/seal.jsonl");
    mkdirSync(dirname(transcript), { recursive: true });
    writeFileSync(transcript, `${JSON.stringify({ type: "user", message: { content: "OUTSIDE-9c1e is said only in this file" } })}\n`);

    const daemon = (copy: string, ...args: string[]) => spawnSync(TEST_BASH, [DAEMON, copy, ...args], { encoding: "utf8", timeout: 260_000 });
    const start = (copy: string, port: string) => {
      const run = daemon(copy, "--port", port);
      expect(run.status, run.stderr).toBe(0);
    };
    // No kept connection: the copy's daemon is restarted on the same port.
    const api = async (port: string, path: string, body?: object) => (await fetch(`http://127.0.0.1:${port}${path}`, { headers: { connection: "close", "content-type": "application/json" }, ...(body && { method: "POST", body: JSON.stringify(body) }) })).text();
    let copy = "";
    try {
      start(setup, "17975");
      const session = JSON.parse(await api("17975", "/api/sessions", { session: "claude-code:seal-test", transcript_path: transcript })).id as string;
      const lines = `/api/sessions/${session}/lines`;
      expect(await api("17975", lines)).toContain("OUTSIDE-9c1e"); // the daemon does read it
      await api("17975", "/api/memory/store", { content: "KEPT-4b7a: the blue heron nests by the old mill pond every spring.", memory_type: "fact" });
      // Copied while its daemon runs, so the newest rows are still in the log.
      const run = make();
      expect(run.status, run.stderr).toBe(0);
      copy = realpathSync(run.copy());
      expect(daemon(setup, "--stop").status).toBe(0);

      start(copy, "17977");
      expect(await api("17977", "/api/memory/recent")).toContain("KEPT-4b7a");
      expect(await api("17977", lines)).not.toContain("OUTSIDE-9c1e");

      // The system's own files; all else, the program too, must be the copy's.
      const system = /^\/(usr\/(lib|lib64|share)|lib|lib64|etc|proc|sys|dev|System|private\/var\/db)\//;
      const pid = readFileSync(join(copy, "daemon/wenlan-server.pid"), "utf8").split(" ")[0];
      const inside = new Set<string>();
      const elsewhere = new Set<string>();
      const sample = () => new Promise<void>((done) => execFile("lsof", ["-nP", "-p", pid, "-Ftn"], (_error, out) => {
        let type = "";
        for (const line of out.split("\n")) {
          const name = line.slice(1);
          if (line.startsWith("f")) type = "";
          else if (line.startsWith("t")) type = name;
          else if (!line.startsWith("n") || name.endsWith(": FD unavailable")) continue;
          else if (type === "IPv4" || type === "IPv6") {
            if (!name.split("->").every((end) => /^(127\.0\.0\.1|\[::1\]):/.test(end))) elsewhere.add(name);
          } else if (type === "REG" || type === "DIR") {
            if (name === copy || name.startsWith(`${copy}/`)) inside.add(name);
            else if (!system.test(name)) elsewhere.add(name);
          }
        }
        done();
      }));
      for (const until = Date.now() + 60_000; Date.now() < until; await sleep(200)) {
        await Promise.all([
          sample(), api("17977", "/api/memory/search", { query: "heron" }),
          ...["/api/memory/recent", "/api/pages", "/api/activities", "/api/things", "/api/sources", lines].map((path) => api("17977", path)),
          sample(),
        ]);
      }
      expect(inside).toContain(join(copy, "data/memorydb/origin_memory.db")); // the samples do see its files
      expect(inside).toContain(join(copy, "bin/wenlan-server"));
      expect([...elsewhere]).toEqual([]);
      // What the daemon wrote in the copy does not stop the next start.
      expect(daemon(copy, "--stop").status).toBe(0);
      start(copy, "17977");
      expect(await api("17977", "/api/memory/recent")).toContain("KEPT-4b7a");
    } finally {
      daemon(setup, "--stop");
      if (copy) daemon(copy, "--stop");
    }
  }, 600_000);
});
