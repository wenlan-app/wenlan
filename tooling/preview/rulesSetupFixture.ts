// SPDX-License-Identifier: AGPL-3.0-only
import type {
  AdoptedSkillUpdate, PullbackCard, PullbackDecision, RulesAdoptionPlan,
  RulesReviewItem, RulesSetupStatus, RulesSyncReport, TeamRulesHostProposal, TeamRulesReceived, TeamRulesShared, TeamSkillsShared, ToolRulesDelivery,
} from "../../app/ui/lib/tauri";
import { createOwnerRulesFixture, HOSTED_SKILLS_TEAM_STATUS, HOSTED_TEAM_STATUS, hostedLockableRules, LOCKS_TEAM_STATUS, hostedTeamRules, hostedTeamSkills, ownerOffers, ownerOwnChange, teammateReceivedRules, teammateReceivedSkills } from "./rulesOwnerFixture";

export const rulesSetupStates = [
  { id: "synced", label: "In sync" },
  { id: "owner", label: "Real-shape setup" },
  { id: "ownerclear", label: "Real-shape setup · nothing waiting" },
  { id: "ownerskills", label: "Real-shape setup · Skills page" },
  { id: "ownerwait", label: "Real-shape setup · rules wait on a skill" },
  { id: "owneroffers", label: "Team owner · teammates offer changes" },
  { id: "ownerlocks", label: "Team owner · lock and unlock team rules" },
  { id: "teammate", label: "Teammate · team rules received" },
  { id: "teammatesyncoff", label: "Teammate · team rules received, tool sync off" },
  { id: "teammateunreachable", label: "Teammate · a team server not reached" },
  { id: "teammatelocked", label: "Teammate · locked team rules received" },
  { id: "ownerteamskills", label: "Team owner · skills shared with the team" },
  { id: "teammateskills", label: "Teammate · team skills received" },
  { id: "teammateskillssyncoff", label: "Teammate · team skills received, tool sync off" },
  { id: "scope", label: "Rule-line review" },
  { id: "conflict", label: "Conflict review" },
  { id: "moves", label: "Tool-only line moves" },
  { id: "merged", label: "All review items" },
  { id: "personal", label: "AI-proposed rule change" },
  { id: "web", label: "Web app suggestions" },
  { id: "readwhenneeded", label: "Read-when-needed rule" },
  { id: "heading", label: "Old How I work heading" },
  { id: "removed", label: "Rule file removed or linked" },
  { id: "unreadable", label: "Saved rules can't be read" },
  { id: "skipped1", label: "Rule change skips one tool" },
  { id: "skipped2", label: "Rule change skips two tools" },
  { id: "held", label: "Rules file unreadable or holds a key" },
  { id: "skill", label: "New skill version" },
  { id: "adopt", label: "Bring in" },
  { id: "adoptpointed", label: "Bring in · pointed files" },
  { id: "restore", label: "Restore" },
  { id: "setting", label: "A tool changed one setting" },
  { id: "skilldelivery", label: "A saved skill for a tool added later" },
  { id: "off", label: "Setup off" },
] as const;
export type RulesSetupState = typeof rulesSetupStates[number]["id"];

const tools: ToolRulesDelivery[] = [
  { id: "claude-code", display_name: "Claude Code", connected: true, method: "file", state: "delivered", rule_count: 12 },
  { id: "codex", display_name: "Codex", connected: true, method: "file", state: "delivered", rule_count: 12 },
  { id: "cursor", display_name: "Cursor", connected: true, method: "file", state: "delivered", rule_count: 12 },
  { id: "opencode", display_name: "OpenCode", connected: true, method: "file", state: "delivered", rule_count: 12 },
  { id: "gemini-cli", display_name: "Gemini CLI", connected: true, method: "file", state: "delivered", rule_count: 12 },
];

const cursor = { id: "cursor", name: "Cursor" };
const codex = { id: "codex", name: "Codex" };
const gemini = { id: "gemini-cli", name: "Gemini CLI" };

