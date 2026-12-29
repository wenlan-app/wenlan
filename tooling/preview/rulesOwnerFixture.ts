// SPDX-License-Identifier: AGPL-3.0-only
// A setup shaped like a real one (the maintainer's, with every line made up):
// eight managed tools, three of them stuck, an AI tool's seven-part plan whose
// "Also does" puts back the Codex rules file, which (like the daemon) skips
// Muse Code while its removed rules file waits for an answer, a move of page
// rules that skips Muse Code too, a new skill whose shared version replaces
// Cursor's own,
// twenty Spaces with rules drawn from pages, 55 shared rules in seven groups
// plus an empty General, 32 rules kept for one tool, and the Skills page's
// side: 37 skills, three with new versions (two that can update, acpx from
// npm that comes without can_update, so Skip only), a tool's edit of harness-retro, a command
// Claude Code deleted (a tool's edit of a command is answered on Skills too), and two
// skills on the computer that Wenlan doesn't hold yet.
import type {
  HeldSkill, InstalledSkill, LocalSkill, Page, PersonalRulePlan, RulesReviewItem, RulesReviewList, RulesSetupStatus,
  SkillLine, SkillUpdatePlan, SpaceRulesSuggestion, TeamRulesHostProposal, TeamRulesReceived, TeamRulesShared, TeamSkillsShared, ToolRulesDelivery,
} from "../../app/ui/lib/tauri";

const TOOLS = [
  ["claude-code", "Claude Code"], ["codex", "Codex"], ["copilot-cli", "GitHub Copilot CLI"], ["cursor", "Cursor"],
  ["gemini-cli", "Gemini CLI"], ["antigravity", "Antigravity"], ["opencode", "OpenCode"], ["muse-code", "Muse Code"],
] as const;

const counts = { rules: 87, skills: 37, commands: 4, subagents: 2, mcp: 1 };
const reviewTools = {
  ".claude/skills/harness-retro/SKILL.md": { id: "claude-code", name: "Claude Code" },
  ".claude/commands/standup.md": { id: "claude-code", name: "Claude Code" },
  ".codex/AGENTS.md": { id: "codex", name: "Codex" },
  ".muse/AGENTS.md": { id: "muse-code", name: "Muse Code" },
  "owner-ship": { id: "claude-code", name: "Claude Code" },
};

const bullets = (prefix: string, count: number) =>
  Array.from({ length: count }, (_, index) => `- ${prefix} ${index + 1}.`).join("\n");

/** The seven groups every tool gets (55 rules) and a General with no rule in it. */
export const OWNER_GROUPS = [
  ["Working together", 6], ["Evidence and verification", 8], ["Delegation", 8], ["Integration and autonomy", 9],
  ["Skills and continuity", 7], ["Communication", 6], ["On-demand procedures", 11],
] as const;
const SHARED = `# AGENTS.md\n\n## General\n\n${
  OWNER_GROUPS.map(([heading, count]) => `## ${heading}\n\n${bullets(`${heading}: rule`, count)}\n`).join("\n")}`;
/** Each tool's own lines: 12 + 5 + 9 + 6 = 32. */
export const OWNER_TOOL_RULES = [["claude-code", 12], ["codex", 5], ["gemini-cli", 9], ["muse-code", 6]] as const;

const sharedAfter = SHARED
  .replace("- Working together: rule 1.", "- Finish what you were asked to do.")
  .replace("- Delegation: rule 2.", "- Hand off a task with its full context.")
  .replace("- Communication: rule 3.", "- Say the main point first.");

/** The tools the shared rules reach: every managed tool but Muse Code, whose
 *  removed rules file waits for an answer, so the daemon skips it. */
const SHARED_REACH = ["claudecode", "codexcli", "copilotcli", "cursor", "geminicli", "antigravity-ide", "opencode"];
const MUSE_SKIPPED = { tool: "musecode", reason: "This rules file was removed outside Wenlan.", reason_code: "rule_file_removed" };

/** Read-when-needed rules as a person writes them: a When line, then the steps. */
const READ_WHEN_NEEDED = [
  ["pr-proof", "Before you say a PR works", "Run the narrow test; attach screenshots."],
  ["release-notes", "Before writing release notes", "Lead with what people will notice."],
  ["ui-verification", "Before changing or claiming completion for visible UI, check every changed screen at 400 and 1600 px in both themes", "Shoot each screen at 400 and 1600 px."],
  ["data-copy", "Before testing on real data", "Work on a copy, not the real folders."],
] as const;

/** The plan an AI tool proposed: seven parts, and Apply also puts back the Codex file. */
export const OWNER_PLAN: PersonalRulePlan = {
  id: "owner-plan",
  proposer: "claude-code",
  blocked_tools: [],
  skipped_tools: [MUSE_SKIPPED],
  needs_steps: true,
  changes: [
    { layer: { kind: "shared" }, before: SHARED, after: sharedAfter, affected_tools: SHARED_REACH,
      diff: "--- shared\n+++ shared\n@@ -9,1 +9,1 @@\n-- Working together: rule 1.\n+- Finish what you were asked to do.\n"
        + "@@ -28,1 +28,1 @@\n-- Delegation: rule 2.\n+- Hand off a task with its full context.\n"
        + "@@ -55,1 +55,1 @@\n-- Communication: rule 3.\n+- Say the main point first.\n" },
    { layer: { kind: "tool", tool: "claudecode" }, affected_tools: ["claudecode"],
      diff: "--- claude-code\n+++ claude-code\n@@ -1,1 +1,1 @@\n-- Claude Code: rule 1.\n+- Keep replies under twenty lines.\n" },
    { layer: { kind: "tool", tool: "codexcli" }, affected_tools: ["codexcli"],
      diff: "--- codex\n+++ codex\n@@ -1,1 +1,1 @@\n-- Codex: rule 1.\n+- Run the narrow test first.\n" },
    ...READ_WHEN_NEEDED.map(([name, when, steps]) => ({
      layer: { kind: "read_when_needed" as const, name }, affected_tools: ["claudecode", "codexcli"], before: "",
      after: `When: ${when}\n\n${steps}\n`,
      diff: `--- read-when-needed\n+++ read-when-needed\n@@ -0,0 +1,3 @@\n+When: ${when}\n+\n+${steps}\n`,
    })),
  ],
  also_does: [{ tool: "codexcli", kind: "put_back_removed_file", reason_code: "rule_file_removed",
    line: "Codex: puts back .codex/AGENTS.md (it was removed outside Wenlan)" }],
};

