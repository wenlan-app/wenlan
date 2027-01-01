# Wenlan Codex plugin

The Codex plugin wraps the shared `wenlan-mcp` server with Codex slash skills.
Use it when you want the session workflow commands in Codex, not just raw MCP
tools.

## Install

Install the runtime using the host-specific path in [Set up Wenlan with your AI client](../docs/setup-with-ai.md). On macOS Apple Silicon, that step is:

```bash
npx -y wenlan setup
```

Then install the Codex plugin:

```bash
codex plugin marketplace add wenlan-app/wenlan
codex plugin add wenlan@7xuanlu-wenlan
```

Start a new Codex thread after installing so the skills and MCP server load.
Then type `$wenlan` (or the exact form `$wenlan:wenlan`) to check that Wenlan
works, or `$wenlan` followed by what you want in plain words, such as
`$wenlan open my page on the release plan` or `$wenlan lint`. Saving, looking
things up, catching up and handing off also have their own skills:
`/capture <memory>`, `/recall <query>`, `/brief`, and `/handoff`. Codex never
starts `/handoff` by itself; it runs when you ask for it (交接, hand off) or at
the 80% context reminder.

`wenlan setup` also offers three optional Codex user hooks. It prints the exact
merged `hooks.json` first and changes nothing until you approve (or explicitly
run it with `--yes`). The SessionStart hook brings the current Brief's one-line
items and ids into a new thread, and asks it to read your AI tools' new notes
when no background AI can. OpenAI then receives those notes, including ones
Claude Code wrote; `wenlan sources ai-memory stop` turns this off. It also tells
Codex to look in Wenlan before it answers about your earlier decisions, and to
save a decision or plan you settle, saying so in one line. If you set the hooks
up before this was added, run `wenlan setup` again. The UserPromptSubmit hook hands Codex the
remembered facts of the folder's Space that bear on each prompt (and earlier
decisions when the in-chat check is on). The Stop hook reads Codex's local rollout
token-count events and, once per session at 80%, asks Codex to run a handoff.
It takes the context window from the rollout's `model_context_window`;
`WENLAN_CONTEXT_WINDOW` applies to Claude Code only and has no effect here.
Existing hooks are preserved, rerunning setup does not duplicate entries, and
Codex runs a new hook only after you trust it in `/hooks`.

## Development

After editing `plugin-codex`, reinstall it into Codex's plugin cache:

```bash
python3 ~/.codex/skills/.system/plugin-creator/scripts/update_plugin_cachebuster.py plugin-codex
codex plugin add wenlan@7xuanlu-wenlan
```

The plugin runner uses the installed `wenlan-mcp`, in `~/.wenlan/bin` or else in
`~/.local/bin`, when available and falls back
to the pinned `npx` version in
[`bin/wenlan-mcp-runner.sh`](bin/wenlan-mcp-runner.sh). It passes
`--agent-name codex` so captures are labeled as Codex writes.

The skills under `skills/` and the three scripts under `hooks/` are generated.
Edit the Claude source of the same name in `plugin/skills/<skill>/SKILL.md` or
`plugin/hooks/`. Workflows hidden from the Claude menu
(setup, steep, pages, lint, curate, forget, wiki) are generated as reference files
under `skills/wenlan/references/`, because Codex cannot hide a skill. Steep loads
only the needed procedure from `references/steep/`; the bare front-door status
loads `references/status.md`. Supporting files are generated from the canonical
skill’s `references/` directory. Put anything Codex does differently
(a dropped section, a replaced paragraph, the `agents/openai.yaml` text) in
[`overlay.json`](overlay.json); then run:

```bash
node scripts/gen-codex-plugin.mjs
```

CI runs the same script with `--check`, so a hand edit to a generated file fails
the plugin job.

Before changing plugin skills, manifests, MCP runner wiring, or the local
marketplace, run the shared Claude/Codex contract checks:

```bash
python3 scripts/validate-codex-plugin-slice.py
python3 scripts/validate-plugin-contract.py
bash scripts/validate-plugin-contract.test.sh
```