const scope: PullbackCard = {
  id: "scope-preview",
  kind: "scope",
  files: [".cursor/rules/wenlan.mdc"],
  diff: "--- .cursor/rules/wenlan.mdc\n+++ .cursor/rules/wenlan.mdc\n@@ -1,1 +1,1 @@\n-Run tests before committing.\n+Run tests before committing and stop if they fail.\n",
  reason: "Kept for this tool. Share across tools?",
  reason_code: "scope_edit",
};
const conflict: PullbackCard = {
  id: "conflict-preview",
  kind: "conflict",
  files: [".cursor/commands/release.md"],
  diff: "--- .cursor/commands/release.md\n+++ .cursor/commands/release.md\n@@ -1,1 +1,1 @@\n-List merged pull requests.\n+Group merged pull requests by type.\n",
  reason: "Cursor changed the release command after delivery.",
  reason_code: "personal_file_edit",
};

// A line added above the shared rules: keeping it in one tool moves it below them.
const moves: PullbackCard = {
  id: "moves-preview",
  kind: "conflict",
  files: [".cursor/rules/wenlan.mdc"],
  diff: "--- .cursor/rules/wenlan.mdc\n+++ .cursor/rules/wenlan.mdc\n@@ -1,0 +1,1 @@\n+Answer in short paragraphs.\n",
  reason: "Cursor changed its rules after delivery.",
};

const settings = {
  token: "preview-settings",
  files: [{ path: ".codex/config.toml", added: 2, removed: 0, tool: codex,
    diff: "+++ .codex/config.toml\n+[mcp_servers.calendar]\n+command = \"calendar-server\"" }],
};

