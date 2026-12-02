// SPDX-License-Identifier: AGPL-3.0-only
// A setup shaped like a real one (the maintainer's, with every line made up):
// eight managed tools, three of them stuck, an AI tool's seven-part plan whose
// "Also does" puts back the Codex rules file, which (like the daemon) skips
// Muse Code while its removed rules file waits for an answer, a move of page
// rules that skips Muse Code too, a new skill whose shared version replaces
// Cursor's own,
// twenty Spaces with rules drawn from pages, 55 shared rules in seven groups
// plus an empty General, 32 rules kept for one tool, and 37 skills that belong
// on the Skills page, never on Rules.
import type {
  HeldSkill, Page, PersonalRulePlan, RulesReviewItem, RulesReviewList, RulesSetupStatus,
  SkillLine, SpaceRulesSuggestion, ToolRulesDelivery,
} from "../src/lib/tauri";

const TOOLS = [
  ["claude-code", "Claude Code"], ["codex", "Codex"], ["copilot-cli", "GitHub Copilot CLI"], ["cursor", "Cursor"],
  ["gemini-cli", "Gemini CLI"], ["antigravity", "Antigravity"], ["opencode", "OpenCode"], ["muse-code", "Muse Code"],
] as const;

const counts = { rules: 87, skills: 37, commands: 4, subagents: 2, mcp: 1 };
const reviewTools = {
  ".claude/skills/harness-retro/SKILL.md": { id: "claude-code", name: "Claude Code" },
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

function reviewItems(): RulesReviewItem[] {
  return [
    { id: "owner-plan", kind: "personal_plan", answers: [], plan: OWNER_PLAN },
    { id: "owner-retro", kind: "tool_edit", answers: ["tool_only", "all_tools", "revert"], card: {
      id: "owner-retro", kind: "conflict", files: [".claude/skills/harness-retro/SKILL.md"], reason_code: "personal_file_edit",
      reason: "Claude Code changed this skill after delivery.",
      diff: "--- SKILL.md\n+++ SKILL.md\n@@ -3,1 +3,1 @@\n-List what went wrong.\n+List what went wrong and the one fix to try next.\n" } },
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

/** The 37 skills the person holds: they belong on Skills, never on Rules. */
export const OWNER_SKILLS: HeldSkill[] = Array.from({ length: 37 }, (_, index) => ({
  name: `owner-skill-${index + 1}`, description: null, store: "personal", scope: { kind: "every" },
}));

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
  ...OWNER_SKILLS.slice(0, 3).map((skill) => page(`owner-page-${skill.name}`, skill.name, { storage_path: `Skills/${skill.name}.md` })),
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
export function createOwnerRulesFixture({ keepWrites = false }: { readonly keepWrites?: boolean } = {}) {
  const resolved = new Set<string>();
  const applied = new Set<string>();
  const answeredSpaces = new Set<string>();
  return (command: string, args: Record<string, unknown> | undefined, clear: boolean): unknown => {
    const items = clear ? [] : reviewItems().filter((item) => !resolved.has(item.id)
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
      case "rules_setup_review_list": return { items, review_tools: reviewTools } satisfies RulesReviewList;
      case "rules_setup_personal_overview": return {
        shared: SHARED,
        tools: OWNER_TOOL_RULES.map(([tool, count]) => ({ tool, text: `\n${bullets(`${tool}: own rule`, count)}\n` })),
      };
      case "rules_setup_skill_updates": return [];
      case "rules_setup_held_skills": return { skills: OWNER_SKILLS };
      case "skills_installed": return [];
      case "get_rules_delivery": return { tools: TOOLS.map(([id, display_name]): ToolRulesDelivery => (
        { id, display_name, connected: true, method: "file", state: "delivered", rule_count: 87 })) };
      case "get_skills_from_library_enabled": return true;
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
        return { folders: [{ path: "Rules", name: "Rules", parent_path: "" }, { path: "Skills", name: "Skills", parent_path: "" }], truncated: false };
      case "get_space_folders": return false;
      default: return undefined;
    }
  };
}