/** The move of two page rules into the shared rules: Muse Code needs review
 *  first, so it skips Muse Code and still reaches the other tools. */
const MOVE: PersonalRulePlan = {
  id: "owner-move", proposer: null, blocked_tools: [],
  skipped_tools: [MUSE_SKIPPED],
  page_merge: { rule_count: 2, excludes_space_only: true, excluded: [] },
  changes: [{ layer: { kind: "shared" }, diff: "--- shared\n+++ shared\n@@ -1,0 +1,2 @@\n+- Page rule one.\n+- Page rule two.\n" }],
};

/** `skillWait`: the plan also skips Claude Code until its new skill is answered. */
function reviewItems(skillWait: boolean): RulesReviewItem[] {
  const plan = skillWait ? { ...OWNER_PLAN, skipped_tools: [...OWNER_PLAN.skipped_tools ?? [],
    { tool: "claudecode", reason: "Claude Code has a new skill waiting for an answer." }] } : OWNER_PLAN;
  return [
    { id: "owner-plan", kind: "personal_plan", answers: [], plan },
    { id: "owner-retro", kind: "tool_edit", answers: ["tool_only", "all_tools", "revert"], card: {
      id: "owner-retro", kind: "conflict", files: [".claude/skills/harness-retro/SKILL.md"], reason_code: "personal_file_edit",
      reason: "Claude Code changed this skill after delivery.",
      diff: "--- SKILL.md\n+++ SKILL.md\n@@ -3,1 +3,1 @@\n-List what went wrong.\n+List what went wrong and the one fix to try next.\n" } },
    { id: "owner-standup", kind: "tool_edit", answers: ["tool_only", "all_tools", "revert"], card: {
      id: "owner-standup", kind: "conflict", files: [".claude/commands/standup.md"], removed: [".claude/commands/standup.md"], reason_code: "personal_file_edit",
      reason: "Claude Code changed this command after delivery.",
      diff: "--- standup.md\n+++ standup.md\n@@ -1,3 +0,0 @@\n-# Standup\n-\n-Say what changed since yesterday.\n" } },
    { id: "owner-codex-gone", kind: "tool_edit", answers: ["tool_only", "revert"], card: {
      id: "owner-codex-gone", kind: "conflict", files: [".codex/AGENTS.md"], reason_code: "rule_file_removed",
      reason: "This file was removed outside Wenlan.", diff: "--- .codex/AGENTS.md\n+++ .codex/AGENTS.md\n@@ -1,1 +0,0 @@\n-- Codex: rule 1.\n" } },
    { id: "owner-muse-gone", kind: "tool_edit", answers: ["tool_only", "revert"], card: {
      id: "owner-muse-gone", kind: "conflict", files: [".muse/AGENTS.md"], reason_code: "rule_file_removed",
      reason: "This file was removed outside Wenlan.", diff: "--- .muse/AGENTS.md\n+++ .muse/AGENTS.md\n@@ -1,1 +0,0 @@\n-- Muse Code: rule 1.\n" } },
    { id: "owner-ship", kind: "skill_proposal", answers: ["tool_only", "all_tools", "dismiss"], proposal: {
      id: "owner-ship", name: "ship", origin: { kind: "tool", tool: "claude-code" }, scope: { kind: "shared" },
      files: [{ path: "SKILL.md", text: "---\nname: ship\ndescription: Checks the branch, runs the tests, opens the PR. Stops if a test fails.\n---\n\n# Ship\n\n1. Check the branch is up to date.\n2. Run the tests.\n3. Open the pull request.\n" }] } },
    { id: "owner-move", kind: "personal_plan", answers: [], plan: MOVE },
    ...OWNER_UPDATES.map((item): RulesReviewItem => ({ ...item, kind: "skill_update", answers: ["dismiss"] })),
  ];
}

const SPACE_NAMES = ["writing", "Wenlan", "research", "harness", "teaching", "garden", "travel", "finance", "health", "reading",
  "cooking", "music", "photos", "home", "family", "work-notes", "talks", "papers", "hiring", "support"];