const adoption: RulesAdoptionPlan = {
  settings,
  token: "preview-adoption",
  rule_sources: ["~/notes/team-rules.md"],
  tools: [
    { name: "Claude Code", rule_files: 1, skills: 5, other_files: 0 },
    { name: "Codex", rule_files: 1, skills: 5, other_files: 2 },
    { name: "Cursor", rule_files: 1, skills: 0, other_files: 1 },
  ],
  files: [
    { path: ".cursor/rules/wenlan.mdc", added: 1, removed: 1, diff: scope.diff, text_diff: { kind: "file_text" }, tool: cursor },
    { path: ".codex/skills/release-notes/SKILL.md", added: 1, removed: 1, tool: codex,
      diff: "--- .codex/skills/release-notes/SKILL.md\n+++ .codex/skills/release-notes/SKILL.md\n@@ -1,1 +1,1 @@\n-Write a release summary.\n+Write a short release summary.\n",
      text_diff: { kind: "file_text" } },
    { path: ".gemini/skills", added: 0, removed: 0, diff: "Skipped. The skills directory is reached through a symlink.",
      tool: gemini, notice_codes: ["linked_skills_root"] },
  ],
  skipped_files: [".gemini/skills"],
  skipped_tools: ["Skipped OpenCode because its tool folder is absent."],
  skipped_tool_codes: [{ code: "tool_missing", tools: ["OpenCode"] }],
  skills: [
    { path: ".codex/skills/release-notes", tool: codex, outcome: "plain_copy",
      byte_copy_reason: "Cannot preserve the native skill during rendering.", byte_copy_reason_code: "skill_byte_copy" },
    { path: ".gemini/skills", tool: gemini, outcome: "skipped",
      reason: "The skills directory is reached through a symlink.", reason_code: "linked_skills_root" },
  ],
  notes: ["Skipped OpenCode because its tool folder is absent."],
  note_codes: [{ code: "tool_missing", tools: ["OpenCode"] }],
};
// Bring in that follows rule lines pointing to files (UX-SKILL-29): one file
// becomes a read-when-needed item; the others are skip rows, each with the
// reason the daemon gives, and their lines stay as written.
const claude = { id: "claude-code", name: "Claude Code" };
const pointedSkip = (path: string, code: string, reason: string) => ({
  path, added: 0, removed: 0, notice_codes: [code],
  diff: `Not brought in: ${reason}, so the line pointing to it stays as written.\n`,
});
const pointedSkips = [
  pointedSkip(".agents/rules/release.md", "pointed_file_missing", "the pointed file is missing"),
  pointedSkip(".agents/rules/deploy.md", "pointed_file_link", "the pointed file is a link or sits in a linked folder"),
  pointedSkip(".agents/rules/style-guide.md", "pointed_file_too_large", "the pointed file is larger than 64 KiB"),
  pointedSkip(".agents/rules/api.md", "pointed_file_key", "the pointed file holds text that looks like a key"),
  pointedSkip(".claude/notes.md", "pointed_file_name_taken", "another pointed file has the same name"),
];
// The daemon writes a home path as ~/…; the preview hides it as a token.
const pointedText = "Show the test output.\n\n- Link the run in the description.\n- Attach the log from ~/ci/last-run.txt.\n- Say what was not checked.\n";
const pointedAdoption: RulesAdoptionPlan = {
  token: "preview-adoption-pointed",
  tools: [
    { name: "Claude Code", rule_files: 1, skills: 0, other_files: 0 },
    { name: "Codex", rule_files: 1, skills: 0, other_files: 0 },
  ],
  files: [
    { path: ".claude/CLAUDE.md", added: 4, removed: 1, tool: claude, text_diff: { kind: "file_text" },
      diff: "--- .claude/CLAUDE.md\n+++ .claude/CLAUDE.md\n@@ -3,1 +3,0 @@\n-Before opening a pull request: read `rules/pr-proof.md`\n"
        + "@@ -9,0 +9,4 @@\n+\n+## Read when needed\n+\n+- Before opening a pull request, read ~/.wenlan/rules/pr-proof.md\n" },
    { path: ".codex/AGENTS.md", added: 4, removed: 1, tool: codex, text_diff: { kind: "file_text" },
      diff: "--- .codex/AGENTS.md\n+++ .codex/AGENTS.md\n@@ -3,1 +3,0 @@\n-Before opening a pull request: read `rules/pr-proof.md`\n"
        + "@@ -7,0 +7,4 @@\n+\n+## Read when needed\n+\n+- Before opening a pull request, read ~/.wenlan/rules/pr-proof.md\n" },
    { path: ".wenlan/rules/pr-proof.md", added: 7, removed: 0, text_diff: { kind: "file_text" },
      diff: `--- .wenlan/rules/pr-proof.md\n+++ .wenlan/rules/pr-proof.md\n@@ -0,0 +1,7 @@\n+<!-- managed by Wenlan: edit on the Rules page -->\n+\n${
        pointedText.trimEnd().split("\n").map((line) => `+${line}`).join("\n")}\n` },
    ...pointedSkips,
  ],
  skipped_files: pointedSkips.map(({ path }) => path),
  read_when_needed: [{ name: "pr-proof", when: "Before opening a pull request", path: ".wenlan/rules/pr-proof.md", text: pointedText }],
  skills: [],
};
const updates: AdoptedSkillUpdate[] = [
  { name: "release-notes", upstream: { kind: "npm", package: "example-release-notes", version: "1.0.0", directory: "" }, status: { state: "available", revision: "1.1.0" } },
];
const report: RulesSyncReport = { written: [], blocked: [], proposals: [], message: "" };

