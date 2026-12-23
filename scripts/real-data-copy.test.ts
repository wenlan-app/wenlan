// @vitest-environment node
import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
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
      write(dir, "person.key", "publisher.key", "rulesync/personal.json", "checkouts/aa.json", "logs/daemon.log", "memorydb/origin_memory.backup", "memorydb/fastembed_cache/blobs/abc");
      writeFileSync(join(dir, "shared-spaces.json"), "{}");
      mkdirSync(join(dir, "memorydb/fastembed_cache/snapshots"));
      symlinkSync("../blobs/abc", join(dir, "memorydb/fastembed_cache/snapshots/model.onnx")); // as the model cache links its files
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
      "data/memorydb/fastembed_cache/blobs/abc", "data/memorydb/fastembed_cache/snapshots/model.onnx", "data/memorydb/origin_memory.db",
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
      expect(run.stderr).toMatch(/destination is inside real data/);
    }
    expect(snapshot(outside)).toEqual(before);
  }, 60_000);

  unix("copies the model cache even through a link, and keeps no copy whose model reference is not a commit id", () => {
    const { home, outside, dataDirs, make } = fixture();
    write(outside, "blobs/abc");
    mkdirSync(join(outside, "refs"));
    writeFileSync(join(outside, "refs/main"), "738cad1c");
    for (const dir of dataDirs) {
      mkdirSync(join(dir, "memorydb"));
      symlinkSync(outside, join(dir, "memorydb/fastembed_cache"));
    }
    const run = make();
    expect(run.status, run.stderr).toBe(0);
    expect(files(join(run.copy(), "data/memorydb/fastembed_cache"))).toEqual(["blobs/abc", "refs/main"]);
    writeFileSync(join(outside, "refs/main"), join(home, "elsewhere"));
    const refused = make(join(home, "other"));
    expect(refused.status).not.toBe(0);
    expect(refused.stderr).toMatch(/not a model commit id/);
    expect(readdirSync(join(home, "other"))).toEqual([]);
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

  it.skipIf(process.platform === "win32")("starts no daemon on a copy that was never sealed, or has changed since", () => {
    const { home, outside } = fixture();
    const copy = join(home, "copy");
    mkdirSync(join(copy, "data"), { recursive: true });
    mkdirSync(join(copy, "ai-tools/home"), { recursive: true });
    // No binaries there, so a copy that passes the check still starts nothing.
    const start = (bin = "none") => spawnSync(TEST_BASH, [DAEMON, copy, "--port", "17975"], { env: { ...process.env, HOME: home, WENLAN_BIN_DIR: join(home, bin) }, encoding: "utf8", timeout: 20_000 });
    const unsealed = start();
    expect(unsealed.status).not.toBe(0);
    expect(unsealed.stderr).toMatch(/has no \.sealed/);
    writeFileSync(join(home, "mark"), "");
    symlinkSync(join(home, "mark"), join(copy, ".sealed"));
    expect(start().stderr).toMatch(/has no \.sealed/);
    rmSync(join(copy, ".sealed"));
    writeFileSync(join(copy, ".sealed"), "");
    expect(start().stderr).toMatch(/missing \S*wenlan-server/);
    // A stand-in that only says what it was started with.
    mkdirSync(join(home, "bin"));
    for (const name of ["wenlan", "wenlan-server", "wenlan-mcp"]) writeFileSync(join(home, "bin", name), '#!/bin/sh\nenv > "$TMPDIR/env"\n', { mode: 0o755 });
    const env = join(copy, "daemon/env");
    const refused = (why: RegExp) => {
      expect(start("bin").stderr).toMatch(why);
      expect(existsSync(env), String(why)).toBe(false);
    };
    const config = join(copy, "data/config.json");
    writeFileSync(config, JSON.stringify({ pending_knowledge_path: join(copy, "data/next") }));
    refused(/a pages folder move is waiting/);
    writeFileSync(config, JSON.stringify({ knowledge_path: outside }));
    refused(/name a folder outside it/);
    rmSync(config);
    const ref = join(copy, "data/memorydb/fastembed_cache/models--a/refs/main");
    mkdirSync(dirname(ref), { recursive: true });
    writeFileSync(ref, outside);
    refused(/not a model commit id/);
    writeFileSync(ref, "738cad1c");
    symlinkSync(outside, join(copy, "data/pages"));
    refused(/the copy holds links/);
    unlinkSync(join(copy, "data/pages"));
    start("bin");
    const got = readFileSync(env, "utf8").split("\n");
    expect(got).toContain(`HF_HOME=${join(realpathSync(copy), "data/memorydb/fastembed_cache")}`);
    expect(got).toContain("HF_HUB_OFFLINE=1");
    expect(got).toContain("HF_ENDPOINT=http://127.0.0.1:0");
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
    for (const args of [["add", setup, "data/memorydb/fastembed_cache", embed!], ["seal", setup]]) {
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

      // The program itself and the system's own files; all else must be the copy's.
      const program = realpathSync(join(bin!, "wenlan-server"));
      const system = /^\/(usr\/(lib|lib64|share)|lib|lib64|etc|proc|sys|dev|System|private\/var\/db)\//;
      const pid = readFileSync(join(copy, "daemon/wenlan-server.pid"), "utf8");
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
            else if (name !== program && !system.test(name)) elsewhere.add(name);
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