const SPACE_RULES = [
  "Keep each answer short and plain.", "Ask before deleting anything.", "Name the page a fact came from.",
  "Write dates as YYYY-MM-DD.", "Prefer one clear example.", "Say when something is a guess.",
  "Put the decision first, the reasons after.", "Leave drafts in the drafts folder.", "Use the names people use here.",
];
/** writing's style guide holds rules of its own. */
const GUIDE_RULES = [
  "Use plain words over jargon.", "Keep paragraphs to three sentences.", "Write headings as statements.",
  "Spell out numbers under ten.", "Link the source on first mention.", "Cut words that add nothing.",
  "Use active voice.", "End with the next step.", "Read it aloud once.",
];
/** A Space's notes page, as people title them ("Work notes", "Writing notes"). */
const notesTitle = (space: string) => {
  const words = space.replace(/-/g, " ");
  return `${words[0].toUpperCase()}${words.slice(1)}${/notes$/i.test(words) ? "" : " notes"}`;
};
const line = (space: string, index: number): SkillLine => {
  // writing's later rules come from its style guide: two sources, each named once.
  const guide = space === "writing" && index >= 9;
  const text = guide ? GUIDE_RULES[(index - 9) % GUIDE_RULES.length] : SPACE_RULES[index % SPACE_RULES.length];
  // As real Spaces hold: a decision and a pitfall among the rules, and two
  // lines of writing's that hold in every Space.
  return {
    id: `${space}-${index}`, kind: index === 2 ? "decision" : index === 3 ? "pitfall" : "rule", text,
    ...(space === "writing" && index < 2 ? { general: true } : {}),
    source_page_id: guide ? `page-${space}-guide` : `page-${space}`, source_page_title: guide ? "Style guide" : notesTitle(space),
    source_revision: 1, source_revision_at: 1794211200, source_quote: text,
  };
};
/** Twenty Spaces with rules the AI drew from their pages; writing has 18. */
export const OWNER_SPACES: SpaceRulesSuggestion[] = SPACE_NAMES.map((name, index) => ({
  space_id: `space-${name}`, space_name: name,
  lines: Array.from({ length: name === "writing" ? 18 : (index % 6) + 1 }, (_, at) => line(name, at)),
}));

/** The skills the person holds: they belong on Skills, never on Rules.
 *  35 come from the adopted setup (29 kept for every tool, 5 for one tool, one
 *  for two) and two were installed from a skills source, so the page counts
 *  37. Like the maintainer's disk, two kept for every tool did not reach them
 *  all: orca-cli is in Claude Code and Codex, orchestration only in Codex. The
 *  page lists each by where it is on disk: every tool 29, one tool 6, some 2. */
const EVERY_SKILLS = [
  "acpx", "brainstorming", "changelog", "code-review", "commit-message", "debugging", "deep-research", "design-critique",
  "docs-writer", "e2e-testing", "eval-runner", "find-skills", "git-worktrees", "handoff", "i18n-check", "issue-triage",
  "orca-cli", "orchestration", "plan-review", "pr-proof", "react-patterns", "refactor", "release-notes", "screenshot-review",
  "security-review", "simplify", "tdd", "ux-copy", "writing-plans",
] as const;
const TOOL_SKILLS = [
  ["claude-code", "harness-retro"], ["claude-code", "hooks-setup"], ["claude-code", "subagent-design"],
  ["codex", "codex-review"], ["gemini-cli", "gemini-search"],
] as const;
const describe = (name: string) => `Use when the work calls for ${name.replace(/-/g, " ")}.`;
/** The managed tools, by Wenlan's tool ids, as the daemon lists them. */
const MANAGED = ["claudecode", "codexcli", "copilotcli", "cursor", "geminicli", "antigravity-ide", "opencode", "musecode"];
const TARGET: Readonly<Record<string, string>> = { "claude-code": "claudecode", codex: "codexcli", "gemini-cli": "geminicli" };
const SKILL_ROOT: Readonly<Record<string, string>> = {
  claudecode: ".claude/skills", codexcli: ".agents/skills", copilotcli: ".copilot/skills", cursor: ".cursor/skills",
  geminicli: ".gemini/skills", "antigravity-ide": ".gemini/config/skills", opencode: ".config/opencode/skills", musecode: ".config/muse/skills",
};
/** Kept for every tool but on disk in only some of them. */
const PARTLY: Readonly<Record<string, string[]>> = { "orca-cli": ["claudecode", "codexcli"], orchestration: ["codexcli"] };
export const OWNER_SKILLS: HeldSkill[] = [
  ...EVERY_SKILLS.map((name): HeldSkill => ({ name, description: describe(name), store: "personal", scope: { kind: "every" }, delivered: PARTLY[name] ?? MANAGED })),
  ...TOOL_SKILLS.map(([tool, name]): HeldSkill => ({ name, description: describe(name), store: "personal", scope: { kind: "tools", tools: [tool] }, delivered: [TARGET[tool]] })),
  // Kept for two tools, not all of them.
  { name: "verify-agent-handoffs", description: describe("verify-agent-handoffs"), store: "personal", scope: { kind: "tools", tools: ["claude-code", "codex"] }, delivered: ["claudecode", "codexcli"] },
];
const installed = (name: string, source: string, description: string): InstalledSkill => ({
  name, source, skillId: name, repoPath: `skills/${name}`, commit: "4f1c2a9e0b7d", hash: "sha256-preview", verdict: "pass",
  scope: { kind: "all" }, description, installedAt: 1794211200, updatedAt: 1794211200, additions: "",
});
/** Installed from a skills source; Wenlan can remove these. */
const OWNER_INSTALLED: InstalledSkill[] = [
  installed("frontend-design", "anthropics/skills", "Builds distinctive, production-grade web pages."),
  installed("webapp-testing", "anthropics/skills", "Tests a local web app in a real browser."),
];
/** The skills kept in one tool: their folders are still the tool's own, so
 *  the scan of the tools' folders lists them too (a real setup: 32 of 38). */
