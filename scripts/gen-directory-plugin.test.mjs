// SPDX-License-Identifier: AGPL-3.0-only
// Run with: node --test scripts/gen-directory-plugin.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { GenError } from "./gen-codex-plugin.mjs";
import { REMOTE_MCP_URL, applyReplaceRuns, directoryViolations, resolverProse, swapResolverFences, transformFile } from "./gen-directory-plugin.mjs";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(repo, "scripts/gen-directory-plugin.mjs");

function tempTree() {
  const root = mkdtempSync(join(tmpdir(), "gen-directory-plugin-"));
  for (const f of ["plugin", "tooling/plugin-agents", "tooling/plugin-directory", "plugin-contract.json", "app/icons/128x128.png"]) {
    mkdirSync(dirname(join(root, f)), { recursive: true });
    cpSync(join(repo, f), join(root, f), { recursive: true });
  }
  return root;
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

test("the resolver fence becomes prose that keeps every variable and step", () => {
  const fence = [
    'raw_args="<the full argument string passed to /wenlan-recall>"',
    'resolved="$("{{WENLAN_SKILLS_DIR}}/wenlan/scripts/resolve-space.sh" --cwd "$PWD" --args "$raw_args")"',
    `space="$(printf '%s\\n' "$resolved" | cut -f1)"`,
    `source_layer="$(printf '%s\\n' "$resolved" | cut -f2)"`,
    `query="$(printf '%s\\n' "$resolved" | cut -f3-)"`,
  ];
  const text = resolverProse(fence, "").join("\n");
  for (const label of ["locked-env", "`arg`", "default-env", "cwd-config", "cwd-repo", "unscoped"]) {
    assert.ok(text.includes(label), label);
  }
  assert.ok(text.includes("/wenlan:recall"));
  assert.match(text, /`space` is the name/);
  assert.match(text, /`source_layer` is the label/);
  assert.match(text, /`query` is\s+the arguments/);
  assert.ok(!text.includes("cwd-repo-new"));
  assert.ok(!text.includes("```"));
});

test("--new-repo-fallback, --arg and extra fence lines carry over", () => {
  const text = swapResolverFences(
    "x.md",
    [
      "  ```bash",
      '  resolved="$("{{WENLAN_SKILLS_DIR}}/wenlan/scripts/resolve-space.sh" --cwd "$PWD" --arg "$a" --new-repo-fallback 2>/dev/null)"',
      `  space="$(printf '%s\\n' "$resolved" | cut -f1)"`,
      '  repo_root="$(git -C "$PWD" rev-parse --show-toplevel)"',
      "  ```",
    ].join("\n"),
  );
  assert.ok(text.includes("cwd-repo-new"));
  assert.ok(text.includes("A Space name the user passed"));
  assert.ok(text.includes('  repo_root="$(git -C "$PWD" rev-parse --show-toplevel)"'));
  assert.ok(!text.includes("resolve-space"));
  for (const line of text.split("\n").filter(Boolean)) assert.ok(line.startsWith("  "), line);
});

test("a replace run that does not match exactly once fails", () => {
  const rule = { file: "a.md", from: ["x"], to: ["y"] };
  assert.throws(() => applyReplaceRuns("a.md", "x\nx", [rule]), GenError);
  assert.throws(() => applyReplaceRuns("a.md", "z", [rule]), GenError);
  assert.equal(applyReplaceRuns("a.md", "x\nz", [rule]), "y\nz");
});

test("skill names and commands use the plugin form, and leftovers fail", () => {
  const out = transformFile("demo/SKILL.md", "---\nname: wenlan-demo\n---\nRun `/wenlan-brief` or `/wenlan-recall`.\n");
  assert.match(out, /^name: demo$/m);
  assert.ok(out.includes("`/wenlan:brief` or `/wenlan:recall`"));
  assert.throws(() => transformFile("demo/SKILL.md", "---\nname: x\n---\nCall mcp__plugin_wenlan_wenlan__brief\n"), GenError);
});

test("setup distinguishes an absent MCP server from disabled or unreachable", () => {
  const source = readFileSync(join(repo, "tooling/plugin-agents/skills/wenlan/references/setup.md"), "utf8");
  const out = transformFile("wenlan/references/setup.md", source);
  assert.match(out, /do not assume .*server is missing/i);
  assert.match(out, /If the local `wenlan` server is absent, ask the person once, then run/);
  assert.match(out, /`plugin:wenlan:wenlan`[^-]*the local server is absent/);
  assert.match(out, /If it is listed but disabled, ask the person to enable it/);
  assert.match(out, /If it is listed and enabled, explain that Claude Code could not reach Wenlan/);
  assert.match(out, /even when the call passes/);
  assert.match(out, /setup --finish`[\s\S]*Run it only after they say yes/);
  assert.doesNotMatch(out, /^wenlan setup --basic|#install-the-runtime/m); // would clear saved settings, or connect tools unasked
  assert.match(out, /any shell you have is not\s+the person's computer/);
  assert.match(out, /do not run connect unless the server is absent/);
  assert.doesNotMatch(out, /Fail: the `wenlan` MCP server is not added/);
});

test("wiki Space prose keeps WENLAN_SPACE ahead of the optional token", () => {
  const source = readFileSync(join(repo, "tooling/plugin-agents/skills/wenlan/references/wiki.md"), "utf8");
  const out = transformFile("wenlan/references/wiki.md", source);
  assert.match(out, /`WENLAN_SPACE` always takes priority/);
  assert.match(out, /keep this priority: `WENLAN_SPACE`, then the\s+`space:<name>` token, then `WENLAN_DEFAULT_SPACE`/);
  assert.doesNotMatch(out, /Space comes from it first when it is there/);
  assert.doesNotMatch(out, /take the Space from the `space:<name>` token instead/);
});

test("--check fails on a forbidden file, a #! file, allowed-tools and a stale file", () => {
  const root = tempTree();
  try {
    assert.equal(run(root, "--check").status, 0);

    writeFileSync(join(root, "tooling/plugin-directory/run.sh"), "echo hi\n");
    let r = run(root, "--check");
    assert.equal(r.status, 1);
    assert.match(r.stderr, /run\.sh: file type not allowed/);
    rmSync(join(root, "tooling/plugin-directory/run.sh"));

    writeFileSync(join(root, "tooling/plugin-directory/notes.md"), "#!/bin/sh\n");
    r = run(root, "--check");
    assert.match(r.stderr, /notes\.md: starts with #!/);
    rmSync(join(root, "tooling/plugin-directory/notes.md"));

    const mcp = join(root, "tooling/plugin-directory/.mcp.json");
    assert.deepEqual(JSON.parse(readFileSync(mcp, "utf8")), { mcpServers: { wenlan: { type: "http", url: REMOTE_MCP_URL } } });
    for (const server of [{ command: "wenlan-mcp" }, { type: "http", url: "http://127.0.0.1:7878/mcp" }, { type: "http", url: REMOTE_MCP_URL, headers: {} }]) {
      writeFileSync(mcp, JSON.stringify({ mcpServers: { wenlan: server } }));
      assert.match(run(root, "--check").stderr, /\.mcp\.json: `wenlan` must be a remote server/);
    }

    const skill = join(root, "tooling/plugin-directory/skills/brief/SKILL.md");
    const original = readFileSync(skill, "utf8");
    writeFileSync(skill, original.replace("---\n", "---\nallowed-tools: Read, Bash\n"));
    r = run(root, "--check");
    assert.match(r.stderr, /brief\/SKILL\.md: allowed-tools beyond/);
    assert.match(r.stderr, /brief\/SKILL\.md is out of date/);

    assert.equal(run(root).status, 0);
    assert.equal(run(root, "--check").status, 0);
    assert.equal(readFileSync(skill, "utf8"), original);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("a Claude skill edit flows through to the directory edition", () => {
  const root = tempTree();
  try {
    const src = join(root, "plugin/skills/recall/SKILL.md");
    writeFileSync(src, `${readFileSync(src, "utf8")}\nA new closing line for the test.\n`);
    assert.equal(run(root, "--check").status, 1);
    assert.equal(run(root).status, 0);
    assert.ok(readFileSync(join(root, "tooling/plugin-directory/skills/recall/SKILL.md"), "utf8").includes("A new closing line for the test."));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
