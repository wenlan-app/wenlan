// @vitest-environment node
import { mkdtempSync, mkdirSync, writeFileSync, symlinkSync, chmodSync, lstatSync, readdirSync, readlinkSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { spawnSync } from "node:child_process";
import { describe, expect, it } from "vitest";

const script = resolve(__dirname, "real-setup-shapes.py");

describe("real-setup-shapes", () => {
  it("reports structural facts without exposing names or bodies, and leaves the home unchanged", () => {
    const root = mkdtempSync(join(tmpdir(), "zzsecret-test-"));
    const home = join(root, "zzsecret-home");
    const put = (relative: string, body: string | Buffer) => {
      const path = join(home, relative);
      mkdirSync(resolve(path, ".."), { recursive: true });
      writeFileSync(path, body);
    };
    const snapshot = (path: string): unknown => {
      const st = lstatSync(path);
      return [st.mode, st.size, st.mtimeMs, st.isSymbolicLink() ? readlinkSync(path) : null,
        st.isDirectory() ? readdirSync(path).sort().map(n => [n, snapshot(join(path, n))]) : null];
    };
    try {
      put(".claude/CLAUDE.md", `# BODYSECRET 漢字\r\n${"x".repeat(610)}\r\n<!-- BODYSECRET -->\r\n`);
      mkdirSync(join(home, ".codex"), { recursive: true });
      symlinkSync("zzsecret-missing", join(home, ".codex/AGENTS.md"));
      const skill = ".claude/skills/zzsecret-skill";
      put(`${skill}/SKILL.md`, `---\nname: BODYSECRET\ndescription: >-\n  BODYSECRET first\n  BODYSECRET second\n${["version", "author", "license", "model", "tools", "context", "agent", "homepage", "repository", "metadata", "zzsecret-key"].map(k => `${k}: BODYSECRET`).join("\n")}\n---\nBODYSECRET\n`);
      put(`${skill}/zzsecret-file.zzsecret-extension`, "BODYSECRET");
      put(".codex/skills/zzsecret-skill/SKILL.md", "---\ndescription: BODYSECRET different\n---\nBODYSECRET");
      put(".claude/skills/zzsecret-no-skill/zzsecret-file.txt", "BODYSECRET");
      mkdirSync(join(home, ".claude/skills/zzsecret-empty/zzsecret-nested"), { recursive: true });
      mkdirSync(join(home, ".claude/skills/.zzsecret-dot"), { recursive: true });
      put(".claude/skills/zzsecret-deep/zzsecret-1/zzsecret-2/zzsecret-3/zzsecret-4/zzsecret-5/zzsecret-bin", Buffer.from("BODYSECRET\0"));
      put(".claude/skills/zzsecret-deep/zzsecret-script.sh", "BODYSECRET");
      chmodSync(join(home, ".claude/skills/zzsecret-deep/zzsecret-script.sh"), 0o755);
      symlinkSync("zzsecret-missing", join(home, ".claude/skills/zzsecret-dead"));
      symlinkSync("zzsecret-no-skill/zzsecret-file.txt", join(home, ".claude/skills/zzsecret-link"));
      put("../zzsecret-elsewhere/SKILL.md", "---\ndescription: BODYSECRET\n---\nBODYSECRET");
      symlinkSync(join(root, "zzsecret-elsewhere"), join(home, ".claude/skills/zzsecret-outside"));
      const before = snapshot(home);
      const run = spawnSync("python3", [script, home], { encoding: "utf8", env: { ...process.env, HOME: root } });
      expect(run.status, run.stderr).toBe(0);
      expect(run.stdout).toContain("block-folded");
      expect(run.stdout).toContain("other-keys=1");
      expect(run.stdout).toContain("other=1");
      expect(run.stdout).toContain("kind=dead-link");
      expect(run.stdout).toContain("kind=link-file");
      expect(run.stdout).toContain("longest-line=610");
      expect(run.stdout).toContain("cross-tool names=1 identical=0 different=1 unavailable=0");
      expect(run.stdout).toContain("kind=link-outside dot=0 files=0");
      expect(run.stdout + run.stderr).not.toMatch(/zzsecret|BODYSECRET/);
      expect(snapshot(home)).toEqual(before);
      const refused = spawnSync("python3", [script, home], { encoding: "utf8", env: { ...process.env, HOME: home } });
      expect(refused.status).toBe(2);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