const HELD_IN_ONE_TOOL: LocalSkill[] = TOOL_SKILLS.map(([tool, name]) => ({
  name, path: `~/.${tool === "claude-code" ? "claude" : tool === "codex" ? "agents" : "gemini"}/skills/${name}`, tool: TARGET[tool], description: describe(name),
}));
/** Skill folders in the tools that Wenlan does not hold yet. */
const OWNER_LOCAL: LocalSkill[] = [
  { name: "last30days", path: "~/.claude/skills/last30days", tool: "claudecode", description: "Summarizes what changed in the last 30 days." },
  { name: "remotion-best-practices", path: "~/.claude/skills/remotion-best-practices", tool: "claudecode", description: "Best practices for Remotion videos." },
];

/** Three adopted skills have new versions: orca-cli and orchestration can be
 *  taken; acpx (from npm) comes without can_update, so it can only be
 *  skipped. The page keys Update on can_update alone, never on the source. */
const OWNER_UPDATES = [
  { id: "owner-update-orca", update: { name: "orca-cli", upstream: { kind: "github", repository: "orca-dev/orca", directory: "skills/orca-cli", revision: "v1.4.0" },
    status: { state: "available", revision: "v1.6.0" } }, can_update: true },
  { id: "owner-update-orchestration", update: { name: "orchestration", upstream: { kind: "github", repository: "agent-skills/orchestration", directory: "" },
    status: { state: "available", revision: "9c41e07d2b5a8f31" } }, can_update: true },
  { id: "owner-update-acpx", update: { name: "acpx", upstream: { kind: "npm", package: "acpx", version: "0.14.0", directory: "skills/acpx" },
    status: { state: "available", revision: "0.23.0" } } },
] satisfies Omit<Extract<RulesReviewItem, { kind: "skill_update" }>, "kind" | "answers">[];
const ALL_TOOL_NAMES = TOOLS.map(([, name]) => name);
// As the daemon sends them: a changed text file with its lines, an added file by name only.
const UPDATE_PLANS: Record<string, Omit<SkillUpdatePlan, "id" | "token">> = {
  "owner-update-orca": { name: "orca-cli", from: "v1.4.0", to: "v1.6.0", tools: ALL_TOOL_NAMES, files: [
    { path: "SKILL.md", change: "changed", diff: "--- SKILL.md\n+++ SKILL.md\n@@ -7,1 +7,2 @@\n-Use `orca run` for one task.\n+Use `orca run` for one task, `orca batch` for several.\n+Stop if `orca status` reports a dirty tree.\n" },
    { path: "scripts/orca-batch.sh", change: "added", runs: true },
  ] },
  "owner-update-orchestration": { name: "orchestration", to: "9c41e07d2b5a8f31", tools: ALL_TOOL_NAMES, files: [
    { path: "SKILL.md", change: "changed", diff: "--- SKILL.md\n+++ SKILL.md\n@@ -3,1 +3,1 @@\n-Split the work into steps.\n+Split the work into steps a helper can finish alone.\n" },
    { path: "references/patterns.md", change: "added" },
  ] },
};

const skillText = (name: string, description: string | null) =>
  `---\nname: ${name}\ndescription: ${description ?? ""}\n---\n\n# ${name}\n\n1. Read what the person asked.\n2. Do the smallest thing that answers it.\n3. Say what you checked.\n`;

const AT = "2026-11-30T09:00:00Z";
const page = (id: string, title: string, more: Partial<Page>): Page => ({
  id, title, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active",
  created_at: AT, last_modified: AT, last_compiled: AT, ...more,
});
/** The rules pages: three Spaces with accepted rules, and one hand-written rules page. */
export const OWNER_PAGES: Page[] = [
  page("owner-how-wenlan", "How I work — Wenlan", { space: "Wenlan", content: "# How I work — Wenlan\n\nThese are this Space's approved working rules.\n" }),
  page("owner-how-research", "How I work — research", { space: "research", content: "# How I work — research\n\nThese are this Space's approved working rules.\n" }),
  page("owner-how-teaching", "How I work — teaching", { space: "teaching", content: "# How I work — teaching\n\nThese are this Space's approved working rules.\n" }),
  page("owner-git", "Git rules", { storage_path: "Rules/git.md", content: "- Rebase before merging.\n" }),
  // Three held skills that also have a page in Skills: the page count does not count them twice.
  ...["handoff", "pr-proof", "release-notes"].map((name) => page(`owner-page-${name}`, name, { storage_path: `Skills/${name}.md` })),
];

/** `clear`: the same setup with nothing waiting for the person. */
/** What Use in all tools would write for the new skill: a copy in every
 *  other tool, and Cursor's own version of it replaced. */
const SHIP_PREVIEW = {
  status: "review_preview" as const,
  proposal: undefined as unknown,
  delivery: {
    token: "owner-ship-shared", blocked: [] as string[], cleared_overrides: ["cursor"],
    files: [".agents/skills", ".copilot/skills", ".cursor/skills", ".gemini/skills", ".gemini/config/skills", ".config/opencode/skills", ".config/muse/skills"]
      .map((folder) => ({ path: `${folder}/ship/SKILL.md`, before: folder === ".cursor/skills" ? { permissions: "644" } : null, after: { permissions: "644" } })),
  },
};

/** `keepWrites`: keeping the new skill in Claude Code only also changes its
 *  copy's permissions there, so that answer lists it and asks once more. */
