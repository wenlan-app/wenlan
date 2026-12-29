// @vitest-environment node
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { chmodSync, existsSync, linkSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, statSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { execFile, spawn, spawnSync } from "node:child_process";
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

// The daemon script in the background, a child the test holds: killing it stops its daemon.
function daemonScript(args: string[], env: NodeJS.ProcessEnv = process.env) {
  const script = spawn(TEST_BASH, [DAEMON, ...args], { env });
  let said = "";
  const ended = new Promise<void>((done) => script.once("close", () => done()));
  const ready = new Promise<void>((done) => {
    for (const stream of [script.stdout, script.stderr]) stream.on("data", (data) => { said += data; if (/^ready: /m.test(said)) done(); });
    void ended.then(done);
  });
  const daemon = () => Number(/^started wenlan-server pid (\d+)/m.exec(said)?.[1] ?? 0);
  return { ready, ended, daemon, said: () => said, stop: () => { script.kill(); return ended; } };
}
const alive = (pid: number) => { try { return process.kill(pid, 0); } catch { return false; } };

// A BASH_ENV file under which every bash script notes a signal it sends to a pid that has already exited.
const spy = (dir: string) => {
  const log = join(dir, "signalled-dead");
  writeFileSync(join(dir, "spy.sh"), `: >>"${log}"\nkill() {\n  local p\n  [[ $1 == -0 ]] || for p in "$@"; do builtin kill -0 "$p" 2>/dev/null || echo "$p" >>"${log}"; done\n  builtin kill "$@"\n}\n`);
  return { env: { BASH_ENV: join(dir, "spy.sh") }, noted: () => readFileSync(log, "utf8") };
};

// The folder product-check.sh says it made.
const results = (stdout: string) => /^results: (.*)$/m.exec(stdout)?.[1] ?? "";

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
  const home = realpathSync(mkdtempSync(join(tmpdir(), "real-copy-")));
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
      write(dir, "person.key", "publisher.key", "rulesync/personal.json", "rulesync/settings-hmac.key", "rulesync/checkouts/aa.json", "logs/daemon.log", "memorydb/origin_memory.backup", "memorydb/fastembed_cache/token");
      model(join(dir, "memorydb/fastembed_cache"));
      writeFileSync(join(dir, "shared-spaces.json"), "{}");
      // A write-ahead log database, as the daemon keeps it.
      sql("c.execute('pragma journal_mode=wal')\nc.execute('create table memories (source text, url text)')", join(dir, "memorydb/origin_memory.db"));
      writeFileSync(join(dir, "config.json"), JSON.stringify({ setup_completed: true, ui_language: "zh-TW", space_folders: true, knowledge_path: join(home, "Notes"), sources: [{ id: "s", path: outside }], external_llm_api_key: "x", background_ai_enabled: true }));
    }
    write(join(home, "Notes"), "page.md", "sub/image.png", ".wenlan/state.json", ".wenlan/run.lock", ".git/config", "api.key", "Keychains/login.md", "notes.txt");
    write(home, ".wenlan/pages/not-in-use.md", ".wenlan/specs/plan.md", ".agents/skills/own/SKILL.md", ".claude/rules/own.md", ".codex/auth.json", "Library/Keychains/login.keychain-db");
    write(outside, "secret.md");
    symlinkSync(join(outside, "secret.md"), join(home, "Notes/away.md"));
    const before = [outside, ...dataDirs].map(snapshot);
    const run = make();
    expect([join(home, "copies"), run.copy(), join(run.copy(), ".sealed")].map((path) => statSync(path).mode & 0o077), run.stderr).toEqual([0, 0, 0]);
    expect(run.status, run.stderr).toBe(0);
    expect([outside, ...dataDirs].map(snapshot)).toEqual(before);
    const copy = realpathSync(run.copy());
    expect(files(copy).filter((path) => /-(wal|shm)$/.test(path))).toEqual([]); // the page preview tool refuses a copy with one
    expect(files(copy)).toEqual([
      ".sealed", "ai-tools/home/.agents/skills/own/SKILL.md", "ai-tools/home/.claude/rules/own.md", "copy-summary.txt", "data/config.json",
      ...COPIED.map((path) => `data/memorydb/fastembed_cache/${path}`), "data/memorydb/origin_memory.db",
      "data/pages/.wenlan/state.json", "data/pages/page.md", "data/pages/sub/image.png", "data/rulesync/personal.json",
    ]);
    expect(links(copy)).toEqual([]);
    expect(JSON.parse(readFileSync(join(copy, "data/config.json"), "utf8"))).toEqual({ setup_completed: true, ui_language: "zh-TW", space_folders: true, knowledge_path: join(copy, "data/pages"), background_ai_enabled: false });
    expect(lstatSync(join(copy, "data/config.json")).mode & 0o777).toBe(0o600);
    expect(readFileSync(join(copy, "copy-summary.txt"), "utf8")).toContain("links left out (they lead outside their part, or nowhere): 1\n  data/pages/away.md -> ");
  }, 60_000);

  unix("copies the AI tools' rules and skills and the rules sync, and no login file or link", () => {
    const { home, outside, dataDirs, make } = fixture();
    write(home, ".claude/CLAUDE.md", ".claude/settings.json", ".claude/skills/own/SKILL.md", ".claude/skills/own/.env", ".claude/skills/own/credentials.json", ".claude/skills/own/.git", ".claude/.credentials.json",
      ".agents/skills/shared/SKILL.md", ".codex/auth.json", ".config/muse/auth.json", ".gemini/antigravity/global_workflows/managed.md", ".wenlan/rules/writing.md", ".wenlan/specs/plan.md");
    symlinkSync(join(home, ".agents/skills/shared"), join(home, ".claude/skills/shared")); // one skill, in two tools
    symlinkSync(join(home, ".codex/auth.json"), join(home, ".claude/skills/own/login.md"));
    // Names that hold secrets, in a skill, where every other file is taken.
    write(home, ...[".env.local", ".env.d/prod", ".npmrc", ".netrc", "Server.PEM", "id_rsa", "token.json", "tokenizer.json", "secrets.prod.json", "mcp.json"].map((name) => `.claude/skills/own/${name}`));
    // Out of .agents only AGENTS.md and the skills; out of .codex/agents only .toml files.
    write(home, ".agents/AGENTS.md", ".agents/notes.md", ".agents/plugins/own.json", ".codex/agents/review.toml", ".codex/agents/.env.toml", ".codex/agents/review.bak", ".codex/config.toml");
    symlinkSync(join(home, ".codex/config.toml"), join(home, ".codex/agents/settings.toml"));
    write(outside, "cursor/rules/a.md");
    symlinkSync(join(outside, "cursor"), join(home, ".cursor")); // a tool folder that is itself a link
    for (const dir of dataDirs) {
      write(dir, "rulesync.on", "rulesync/checkouts/aa.json");
      writeFileSync(join(dir, "rulesync/personal.json"), JSON.stringify({ format: 3, state: {
        a: ".gemini/antigravity/global_workflows/managed.md",
        // One settings file that stays behind, one that comes along, one the person deleted.
        personal_settings: { ".codex/config.toml": [{ key: "x" }], ".gemini/settings.json": [{ key: "z" }], ".codex/agents/review.toml": [{ key: "y" }] },
      } }));
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(files(join(run.copy(), "ai-tools/home"))).toEqual([
      ".agents/AGENTS.md", ".agents/skills/shared/SKILL.md", ".claude/CLAUDE.md", ".claude/skills/own/SKILL.md", ".claude/skills/shared/SKILL.md",
      ".codex/agents/review.toml", ".cursor/rules/a.md", ".gemini/antigravity/global_workflows/managed.md", ".wenlan/rules/writing.md",
    ]);
    expect(files(join(run.copy(), "data"))).toEqual(["config.json", "rulesync.on", "rulesync/personal.json"]);
    // A record of a file left behind would read as "removed by the person" in the copy; one they did remove stays.
    expect(JSON.parse(readFileSync(join(run.copy(), "data/rulesync/personal.json"), "utf8"))).toEqual({ format: 3, state: {
      a: ".gemini/antigravity/global_workflows/managed.md", personal_settings: { ".gemini/settings.json": [{ key: "z" }], ".codex/agents/review.toml": [{ key: "y" }] },
    } });
    expect(links(run.copy())).toEqual([]);
  }, 60_000);

  unix("a TERM to real-data-copy.sh removes its half-made folder", async () => {
    const { home } = fixture();
    const bin = join(home, "bin");
    mkdirSync(bin);
    // du holds the copier at its sizes, with the folder half made.
    writeFileSync(join(bin, "du"), `#!/bin/sh\necho $$ >"${home}/pid"\nexec /bin/sleep 60\n`, { mode: 0o755 });
    const dest = join(home, "copies");
    const run = spawn(TEST_BASH, [SCRIPT, "--dest", dest], { env: { ...process.env, HOME: home, PATH: `${bin}:${process.env.PATH}`, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, stdio: "ignore" });
    const exited = new Promise<void>((done) => run.once("exit", () => done()));
    const held = () => existsSync(join(home, "pid")) ? Number(readFileSync(join(home, "pid"), "utf8")) : 0;
    try {
      for (const until = Date.now() + 30_000; Date.now() < until && !held(); ) await sleep(100);
      expect(readdirSync(dest)).toHaveLength(1);
      run.kill("SIGTERM");
      await exited;
      expect(readdirSync(dest)).toEqual([]);
    } finally {
      run.kill("SIGKILL");
      if (held() > 1 && alive(held())) process.kill(held(), "SIGKILL");
    }
  }, 60_000);

  it.skipIf(process.platform !== "darwin")("carries no macOS file lock into the copy", () => {
    const { home, dataDirs, make } = fixture();
    for (const dir of dataDirs) write(dir, "pages/locked.md");
    expect(spawnSync("chflags", ["uchg", join(dataDirs[1], "pages/locked.md")]).status).toBe(0);
    try {
      const run = make();
      expect(run.status, run.stderr).toBe(0);
      expect(spawnSync("stat", ["-f", "%Sf", join(run.copy(), "data/pages/locked.md")], { encoding: "utf8" }).stdout).toBe("-\n");
    } finally {
      spawnSync("chflags", ["-R", "nouchg", home]); // or the test's own cleanup fails
    }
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

  it.skipIf(process.platform === "win32")("seals product-check.sh's fresh setups only after every copy, and removes them at the end", () => {
    const { home } = fixture();
    // Stand-ins that start nothing: the setups are built all the same.
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const embed = join(home, "embed");
    model(embed);
    write(embed, "token");
    const check = (keep: string) => spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin, "--embed-cache", embed], { cwd: home, env: { ...process.env, HOME: home, PRODUCT_CHECK_KEEP: keep }, encoding: "utf8", timeout: 60_000 });
    const gone = check("0");
    expect(readdirSync(join(results(gone.stdout), "setups")), gone.stderr).toEqual([]);
    const run = check("1"); // kept for a closer look, so that they can be read here
    const out = results(run.stdout);
    const setups = readdirSync(join(out, "setups")).sort();
    expect(setups, run.stderr).toEqual([expect.stringMatching(/^fresh\./), expect.stringMatching(/^no-model\./), expect.stringMatching(/^teammate\./)]);
    for (const name of setups) {
      const setup = join(out, "setups", name);
      expect(lstatSync(join(setup, ".sealed")).isFile(), run.stderr).toBe(true);
      expect(links(setup)).toEqual([]);
      const cache = join(setup, "data/memorydb/fastembed_cache");
      if (name.startsWith("no-model.")) expect(existsSync(cache)).toBe(false);
      else expect(files(cache)).toEqual(COPIED);
    }
  }, 60_000);

  it.skipIf(process.platform === "win32")("product-check.sh names a new folder under its one root each run, and takes no --out", () => {
    const { home } = fixture();
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const check = (...args: string[]) => spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin, ...args], { cwd: home, env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
    const before = snapshot(home);
    expect(check("--out", join(home, "out")).stderr).toMatch(/unknown argument: --out/);
    expect(snapshot(home)).toEqual(before);
    const folders = [check(), check()].map((run) => results(run.stdout));
    expect(new Set(folders).size).toBe(2);
    for (const folder of folders) expect(dirname(folder)).toBe(join(realpathSync(home), "wenlan-real-copy/product-check"));
  }, 60_000);

  unix("product-check.sh writes its results through no link", () => {
    const { home, outside } = fixture();
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const elsewhere = join(outside, "elsewhere");
    mkdirSync(elsewhere);
    const refused = (as = home) => {
      const run = spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin], { cwd: home, env: { ...process.env, HOME: as }, encoding: "utf8", timeout: 60_000 });
      expect(run.stderr).toMatch(/must be a real folder/);
      expect(run.status).not.toBe(0);
      expect(readdirSync(elsewhere)).toEqual([]);
    };
    const root = join(home, "wenlan-real-copy");
    for (const at of [root, join(root, "product-check")]) {
      mkdirSync(dirname(at), { recursive: true });
      symlinkSync(elsewhere, at);
      refused();
      unlinkSync(at);
    }
    rmSync(root, { recursive: true });
    const alias = join(outside, "home");
    symlinkSync(home, alias);
    refused(alias);
    expect(existsSync(root)).toBe(false); // the home is a link: refused before anything is made
  }, 60_000);

  unix("product-check.sh makes nothing when the real pages or data are under its own folder", () => {
    const { home, dataDirs } = fixture();
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const inside = join(home, "wenlan-real-copy/mine");
    mkdirSync(inside, { recursive: true });
    const refused = () => {
      const before = snapshot(home);
      const run = spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin], { cwd: home, env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
      expect(run.stderr).toMatch(/refusing: real data is at or under/);
      expect(run.status).not.toBe(0);
      expect(snapshot(home)).toEqual(before);
    };
    for (const dir of dataDirs) writeFileSync(join(dir, "config.json"), JSON.stringify({ knowledge_path: inside }));
    refused(); // the pages folder
    for (const dir of dataDirs) {
      rmSync(dir, { recursive: true });
      symlinkSync(inside, dir);
    }
    refused(); // the data folder
  }, 60_000);

  unix("product-check.sh signals no daemon script that has already exited", () => {
    const { home } = fixture();
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    const dead = spy(home);
    const run = spawnSync(TEST_BASH, [CHECK, "--fresh", "--bin", bin], { cwd: home, env: { ...process.env, ...dead.env, HOME: home }, encoding: "utf8", timeout: 60_000 });
    expect(run.stderr).toMatch(/the scratch daemon did not start/);
    expect(dead.noted()).toBe("");
  }, 60_000);

  unix("real-data-daemon.sh signals no daemon that has already exited", async () => {
    const { home, outside, copy } = standIn();
    const up = join(copy, "daemon/pid");
    writeFileSync(join(home, "bin/wenlan-server"), '#!/bin/sh\necho $$ >"$TMPDIR/pid"\nexec /bin/sleep 30\n', { mode: 0o755 });
    // The daemon answers one health call and dies, before its data root is refused.
    let answered = false;
    const health = createServer((_request, response) => {
      const pid = !answered && existsSync(up) ? Number(readFileSync(up, "utf8")) : 0;
      if (pid > 1) { answered = true; process.kill(pid, "SIGKILL"); }
      response.statusCode = answered ? 200 : 503;
      response.end(JSON.stringify({ data_root: outside, path: outside }));
    });
    await new Promise<void>((done) => health.listen(17975, "127.0.0.1", done));
    const dead = spy(home);
    const script = daemonScript([copy, "--port", "17975"], { ...process.env, ...dead.env, HOME: home, WENLAN_BIN_DIR: join(home, "bin") });
    try {
      await script.ended;
      expect(script.said()).toMatch(/REFUSING: data root/);
      expect(dead.noted()).toBe("");
    } finally {
      await script.stop();
      health.close();
    }
  }, 60_000);

  unix("the seal tool refuses a mode it does not know, and switches nothing off", () => {
    const { home, copy } = standIn();
    const before = snapshot(copy);
    const run = spawnSync("python3", [SEAL, "files", copy], { env: { ...process.env, HOME: home }, encoding: "utf8", timeout: 20_000 });
    expect(run.stderr).toMatch(/unknown mode: files/);
    expect(run.status).not.toBe(0);
    expect(snapshot(copy)).toEqual(before);
  });

  it.skipIf(process.platform === "win32")("product-check.sh removes the copy it made of your setup when it ends, and keeps the rest", () => {
    const { home, outside, dataDirs } = fixture();
    write(outside, "shared");
    chmodSync(join(outside, "shared"), 0o444);
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      sql("c.execute('create table memories (source text, url text)')", join(dir, "memorydb/origin_memory.db"));
      write(dir, "pages/locked/a.md");
      chmodSync(join(dir, "pages/locked"), 0o555); // the copy keeps this, which must not stop the removal
    }
    const older = join(home, "wenlan-real-copy/product-check/20200101-000000-1/setups/your-setup");
    write(older, "kept");
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    // Notes that it was started on a copy that holds the database, and puts a hard
    // link in it: the cleanup must not change that file, only folders.
    writeFileSync(join(bin, "wenlan-server"), `#!/bin/sh\n[ -f "$WENLAN_DATA_DIR/memorydb/origin_memory.db" ] && : >"${home}/saw"\nln "${outside}/shared" "$WENLAN_DATA_DIR/shared"\nexit 1\n`, { mode: 0o755 });
    const run = spawnSync(TEST_BASH, [CHECK, "--your-setup", "--bin", bin], { cwd: home, env: { ...process.env, HOME: home, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, encoding: "utf8", timeout: 60_000 });
    for (const dir of dataDirs) chmodSync(join(dir, "pages/locked"), 0o755); // for the cleanup after the test
    const out = results(run.stdout);
    expect(existsSync(join(home, "saw")), run.stderr).toBe(true);
    expect(existsSync(join(out, "setups/your-setup")), run.stderr).toBe(false);
    expect(readdirSync(out)).toEqual(expect.arrayContaining(["run.log", "scorecard.json", "scorecard.md"]));
    expect(files(older)).toEqual(["kept"]);
    expect(statSync(join(outside, "shared")).mode & 0o777).toBe(0o444);
    expect([out, join(out, "run.log"), join(out, "scorecard.md")].map((path) => statSync(path).mode & 0o077)).toEqual([0, 0, 0]);
  }, 60_000);

  unix("a TERM to product-check.sh stops the copier or the daemon first, then removes the copy", async () => {
    const { home, dataDirs } = fixture();
    for (const dir of dataDirs) mkdirSync(join(dir, "memorydb"));
    const bin = join(home, "bin");
    mkdirSync(bin);
    for (const name of ["wenlan", "wenlan-mcp"]) writeFileSync(join(bin, name), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    // Each stand-in notes a pid and hangs: du holds the copier at work, wenlan-server is a daemon that never answers.
    writeFileSync(join(bin, "du"), `#!/bin/sh\n[ -f "${home}/hold-copier" ] || exec /usr/bin/du "$@"\necho $PPID >"${home}/pid"\nexec /bin/sleep 60\n`, { mode: 0o755 });
    writeFileSync(join(bin, "wenlan-server"), `#!/bin/sh\necho $$ >"${home}/pid"\nexec /bin/sleep 60\n`, { mode: 0o755 });
    const noted = () => existsSync(join(home, "pid")) ? Number(readFileSync(join(home, "pid"), "utf8")) : 0;
    for (const held of ["copier", "daemon"]) {
      rmSync(join(home, "pid"), { force: true });
      if (held === "copier") writeFileSync(join(home, "hold-copier"), "");
      else rmSync(join(home, "hold-copier"));
      // A group of its own, so that nothing it leaves behind outlives the test.
      const check = spawn(TEST_BASH, [CHECK, "--your-setup", "--bin", bin], { cwd: home, env: { ...process.env, HOME: home, PATH: `${bin}:${process.env.PATH}`, WENLAN_REAL_COPY_MIN_FREE_GB: "0" }, detached: true });
      let said = "";
      check.stdout.on("data", (data) => { said += data; });
      check.stderr.resume();
      const exited = new Promise<void>((done) => check.once("exit", () => done()));
      try {
        for (const until = Date.now() + 30_000; Date.now() < until && !noted(); ) await sleep(100);
        const pid = noted();
        expect(alive(pid), held).toBe(true);
        const sent = Date.now();
        check.kill("SIGTERM");
        await exited;
        expect(Date.now() - sent, held).toBeLessThan(30_000); // stopped, not waited out
        expect(alive(pid), held).toBe(false);
        expect(readdirSync(join(results(said), "setups")), held).toEqual([]);
      } finally {
        try { process.kill(-check.pid!, "SIGKILL"); } catch { /* all gone */ }
        if (noted() > 1 && alive(noted())) process.kill(noted(), "SIGKILL");
      }
    }
  }, 120_000);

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

  unix("runs the daemon as its own child, and stops it when the start fails or the script is killed", async () => {
    const { home, outside, copy } = standIn();
    const up = join(copy, "daemon/pid"); // the stand-in writes it once it runs
    writeFileSync(join(home, "bin/wenlan-server"), '#!/bin/sh\necho $$ >"$TMPDIR/pid"\nexec /bin/sleep 30\n', { mode: 0o755 });
    // Answers for a daemon once the stand-in runs, with its data under `root`.
    let root = outside;
    const health = createServer((_request, response) => {
      response.statusCode = existsSync(up) ? 200 : 503;
      response.end(JSON.stringify({ data_root: root, path: join(root, "pages") }));
    });
    await new Promise<void>((done) => health.listen(17975, "127.0.0.1", done));
    const run = () => daemonScript([copy, "--port", "17975"], { ...process.env, HOME: home, WENLAN_BIN_DIR: join(home, "bin") });
    const scripts: ReturnType<typeof run>[] = [];
    try {
      const failed = run();
      scripts.push(failed);
      await failed.ended;
      expect(failed.said()).toMatch(/REFUSING: data root/);
      expect(failed.daemon()).toBeGreaterThan(0);
      expect(alive(failed.daemon())).toBe(false);
      rmSync(up);
      root = join(copy, "data");
      const running = run();
      scripts.push(running);
      await running.ready;
      expect(alive(running.daemon()), running.said()).toBe(true);
      await running.stop();
      expect(alive(running.daemon())).toBe(false);
    } finally {
      await Promise.all(scripts.map((script) => script.stop()));
      health.close();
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
    refused(/rows that reach outside it, in: memories\nMake a new copy with scripts\/real-data-copy\.sh\.\n/);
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

    const scripts: ReturnType<typeof daemonScript>[] = [];
    const start = async (copy: string, port: string) => {
      const script = daemonScript([copy, "--port", port]);
      scripts.push(script);
      await script.ready;
      expect(script.said()).toMatch(/^ready: /m);
      return script;
    };
    // No kept connection: the copy's daemon is restarted on the same port.
    const api = async (port: string, path: string, body?: object) => (await fetch(`http://127.0.0.1:${port}${path}`, { headers: { connection: "close", "content-type": "application/json" }, ...(body && { method: "POST", body: JSON.stringify(body) }) })).text();
    let copy = "";
    try {
      const first = await start(setup, "17975");
      const session = JSON.parse(await api("17975", "/api/sessions", { session: "claude-code:seal-test", transcript_path: transcript })).id as string;
      await api("17975", "/api/memory/store", { content: "KEPT-4b7a: the blue heron nests by the old mill pond every spring.", memory_type: "fact" });
      // Copied while its daemon runs, so the newest rows are still in the log.
      const run = make();
      expect(run.status, run.stderr).toBe(0);
      copy = realpathSync(run.copy());
      await first.stop();
      // Only the person may read a conversation's words over HTTP, so the files say it:
      // the running daemon kept the transcript's path, and the copy keeps the row without it.
      const kept = (db: string) => JSON.parse(sql(`print(json.dumps(c.execute("select transcript_path from agent_sessions where id = ?", (${JSON.stringify(session)},)).fetchall()))`, db));
      const before = kept(join(setup, "data/memorydb/origin_memory.db"));
      expect(before).toHaveLength(1);
      expect([transcript, realpathSync(transcript)]).toContain(before[0][0]);

      const second = await start(copy, "17977");
      expect(await api("17977", "/api/memory/recent")).toContain("KEPT-4b7a");

      // The system's own files; all else, the program too, must be the copy's.
      const system = /^\/(usr\/(lib|lib64|share)|lib|lib64|etc|proc|sys|dev|System|private\/var\/db)\//;
      const pid = `${second.daemon()}`;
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
          ...["/api/memory/recent", "/api/pages", "/api/activities", "/api/things", "/api/sources"].map((path) => api("17977", path)),
          sample(),
        ]);
      }
      expect(inside).toContain(join(copy, "data/memorydb/origin_memory.db")); // the samples do see its files
      expect(inside).toContain(join(copy, "bin/wenlan-server"));
      expect([...elsewhere]).toEqual([]);
      // What the daemon wrote in the copy does not stop the next start.
      await second.stop();
      expect(alive(second.daemon())).toBe(false);
      expect(kept(join(copy, "data/memorydb/origin_memory.db"))).toEqual([[null]]);
      await start(copy, "17977");
      expect(await api("17977", "/api/memory/recent")).toContain("KEPT-4b7a");
    } finally {
      await Promise.all(scripts.map((script) => script.stop()));
    }
  }, 600_000);
});