// Fixture mutations change only this page's in-memory state.
export function createRulesSetupFixture() {
  const resolved = new Set<string>();
  let adoptionChanged: boolean | undefined;
  const owner = createOwnerRulesFixture();
  const ownerWait = createOwnerRulesFixture({ skillWait: true });
  let received: TeamRulesReceived | undefined;
  let offers: TeamRulesHostProposal[] | undefined;
  let hosted: TeamRulesShared | undefined;
  let hostedSkills: TeamSkillsShared | undefined;
  return (command: string, args: Record<string, unknown> | undefined, state: string | null): unknown => {
    if (state === "owner" || state === "ownerclear" || state === "ownerskills") return owner(command, args, state === "ownerclear");
    if (state === "ownerwait") return ownerWait(command, args, false);
    if (state === "owneroffers") {
      // The team owner's computer: an answer changes only this page's copy.
      if (command === "team_status") return HOSTED_TEAM_STATUS;
      if (command === "team_rules_shared") return hosted ??= hostedTeamRules();
      if (command === "team_rules_proposals") return offers ??= [...ownerOffers(), ownerOwnChange()];
      if (command === "team_rules_decide") {
        const current = offers ??= [...ownerOffers(), ownerOwnChange()];
        const offer = current.find((item) => item.id === args?.id);
        if (!offer) throw new Error(`HTTP POST /api/team/rules/proposals/x/decision returned 404: ${JSON.stringify({ error: "That change is no longer waiting." })}`);
        offers = current.filter((item) => item !== offer);
        if (args?.accept) {
          const team: TeamRulesShared = hosted ??= hostedTeamRules();
          hosted = { ...team, scopes: team.scopes.map((scope) => scope.space === offer.space ? { ...scope, markdown: offer.markdown, head: `head-${offer.id}` } : scope) };
        }
        return { space: offer.space, accepted: !!args?.accept };
      }
      return owner(command, args, true);
    }
    if (state === "ownerlocks") {
      // The team owner's computer (UX-RULE-SHARE-8): a lock or an unlock changes only this page's copy.
      const team = (): TeamRulesShared => hosted ??= hostedLockableRules();
      if (command === "team_status") return LOCKS_TEAM_STATUS;
      if (command === "team_rules_shared") return team();
      if (command === "team_rules_proposals") return [];
      if (command === "team_rules_lock" || command === "team_rules_unlock") {
        const lock = command === "team_rules_lock";
        const at = new Date().toISOString();
        const page = team().scopes.find((scope) => scope.space === args?.space);
        const was = [...page?.locked ?? [], ...page?.inactive ?? []].find((item) => item.heading === args?.heading);
        // As the team server: the lock the page saw is the lock there now, or nothing changes.
        if ((was?.at ?? "") !== args?.undo) throw new Error(JSON.stringify({ error: "Someone else locked or unlocked this rule since you last saw it, so nothing changed.", code: "changed_since" }));
        hosted = { ...team(), scopes: team().scopes.map((scope) => scope !== page ? scope : { ...scope,
          inactive: (scope.inactive ?? []).filter((item) => item.heading !== args?.heading),
          locked: [...(scope.locked ?? []).filter((item) => item.heading !== args?.heading),
            ...lock ? [{ heading: String(args?.heading), reason: args?.reason as "safety" | "permissions", by: "Sam", at }] : []] }) };
        return { space: args?.space, heading: args?.heading, locked: lock, reason: lock ? args?.reason : undefined, at: lock ? at : undefined, was: was?.reason };
      }
      return owner(command, args, true);
    }
    if (state === "ownerteamskills") {
      // The team owner's Skills page (UX-SKILL-SHARE-3): a share or stop changes only this page's copy.
      const team = () => hostedSkills ??= hostedTeamSkills();
      if (command === "team_status") return HOSTED_SKILLS_TEAM_STATUS;
      if (command === "team_skills_shared") return team();
      if (command === "team_skills_share") {
        const name = String(args?.name);
        const space = String(args?.space);
        const row = team().skills.find((item) => item.name === name);
        if (name === "verify-agent-handoffs") throw new Error(`HTTP POST /api/team/skills/share returned 422: ${JSON.stringify({ error: "kept for one tool", code: "one_tool_only" })}`);
        hostedSkills = { ...team(), skills: [...team().skills.filter((item) => item.name !== name), { name, space, revision: "r9" }] };
        return { name, space, outcome: row ? "updated" : "shared" };
      }
      if (command === "team_skills_decide") {
        const offer = (team().offers ?? []).find((item) => item.id === args?.id);
        if (!offer) throw new Error(`HTTP POST /api/team/skills/offers/${String(args?.id)}/decision returned 404: ${JSON.stringify({ error: "No change with that ID is waiting." })}`);
        hostedSkills = { ...team(), offers: (team().offers ?? []).filter((item) => item.id !== offer.id) };
        return { name: offer.name, space: offer.space, accepted: args?.accept === true };
      }
      if (command === "team_skills_unshare") {
        hostedSkills = { ...team(), skills: team().skills.filter((item) => item.name !== args?.name) };
        return { name: args?.name, space: "everyone", outcome: "stopped" };
      }
      return owner(command, args, true);
    }
    if (state === "teammateskills" || state === "teammateskillssyncoff") {
      const first = () => teammateReceivedSkills({ toolSyncOff: state === "teammateskillssyncoff" });
      if (command === "team_rules_received") return received ??= first();
      if (command === "team_rules_everywhere") {
        const current: TeamRulesReceived = received ??= first();
        received = { ...current, teams: current.teams.map((team) => team.url === args?.team ? { ...team, everywhere_off: !args?.on } : team) };
        return { team: received.teams.find((team) => team.url === args?.team)?.team ?? null, url: args?.team, on: !!args?.on };
      }
      return owner(command, args, true);
    }
    if (state === "teammate" || state === "teammatesyncoff" || state === "teammateunreachable" || state === "teammatelocked") {
      // A teammate's computer: the switch changes only this page's copy.
      const locked = state === "teammatelocked";
      const first = () => teammateReceivedRules({ toolSyncOff: state === "teammatesyncoff", unreachable: state === "teammateunreachable", locked });
      if (command === "team_rules_received") return received ??= first();
      if (command === "team_rules_everywhere") {
        const current: TeamRulesReceived = received ??= first();
        received = { ...current, teams: current.teams.map((team) => team.url === args?.team ? { ...team, everywhere_off: !args?.on } : team) };
        return { team: received.teams.find((team) => team.url === args?.team)?.team ?? null, url: args?.team, on: !!args?.on, tool_sync_off: state === "teammatesyncoff" || undefined,
          locked_stay: locked && args?.team === "https://fixture.example.test" ? 1 : undefined };
      }
      return owner(command, args, true);
    }
    const cards = (state === "merged" ? [scope, conflict] : state === "scope" ? [scope]
      : state === "conflict" ? [conflict] : state === "moves" ? [moves] : []).filter((card) => !resolved.has(card.id));
    const reviewTools = Object.fromEntries(cards.map((card) => [card.files[0], cursor]));
    const items: RulesReviewItem[] = cards.map((card) => ({
      id: card.id, kind: "tool_edit", card,
      answers: card.kind === "scope" ? ["tool_only", "all_tools"] : ["tool_only", "all_tools", "revert"],
    }));
    if (state === "merged") {
      reviewTools["preview-proposal"] = codex;
      items.push({
        id: "preview-proposal", kind: "skill_proposal", answers: ["tool_only", "all_tools", "dismiss"],
        proposal: { id: "preview-proposal", name: "summarize", origin: { kind: "tool", tool: "codex" },
          scope: { kind: "shared" }, files: [{ path: "SKILL.md", text: "Summarize the changes before publishing." }] },
      }, { id: "preview-update", kind: "skill_update", update: updates[0], answers: ["dismiss"] },
      { id: "preview-settings", kind: "settings", plan: settings, answers: ["all_tools"] });
    }
    if (state === "personal" && !resolved.has("preview-personal")) {
      items.push({ id: "preview-personal", kind: "personal_plan", answers: [], plan: {
        id: "preview-personal", proposer: "codex", blocked_tools: [], changes: [{ diff:
          "--- shared\n+++ shared\n@@ -1,1 +1,2 @@\n-- For Chinese-language work, use Traditional Chinese unless asked otherwise.\n+- Reply in the language I write in; for Chinese, match the script I use.\n+- Say the one thing that matters first, in a few short lines.\n" }],
      } });
    }
    if ((state === "skipped1" || state === "skipped2") && !resolved.has("preview-skipped")) {
      const skipped = [{ tool: "codexcli", reason: "This rules file holds text that looks like a key, so Wenlan doesn’t change it. Take the key out, then sync again.", reason_code: "rule_file_credential" }];
      if (state === "skipped2") skipped.push({ tool: "cursor", reason: "This rules file can’t be read, so Wenlan doesn’t change it. Make it a regular file you can open, then sync again.", reason_code: "rule_file_unreadable" });
      items.push({ id: "preview-skipped", kind: "personal_plan", answers: [], plan: {
        id: "preview-skipped", proposer: "claude-code", blocked_tools: [], skipped_tools: skipped, changes: [{
          layer: { kind: "shared" }, affected_tools: ["claudecode", "opencode", "geminicli"], diff:
          "--- shared\n+++ shared\n@@ -1,1 +1,2 @@\n-- Write commit messages in plain words.\n+- Write commit messages in plain words, one line each.\n" }],
      } });
    }
    if (state === "heading" && !resolved.has("preview-heading")) {
      items.push({ id: "preview-heading", kind: "personal_plan", answers: [], plan: {
        id: "preview-heading", proposer: null, blocked_tools: [], removes_heading: true, changes: [{ diff:
          "--- shared\n+++ shared\n@@ -2,0 +3,1 @@\n+- Run the tests before calling a change done.\n@@ -5,2 +6,0 @@\n-## How I work\n-- Run the tests before calling a change done.\n" }],
      } });
    }
    if (state === "setting" && !resolved.has("preview-setting")) {
      const path = "~/.claude.json";
      const server = (version: string) => `MCP server docs = {"command":"npx","args":["-y","@acme/docs@${version}"]}`;
      reviewTools[path] = { id: "claude-code", name: "Claude Code" };
      items.push({ id: "preview-setting", kind: "tool_edit", answers: ["tool_only", "all_tools"], card: {
        id: "preview-setting", kind: "conflict", files: [path], reason: "A managed personal setting changed.", reason_code: "personal_file_edit",
        setting: { kind: "mcp", name: "docs", change: "changed", also_to: ["Codex", "Cursor"] },
        diff: `--- ${path}\n+++ ${path}\n@@ -2,1 +2,1 @@\n-${server("1.2.0")}\n+${server("1.3.0")}\nAll-tools delivery\n  ~/.codex/config.toml\n+${server("1.3.0")}\n  ~/.cursor/mcp.json\n+${server("1.3.0")}\n`,
      } });
    }
    if (state === "skilldelivery" && !resolved.has("preview-delivery")) {
      reviewTools["preview-delivery"] = cursor;
      items.push({ id: "preview-delivery", kind: "skill_proposal", answers: ["tool_only", "dismiss"], proposal: {
        id: "preview-delivery", name: "release-notes", origin: { kind: "delivery", tool: "cursor" }, scope: { kind: "tool", tool: "cursor" }, files: [] } });
    }
    if (state === "removed") {
      const removed: PullbackCard = { id: "preview-removed", kind: "conflict", files: [".codex/AGENTS.md"],
        reason: "This file was removed outside Wenlan.", reason_code: "rule_file_removed",
        diff: "--- .codex/AGENTS.md\n+++ .codex/AGENTS.md\n@@ -1,2 +0,0 @@\n-- Act on a clear request and carry it through.\n-- Read the source before claiming how it works.\n" };
      if (!resolved.has(removed.id)) {
        reviewTools[removed.files[0]] = codex;
        items.push({ id: removed.id, kind: "tool_edit", card: removed, answers: ["tool_only", "revert"] });
      }
    }
    if (state === "web") {
      const all = ["claudecode", "codexcli", "cursor", "opencode", "geminicli"];
      if (!resolved.has("preview-web-rules")) items.push({ id: "preview-web-rules", kind: "personal_plan", answers: [], plan: {
        id: "preview-web-rules", proposer: "Muse", base_changed: true, blocked_tools: [], changes: [{
          layer: { kind: "shared" }, affected_tools: all, diff:
          "--- shared\n+++ shared\n@@ -1,1 +1,2 @@\n-- Write commit messages in plain words.\n+- Write commit messages in plain words, one line each.\n+- Name the screen you changed in the pull request title.\n" }],
      } });
      if (!resolved.has("preview-web-skill")) items.push({
        id: "preview-web-skill", kind: "skill_proposal", answers: ["all_tools", "dismiss"],
        proposal: { id: "preview-web-skill", name: "release-notes", origin: { kind: "agent", agent: "Muse" },
          scope: { kind: "shared" }, reaches_tools: ["claude-code", "codex", "cursor", "opencode", "gemini-cli"],
          files: [{ path: "SKILL.md", text: null, diff:
            "--- SKILL.md\n+++ SKILL.md\n@@ -4,2 +4,3 @@\n-Write the notes as a bullet list.\n+Write the notes as a short bullet list, newest first.\n+Leave out internal refactors nobody can see.\n-Link each change.\n+Link each change to its pull request.\n" }] },
      });
    }
    if (state === "readwhenneeded") {
      const doc = "When: Before opening a pull request\nOnly: codexcli, cursor\n\nShow the test run and a screenshot of the changed screen.\n";
      const lines = doc.trimEnd().split("\n");
      if (!resolved.has("preview-rwn-add")) items.push({ id: "preview-rwn-add", kind: "personal_plan", answers: [], plan: {
        id: "preview-rwn-add", proposer: "claude-code", blocked_tools: [], changes: [{
          layer: { kind: "read_when_needed", name: "pr-proof" }, before: "", after: doc, affected_tools: ["codexcli", "cursor"],
          diff: `--- read-when-needed\n+++ read-when-needed\n@@ -0,0 +1,${lines.length} @@\n${lines.map((line) => `+${line}`).join("\n")}\n` }],
      } });
      if (!resolved.has("preview-rwn-remove")) items.push({ id: "preview-rwn-remove", kind: "personal_plan", answers: [], plan: {
        id: "preview-rwn-remove", proposer: "codex", blocked_tools: [], changes: [{
          layer: { kind: "read_when_needed", name: "release-notes" }, affected_tools: ["claudecode", "codexcli", "cursor"],
          before: "When: Before writing release notes\n\nGroup changes by what a person sees.\n", after: "",
          diff: "--- read-when-needed\n+++ read-when-needed\n@@ -1,3 +0,0 @@\n-When: Before writing release notes\n-\n-Group changes by what a person sees.\n" }],
      } });
      const bodyPath = "/Users/preview/.wenlan/rules/release-notes.md";
      if (!resolved.has("preview-rwn-edit")) {
        items.push({ id: "preview-rwn-edit", kind: "tool_edit", answers: ["all_tools", "revert"], card: {
          id: "preview-rwn-edit", kind: "conflict", files: [bodyPath], reason_code: "read_when_needed_edit",
          reason: "This rule's text was edited in its file.",
          diff: `--- ${bodyPath}\n+++ ${bodyPath}\n@@ -3,1 +3,1 @@\n-Group changes by what a person sees.\n+Group changes by what a person sees, newest first.\n` } });
      }
    }
    const adopted = adoptionChanged ?? (state !== "adopt" && state !== "adoptpointed" && state !== "off");
    switch (command) {
      case "rules_setup_status": {
        if (state === "unreadable") return { enabled: true, adopted: false, can_adopt: false, can_restore: false,
          in_sync: false, proposals: [], review_tools: {}, tools: [],
          notice_codes: [{ code: "saved_rules_unreadable", path: "/Users/preview/Library/Application Support/wenlan/rulesync" }] } satisfies RulesSetupStatus;
        const status: RulesSetupStatus = {
          enabled: state !== null && state !== "off",
          adopted,
          can_adopt: true,
          can_restore: adopted,
          in_sync: adopted && cards.length === 0 && state !== "merged" && state !== "removed",
          // As the daemon says: a card, a skill review, a settings change or a
          // held or removed file waits for the person, never for a sync.
          sync_needed: false,
          proposals: cards,
          review_tools: reviewTools,
          last_checked_at: adopted ? 1795266000 : undefined,
          tools: tools.map((tool) => {
            const reason = state === "held" ? (tool.id === "codex" ? "rule_file_unreadable" as const
                : tool.id === "cursor" ? "rule_file_credential" as const : undefined)
              : state !== "removed" ? undefined
              : tool.id === "codex" && !resolved.has("preview-removed") ? "rule_file_removed" as const
              : tool.id === "gemini-cli" ? "rule_file_linked" as const : undefined;
            return { id: tool.id, name: tool.display_name,
              state: !adopted || tool.id === "opencode" ? "not_managed"
                : reason || (cards.length && tool.id === "cursor") ? "needs_review" : "up_to_date",
              counts: { rules: 12, skills: 5, commands: 3, subagents: 2, mcp: 1 },
              ...(reason ? { reason_code: reason } : {}),
            };
          }),
        };
        return status;
      }
      case "rules_setup_personal_overview":
        if (state === "unreadable") throw new Error("saved rules can't be read");
        return adopted ? {
        shared: "# AGENTS.md\n\n## Working together\n\n- Act on a clear request and carry it through.\n- Ask only when missing information changes a costly decision.\n\n## Evidence\n\n- Read the source before claiming how it works.\n- Verify the change where it matters.\n",
        tools: [{ tool: "claude-code", text: "\n- Keep replies short.\n" }],
        read_when_needed: [
          { name: "pr-proof", when: "Before opening a pull request", only: ["codexcli", "cursor"], path: "/Users/preview/.wenlan/rules/pr-proof.md",
            body: "Show the test run and a screenshot of the changed screen.\n\n- Link the run in the description.\n- Say what was not checked.\n" },
          { name: "release-notes", when: "Before writing release notes", only: [], path: "/Users/preview/.wenlan/rules/release-notes.md",
            body: "Group changes by what a person sees.\n" },
        ],
      } : { shared: "", tools: [] };
      case "rules_setup_review_list": return { items: items.filter((item) => !resolved.has(item.id)), review_tools: reviewTools };
      case "rules_setup_skill_review": {
        const request = args?.request as { id: string; action: string };
        const item = items.find((item) => item.id === request.id);
        if (request.action === "preview" && item?.kind === "skill_proposal") return {
          status: "review_preview", proposal: item.proposal,
          delivery: { token: "preview-skill", files: [{ after: { permissions: "0600" } }], blocked: [] },
        };
        resolved.add(request.id);
        return { status: request.action === "accept" ? "saved" : "dismissed", delivery: report };
      }
      case "rules_setup_settings_apply":
        resolved.add("preview-settings");
        return report;
      case "rules_setup_dismiss_update":
        resolved.add("preview-update");
        return null;
      case "rules_setup_skill_updates": return state === "skill" ? updates : [];
      case "rules_setup_review_preview": {
        const decision = args?.decision as PullbackDecision;
        const proposal = cards.find((card) => card.id === decision.id);
        if (!proposal) throw new Error("Fixture proposal is gone");
        const code = decision.action === "revert" ? "restore_review"
          : proposal.kind === "scope" ? (decision.action === "all_tools" ? "share_rule" : "keep_rule")
          : (decision.action === "tool_only" ? "personal_only" : "personal_share");
        const moved = proposal.id === moves.id && decision.action === "tool_only";
        return { diff: proposal.diff, plan: proposal.reason,
          plan_codes: moved ? [{ code: "keep_rule" }, { code: "tool_only_moves_lines" }] : [{ code }] };
      }
      case "rules_setup_review":
        resolved.add((args?.decision as PullbackDecision).id);
        return report;
      case "rules_setup_adopt_preview":
        return adopted ? { token: adoption.token, files: [], skills: [] }
          : state === "adoptpointed" ? pointedAdoption : adoption;
      case "rules_setup_adopt":
        adoptionChanged = true;
        return report;
      case "rules_setup_use_shared_again_preview":
        return adoption;
      case "rules_setup_use_shared_again":
        return report;
      case "rules_setup_restore":
        adoptionChanged = false;
        return report;
      case "rules_setup_sync": return report;
      case "rules_setup_apply_personal_plan":
      case "rules_setup_decline_page_merge":
        resolved.add(args?.planId as string);
        return null;
      case "list_space_rules_suggestions": return state ? [] : undefined;
      case "get_rules_delivery": return state ? { tools } : undefined;
      default: return undefined;
    }
  };
}

export const rulesSetupInvoke = createRulesSetupFixture();