export function createOwnerRulesFixture({ keepWrites = false, skillWait = false }: { readonly keepWrites?: boolean; readonly skillWait?: boolean } = {}) {
  const resolved = new Set<string>();
  // A version Wenlan took by itself (UX-SKILL-43): a line with Undo, not an item.
  const updated = [
    { id: "owner-updated-verify", name: "verify-agent-harness", from: "0.4.1", to: "0.5.0", tools: TOOLS.map(([, name]) => name), at: 1795266000 },
    // A skill from a Git source: its version is a commit id.
    { id: "owner-updated-web-research", name: "web-research", from: "4be20c91f7d3a6e5", to: "df13886a2c9e4b71", tools: [TOOLS[0][1]], at: 1795266000 },
  ];
  // An edit made in one tool that Wenlan sent to the others (UX-SKILL-44): a line with Undo too.
  const sent = [{ id: "sent:owner-review", name: "weekly-report", tool: "Codex", tools: TOOLS.filter(([id]) => id !== "codex").map(([, name]) => name), at: 1795266000 }];
  const undone = new Set<string>();
  const takenIn: InstalledSkill[] = [];
  const sharedHeld = new Set<string>();
  const removedSkills = new Set<string>();
  const applied = new Set<string>();
  const answeredSpaces = new Set<string>();
  const previewRemoval = (name: string, tool?: string) => {
    // Managed registry/saved skills are removed from Wenlan's store, not from
    // the tool folders that supplied their content. The server returns no
    // folder candidates for them, even if a stale local scan still lists one.
    if (!tool && ([...OWNER_INSTALLED, ...takenIn].some((skill) => skill.name === name))) {
      return { folders: [] as string[], shared: false };
    }
    const held = OWNER_SKILLS.find((skill) => skill.name === name);
    if (held) {
      const delivered = sharedHeld.has(name) ? MANAGED : held.delivered ?? [];
      const folders = delivered.filter((id) => !tool || id === tool)
        .map((id) => SKILL_ROOT[id] ? `~/${SKILL_ROOT[id]}/${name}` : undefined)
        .filter((path): path is string => path !== undefined);
      return { folders, shared: folders.some((path) => path === `~/.agents/skills/${name}`) };
    }
    const local = [...OWNER_LOCAL, ...HELD_IN_ONE_TOOL].find((skill) => skill.name === name && (!tool || skill.tool === tool));
    const folders = local ? [local.path] : [];
    return { folders, shared: folders.some((path) => path === `~/.agents/skills/${name}`) };
  };
  return (command: string, args: Record<string, unknown> | undefined, clear: boolean): unknown => {
    const items = clear ? [] : reviewItems(skillWait).filter((item) => !resolved.has(item.id)
      // Apply puts back the Codex file too, so its card goes with the plan;
      // after No the file is still gone and its card stays.
      && !(item.id === "owner-codex-gone" && applied.has("owner-plan")));
    const removed = (id: string) => items.some((item) => item.kind === "tool_edit" && item.card.reason_code === "rule_file_removed" && reviewTools[item.card.files[0] as keyof typeof reviewTools]?.id === id);
    switch (command) {
      case "rules_setup_status": return {
        // Not in sync while files are held, but nothing else waits to go out.
        enabled: true, adopted: true, can_adopt: true, can_restore: true, in_sync: clear, sync_needed: false,
        proposals: [], review_tools: reviewTools, last_checked_at: 1795266000,
        tools: TOOLS.map(([id, name]) => {
          const gone = removed(id);
          const waiting = gone || (id === "claude-code" && items.some((item) => item.id === "owner-retro" || item.id === "owner-ship"));
          return { id, name, state: waiting ? "needs_review" : "up_to_date", counts, ...(gone ? { reason_code: "rule_file_removed" } : {}) };
        }),
      } satisfies RulesSetupStatus;
      case "rules_setup_review_list": return { items, review_tools: reviewTools, updated: clear ? [] : updated.filter((line) => !undone.has(line.id)), sent: clear ? [] : sent.filter((line) => !undone.has(line.id)) } satisfies RulesReviewList;
      case "rules_setup_undo_update": {
        const back = sent.find((one) => one.id === String(args?.id) && !undone.has(one.id));
        if (back) {
          undone.add(back.id);
          return { name: back.name, to: back.tool, tools: back.tools };
        }
        const line = updated.find((one) => one.id === String(args?.id) && !undone.has(one.id));
        if (!line) throw new Error("This update can no longer be undone");
        undone.add(line.id);
        return { name: line.name, to: line.from, tools: line.tools };
      }
      case "rules_setup_personal_overview": return {
        shared: SHARED,
        tools: OWNER_TOOL_RULES.map(([tool, count]) => ({ tool, text: `\n${bullets(`${tool}: own rule`, count)}\n` })),
      };
      case "rules_setup_skill_updates": return [];
      // A copy: the app adds the installed skills to the list it gets.
      // A skill taken in reaches every managed tool, as the daemon's list then says.
      case "rules_setup_held_skills": return { skills: [...OWNER_SKILLS.map((skill) => sharedHeld.has(skill.name) ? { ...skill, delivered: MANAGED } : skill), ...takenIn.map((skill): HeldSkill => ({
        name: skill.name, description: skill.description, store: "registry", scope: { kind: "every" }, delivered: MANAGED }))], tools: MANAGED };
      case "skills_installed": return [...OWNER_INSTALLED, ...takenIn].filter((skill) => !removedSkills.has(skill.name));
      case "skills_remove_preview": return previewRemoval(String(args?.name), args?.tool as string | undefined);
      case "skills_remove":
        removedSkills.add(String(args?.name));
        return { removed: String(args?.name), folders: previewRemoval(String(args?.name), args?.tool as string | undefined).folders };
      case "skills_scan_local": return [...OWNER_LOCAL, ...HELD_IN_ONE_TOOL];
      case "skills_import_local": {
        const names = (args?.names as string[] | undefined) ?? [];
        // A held skill one tool has is copied to the others and stays held.
        for (const skill of HELD_IN_ONE_TOOL.filter((local) => names.includes(local.name))) sharedHeld.add(skill.name);
        for (const skill of OWNER_LOCAL.filter((local) => names.includes(local.name))) {
          takenIn.push({ ...installed(skill.name, "local", skill.description ?? ""), additions: "" });
        }
        return { imported: names, failed: [] };
      }
      case "rules_setup_read_held_skill": {
        const name = String(args?.name);
        const skill = [...OWNER_SKILLS, ...OWNER_INSTALLED, ...takenIn].find((held) => held.name === name);
        if (!skill) throw new Error("That skill isn't in Wenlan.");
        const files = name === "orca-cli" ? [{ path: "SKILL.md", readable: true }, { path: "scripts/orca.sh", readable: true }] : [{ path: "SKILL.md", readable: true }];
        return { name, description: skill.description, store: "store" in skill ? skill.store : "registry", scope: "store" in skill ? skill.scope : { kind: "every" },
          file: "SKILL.md", text: skillText(name, skill.description), files };
      }
      case "rules_setup_update_plan": {
        const id = String(args?.id);
        const plan = UPDATE_PLANS[id];
        if (!plan) throw new Error("This update can't be taken here.");
        return { id, token: `${id}-token`, ...plan } satisfies SkillUpdatePlan;
      }
      case "rules_setup_take_update": {
        const id = String(args?.id);
        if (args?.token !== `${id}-token`) throw new Error("This update changed or has not been shown yet. Show it again before updating.");
        resolved.add(id);
        const plan = UPDATE_PLANS[id];
        return { name: plan.name, to: plan.to, tools: plan.tools };
      }
      case "rules_setup_dismiss_update":
        resolved.add(String(args?.id));
        return null;
      case "get_rules_delivery": return { tools: TOOLS.map(([id, display_name]): ToolRulesDelivery => (
        { id, display_name, connected: true, method: "file", state: "delivered", rule_count: 87 })) };
      case "get_skills_from_library_enabled": return true;
      case "get_weekly_rules_enabled": return true;
      case "list_space_rules_suggestions": return clear ? [] : OWNER_SPACES.filter((space) => !answeredSpaces.has(space.space_id));
      case "accept_space_rules":
      case "decline_space_rules":
        answeredSpaces.add(String(args?.spaceId));
        return { space_id: args?.spaceId, status: command === "accept_space_rules" ? "accepted" : "declined", rules_page_id: null, undo_available: false };
      case "rules_setup_apply_personal_plan":
        applied.add(String(args?.planId));
        resolved.add(String(args?.planId));
        return null;
      case "rules_setup_decline_page_merge":
        resolved.add(String(args?.planId));
        return null;
      case "rules_setup_review":
        resolved.add(String((args?.decision as { id?: string } | undefined)?.id));
        return { written: [], blocked: [], proposals: [], message: "" };
      case "rules_setup_skill_review": {
        const request = args?.request as { id: string; action: string; scope?: { kind: string } };
        if (request.action === "preview") return request.scope?.kind === "shared" ? SHIP_PREVIEW
          : { ...SHIP_PREVIEW, delivery: { token: "owner-ship-tool", blocked: [], files: keepWrites
            ? [{ path: ".claude/skills/ship/SKILL.md", before: { permissions: "755" }, after: { permissions: "644" } }] : [] } };
        resolved.add(request.id);
        return request.action === "dismiss" ? { status: "dismissed" } : { status: "saved" };
      }
      case "list_pages":
      case "list_pages_explicit_browse":
        return args?.status === "active" && !args?.offset ? OWNER_PAGES : [];
      case "knowledge_folders_list":
        return { folders: ["Rules", "Skills"].map((name) => ({ path: name, name, parent_path: "", kept_by: "section" as const, kept_name: name })), truncated: false };
      case "get_space_folders": return false;
      // This computer is on no team: it received no team rules.
      case "team_rules_received": return { teams: [] };
      // No teammate offers a change to rules hosted here.
      case "team_rules_proposals": return [];
      // On no team hosted elsewhere, so nothing to decide for one.
      case "team_memberships": return [];
      default: return undefined;
    }
  };
}

