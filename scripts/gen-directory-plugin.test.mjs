// SPDX-License-Identifier: AGPL-3.0-only
// Run with: node --test scripts/gen-directory-plugin.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { CONNECTION_NAME, REMOTE_MCP_URL, SKILLS, directoryViolations } from "./gen-directory-plugin.mjs";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(repo, "scripts/gen-directory-plugin.mjs");
const skillFile = (root, name) => join(root, `tooling/plugin-directory/skills/${name}/SKILL.md`);

function withTree(body) {
  const root = mkdtempSync(join(tmpdir(), "gen-directory-plugin-"));
  try {
    for (const f of ["plugin/.claude-plugin/plugin.json", "tooling/plugin-directory", "app/icons/icon.png", "docs/assets/readme-demo.png"]) {
      mkdirSync(dirname(join(root, f)), { recursive: true });
      cpSync(join(repo, f), join(root, f), { recursive: true });
    }
    body(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const run = (root, ...args) => spawnSync(process.execPath, [script, "--root", root, ...args], { encoding: "utf8" });

test("the remote address is the one the Wenlan app uses", () => {
  const rust = readFileSync(join(repo, "crates/wenlan-remote-link/src/remote_relay.rs"), "utf8");
  assert.equal(REMOTE_MCP_URL, `${rust.match(/RELAY_ORIGIN: &str = "([^"]+)"/)[1]}/mcp`);
});

test("the committed tree is current and follows the directory rules", () => {
  const r = spawnSync(process.execPath, [script, "--check"], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(directoryViolations(repo), []);
});

test("UX-CLOUD-7: the connection name differs from the regular plugin's, so neither replaces the other", () => {
  const names = (f) => Object.keys(JSON.parse(readFileSync(join(repo, f), "utf8")).mcpServers);
  assert.deepEqual(names("tooling/plugin-directory/.mcp.json"), [CONNECTION_NAME]);
  assert.ok(!names("plugin/.mcp.json").includes(CONNECTION_NAME));
  for (const name of SKILLS) assert.ok(readFileSync(skillFile(repo, name), "utf8").includes(`\`${CONNECTION_NAME}\``), name);
});

test("every tool the skills call is one the connector offers", () => {
  const rust = readFileSync(join(repo, "crates/wenlan-mcp/src/tools.rs"), "utf8");
  const offered = rust.match(/not available in the web-write profile\. Allowed tools: ([^.]+)\./)[1].split(", ");
  const tools = new Set([...rust.matchAll(/pub async fn ([a-z_]+)_impl\(/g)].map((m) => m[1]));
  assert.ok(tools.has("list_pending_revisions"));
  for (const name of SKILLS) {
    const text = readFileSync(skillFile(repo, name), "utf8");
    assert.match(text, new RegExp(`^---\nname: ${name}\n`));
    for (const [, word] of text.matchAll(/`([a-z_]+)`/g)) {
      if (tools.has(word)) assert.ok(offered.includes(word), `${name}: ${word}`);
    }
  }
});

test("--check refuses a command, library rules, another plugin and a missing skill", () => {
  const cases = [
    ["```bash\nls\n```", /code block/],
    ["Run `wenlan background on`.", /command/],
    ["Call `read_space_rules`.", /rules or skills/],
    ["Use claude plugin install x.", /another plugin/],
    ["Read ~/.wenlan/spaces.toml.", /local Wenlan path/],
  ];
  withTree((root) => {
    const skill = skillFile(root, "brief");
    const original = readFileSync(skill, "utf8");
    assert.equal(run(root, "--check").status, 0);
    for (const [line, expected] of cases) {
      appendFileSync(skill, `\n${line}\n`);
      const r = run(root, "--check");
      assert.equal(r.status, 1, line);
      assert.match(r.stderr, expected);
      writeFileSync(skill, original);
    }
    rmSync(skill);
    assert.match(run(root, "--check").stderr, /brief\/SKILL\.md: missing/);
  });
});

test("--check fails on a forbidden file, a #! file, a local server, allowed-tools and a stale file", () => {
  withTree((root) => {
    const at = (f) => join(root, "tooling/plugin-directory", f);
    writeFileSync(at("run.sh"), "echo hi\n");
    assert.match(run(root, "--check").stderr, /run\.sh: file type not allowed/);
    rmSync(at("run.sh"));

    writeFileSync(at("notes.md"), "#!/bin/sh\n");
    const r = run(root, "--check");
    assert.match(r.stderr, /notes\.md: starts with #!/);
    assert.match(r.stderr, /notes\.md does not belong here/);
    rmSync(at("notes.md"));

    for (const server of [{ command: "wenlan-mcp" }, { type: "http", url: "http://127.0.0.1:7878/mcp" }, { type: "http", url: REMOTE_MCP_URL, headers: {} }]) {
      writeFileSync(at(".mcp.json"), JSON.stringify({ mcpServers: { wenlan: server } }));
      assert.match(run(root, "--check").stderr, /\.mcp\.json: `wenlan` must be a remote server/);
    }
    assert.match(run(root, "--check").stderr, /\.mcp\.json is out of date/);

    const skill = skillFile(root, "brief");
    const original = readFileSync(skill, "utf8");
    writeFileSync(skill, original.replace("---\n", "---\nallowed-tools: Read, Bash\n"));
    assert.match(run(root, "--check").stderr, /brief\/SKILL\.md: allowed-tools beyond/);
    writeFileSync(skill, original);

    assert.equal(run(root).status, 0);
    assert.equal(run(root, "--check").status, 0);
  });
});

test("the listing page shows a picture that ships with it, and says the app is needed", () => {
  const base = join(repo, "tooling/plugin-directory");
  const readme = readFileSync(join(base, "README.md"), "utf8");
  const [, picture] = readme.match(/!\[[^\]]+\]\(([^)]+)\)/);
  assert.deepEqual([...readFileSync(join(base, picture)).subarray(1, 4)], [...Buffer.from("PNG")]);
  assert.match(readme, /You need the free Wenlan app/);
  assert.match(readme, /Already set up Wenlan in Claude Code\? You don't need this plugin there\./);
});

test("the listing has our icon: the manifest names a picture that ships", () => {
  const base = join(repo, "tooling/plugin-directory");
  const { icon } = JSON.parse(readFileSync(join(base, ".claude-plugin/plugin.json"), "utf8"));
  assert.match(icon, /^\.\//);
  assert.deepEqual([...readFileSync(join(base, icon)).subarray(1, 4)], [...Buffer.from("PNG")]);
});

test("every shortcut tells a person without Wenlan where to get the app", () => {
  for (const name of SKILLS) assert.match(readFileSync(skillFile(repo, name), "utf8"), /free\s+Wenlan\s+app\s+from\s+<https:\/\/wenlan\.app>/, name);
});