/** A teammate's computer (UX-RULE-SHARE-3): two teams' rules it received.
 *  Acme's Everywhere rules are on, Fixture team's are switched off here, and
 *  Acme's Roadmap project has no copy of its repository on this computer.
 *  `unreachable`: Acme's server did not answer; its rules are two days old. */
export function teammateReceivedRules({ toolSyncOff = false, unreachable = false, locked = false, now = Date.now() }: {
  /** `locked`: Fixture team locked a rule for safety and Acme one for
   *  permissions (UX-RULE-SHARE-9). */
  toolSyncOff?: boolean; unreachable?: boolean; locked?: boolean; now?: number;
} = {}): TeamRulesReceived {
  const daysAgo = (days: number) => new Date(now - days * 86_400_000).toISOString();
  const lockedWriting = "\n## Never push to main\n\n- Open a pull request; never push to main.\n";
  const lockedRoadmap = "\n## Release keys\n\n- Only the release job reads the signing key.\n";
  return {
    tool_sync_off: toolSyncOff || undefined,
    teams: [
      { team: "Acme", url: "https://acme.example.test", fetched_at: daysAgo(unreachable ? 2 : 0), reachable: !unreachable, scopes: [
        { place: { kind: "everywhere" }, approved_at: daysAgo(3), markdown: "## Reviews\n\n- Ask for a second review on schema changes.\n- Keep pull requests small.\n" },
        { place: { kind: "project", space: "Roadmap", repository: "not_here" }, approved_at: daysAgo(1), markdown: `## Roadmap releases\n\n- Tag a release only from main.\n${locked ? lockedRoadmap : ""}`,
          ...locked ? { locked: [{ heading: "Release keys", reason: "permissions" as const, at: "2026-12-10T09:00:00Z" }] } : {} },
      ] },
      { team: "Fixture team", url: "https://fixture.example.test", fetched_at: daysAgo(0), reachable: true, everywhere_off: true, scopes: [
        { place: { kind: "everywhere" }, approved_at: daysAgo(5), markdown: `## Writing\n\n- Say the main point first.\n${locked ? lockedWriting : ""}`,
          ...locked ? { locked: [{ heading: "Never push to main", reason: "safety" as const, by: "Amy", at: "2026-12-11T09:00:00Z" }] } : {} },
      ] },
    ],
  };
}

/** The team this computer hosts, as `team_status` reads it. */
export const HOSTED_TEAM_STATUS = { team: { id: "acme", name: "Acme" }, members: [], spaces: ["Roadmap"], everyone: [], listening: "127.0.0.1:7879", url: null, suggested_urls: [], remote: null };

/** Acme's Rules, hosted on the owner's computer. */
export function hostedTeamRules(): TeamRulesShared {
  return { team: "Acme", scopes: [
    { space: "everyone", head: "head-everyone", markdown: "## Reviews\n\n- Ask for a second review on schema changes.\n\n## Writing\n\n- Say the main point first.\n" },
    { space: "Roadmap", head: "head-roadmap", markdown: "## Roadmap releases\n\n- Tag a release only from main.\n" },
  ] };
}

/** The team status of the computer whose team's rules are locked and unlocked below. */
export const LOCKS_TEAM_STATUS = { ...HOSTED_TEAM_STATUS, team: { id: "fixture", name: "Fixture team" }, spaces: ["Roadmap", "Website"] };

/** A team's Rules on the owner's computer (UX-RULE-SHARE-8): everywhere a
 *  short one-line Safety, locked, just before Reviews, which is not; one
 *  locked for permissions in Roadmap, where two rules share the heading On
 *  call (neither can be locked); and in Website a lock that no longer
 *  holds, since the page ends in an open code block. */
export function hostedLockableRules(): TeamRulesShared {
  return { team: "Fixture team", scopes: [
    { space: "everyone", head: "head-everyone", markdown: "## Safety\n\nNever force push\n<!-- Agreed after the December outage -->\n\n## Reviews\n\n- Ask for a second review on schema changes.\n- Keep pull requests small.\n\n# Also require two reviewers\n",
      locked: [{ heading: "Safety", reason: "safety", by: "Sam", at: "2026-12-11T09:00:00Z" }] },
    { space: "Roadmap", head: "head-roadmap", markdown: "## Roadmap releases\n\n- Tag a release only from main.\n\n## Release keys\n\n- Only the release job reads the signing key.\n\n## On call\n\n- Page the lead first.\n\n## On call\n\n- Hand over on Mondays.\n",
      locked: [{ heading: "Release keys", reason: "permissions", by: "Bo", at: "2026-12-10T09:00:00Z" }] },
    { space: "Website", head: "head-website", markdown: "## Deploys\n\n- Deploy only from the release branch.\n\n## Preview builds\n\n- Run the preview before a deploy:\n\n```sh\npnpm preview\n",
      inactive: [{ heading: "Deploys", reason: "safety", by: "Sam", at: "2026-12-09T09:00:00Z" }] },
  ] };
}

/** The owner's computer with three open offers (UX-RULE-SHARE-4): Amy's own
 *  change to Reviews, her AI tool's new Roadmap group, and an offer on
 *  Writing made before the team's rules changed (stale). */
export function ownerOffers(now = Date.now()): TeamRulesHostProposal[] {
  const at = (hours: number) => new Date(now - hours * 3_600_000).toISOString();
  return [
    { id: "offer-amy-reviews", space: "everyone", author: "member-amy", author_name: "Amy", by_ai_tool: false, stale: false, base: "head-everyone", proposed_at: at(3),
      markdown: "## Reviews\n\n- Ask for a second review on schema changes.\n- Keep pull requests small.\n\n## Writing\n\n- Say the main point first.\n",
      changes: [{ heading: "Reviews", before: "- Ask for a second review on schema changes.", after: "- Ask for a second review on schema changes.\n- Keep pull requests small." }] },
    { id: "offer-amy-ai-roadmap", space: "Roadmap", author: "member-amy", author_name: "Amy", by_ai_tool: true, stale: false, base: "head-roadmap", proposed_at: at(2),
      markdown: "## Roadmap releases\n\n- Tag a release only from main.\n\n## Release notes\n\n- Write one line per change, in plain words.\n",
      changes: [{ heading: "Release notes", before: "", after: "- Write one line per change, in plain words." }] },
    { id: "offer-amy-writing", space: "everyone", author: "member-amy", author_name: "Amy", by_ai_tool: false, stale: true, base: "head-older", proposed_at: at(30),
      markdown: "## Reviews\n\n- Ask for a second review on schema changes.\n\n## Writing\n\n- Say the main point first.\n- Use short sentences.\n",
      changes: [{ heading: "Writing", before: "- Say the main point first.", after: "- Say the main point first.\n- Use short sentences." }] },
  ];
}

/** The owner's own waiting change (`wenlan team rules propose`), on the
 *  Roadmap page: the owner's to accept, not a teammate's offer. */
export function ownerOwnChange(now = Date.now()): TeamRulesHostProposal {
  return { id: "change-owner-roadmap", space: "Roadmap", author: "member-owner", author_name: "Sam", by_ai_tool: false, by_owner: true, stale: false, base: "head-roadmap",
    proposed_at: new Date(now - 3_600_000).toISOString(),
    markdown: "## Roadmap releases\n\n- Tag a release only from main, after CI passes.\n",
    changes: [{ heading: "Roadmap releases", before: "- Tag a release only from main.", after: "- Tag a release only from main, after CI passes." }] };
}

/** The team the owner's computer hosts in the team skills states
 *  (UX-SKILL-SHARE-3), as `team_status` reads it. */
export const HOSTED_SKILLS_TEAM_STATUS = { team: { id: "harbor", name: "Harbor" }, members: [], spaces: ["Roadmap", "Website"], everyone: [], listening: "127.0.0.1:7879", url: null, suggested_urls: [], remote: null };

/** The skills the owner shares with Harbor: changelog everywhere, changed in
 *  an AI tool since; code-review in Roadmap; and old-standup, which the
 *  owner no longer holds. */
export function hostedTeamSkills(): TeamSkillsShared {
  return { team: "Harbor", skills: [
    { name: "changelog", space: "everyone", revision: "r2", changed_since_shared: true },
    { name: "code-review", space: "Roadmap", revision: "r1" },
    { name: "old-standup", space: "everyone", revision: "r1", not_held: true },
  ], offers: [
    // UX-SKILL-SHARE-4: a teammate's AI tool offers a change to a shared
    // skill; another offer was made on a copy the owner has since changed.
    { id: "skill-offer-amy-changelog", name: "changelog", space: "everyone", author_name: "Amy", by_ai_tool: true, offered_at: "2026-12-09T10:00:00Z",
      changes: [{ path: "SKILL.md", before: "---\nname: changelog\ndescription: Writes the changelog.\n---\n\nList each change.\n", after: "---\nname: changelog\ndescription: Writes the changelog.\n---\n\nList each change, newest first.\n" },
        { path: "examples.md", before: "", after: "- Fixed the sign-in loop.\n" }] },
    { id: "skill-offer-amy-review", name: "code-review", space: "Roadmap", author_name: "Amy", stale: true, offered_at: "2026-12-08T10:00:00Z",
      changes: [{ path: "SKILL.md", before: "---\nname: code-review\ndescription: Reviews a change.\n---\n\nRead the diff.\n", after: "---\nname: code-review\ndescription: Reviews a change.\n---\n\nRead the whole diff first.\n" }] },
  ] };
}

const teamSkillText = (name: string, description: string, body: string) => `---\nname: ${name}\ndescription: ${description}\n---\n\n${body}\n`;

/** A teammate's computer with the skills two teams shared (UX-SKILL-SHARE-2):
 *  Harbor's release-checklist reaches the tools; its code-review is held
 *  back because the person has their own (the fixture's own code-review);
 *  its pr-proof shares a name with another team's; its Roadmap skill has no
 *  copy of the repository here; one skill was not kept. Fixture team's
 *  Everywhere rules and skills are switched off here. */
export function teammateReceivedSkills({ toolSyncOff = false, now = Date.now() }: { toolSyncOff?: boolean; now?: number } = {}): TeamRulesReceived {
  const daysAgo = (days: number) => new Date(now - days * 86_400_000).toISOString();
  const roadmap = { kind: "project" as const, space: "Roadmap", repository: "not_here" as const };
  return {
    tool_sync_off: toolSyncOff || undefined,
    teams: [
      { team: "Harbor", url: "https://harbor.example.test", fetched_at: daysAgo(0), reachable: true, scopes: [
        { place: { kind: "everywhere" }, approved_at: daysAgo(3), markdown: "## Reviews\n\n- Keep pull requests small.\n" },
      ], skills: [
        { name: "release-checklist", place: { kind: "everywhere" }, approved_at: daysAgo(2), description: "Walks through the steps before a release goes out.",
          text: teamSkillText("release-checklist", "Walks through the steps before a release goes out.", "# Release checklist\n\n1. Read the changelog aloud.\n2. Check every changed screen.\n3. Tag the release from main.") },
        { name: "code-review", place: { kind: "everywhere" }, held: "yours_used", approved_at: daysAgo(4), description: "Reviews a change the way the team does.",
          text: teamSkillText("code-review", "Reviews a change the way the team does.", "Read the whole change before commenting.") },
        { name: "pr-proof", place: { kind: "everywhere" }, held: "same_name", approved_at: daysAgo(4), description: "Shows a pull request works.",
          text: teamSkillText("pr-proof", "Shows a pull request works.", "Attach the test run and a screenshot.") },
        { name: "roadmap-triage", place: roadmap, approved_at: daysAgo(1), description: "Sorts new roadmap requests.",
          text: teamSkillText("roadmap-triage", "Sorts new roadmap requests.", "Label each request by size first.") },
      ], refused_skills: [{ place: { kind: "everywhere" }, reason: "key_like" }] },
      { team: "Fixture team", url: "https://fixture.example.test", fetched_at: daysAgo(0), reachable: true, everywhere_off: true, scopes: [], skills: [
        { name: "pr-proof", place: { kind: "everywhere" }, held: "same_name", approved_at: daysAgo(5), description: "Proves a pull request with screenshots.",
          text: teamSkillText("pr-proof", "Proves a pull request with screenshots.", "Shoot every changed screen.") },
        { name: "writing-style", place: { kind: "everywhere" }, approved_at: daysAgo(5), description: "Writes in short, plain sentences.",
          text: teamSkillText("writing-style", "Writes in short, plain sentences.", "Say the main point first.") },
      ] },
    ],
  };
}
