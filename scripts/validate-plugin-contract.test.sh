#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

VALIDATOR="$PWD/scripts/validate-plugin-contract.py"
TMPDIR_TEST=$(mktemp -d)
trap "rm -rf $TMPDIR_TEST" EXIT

copy_fixture() {
    rm -rf "$TMPDIR_TEST/root"
    mkdir -p "$TMPDIR_TEST/root/crates/wenlan-mcp/src"
    cp -R plugin "$TMPDIR_TEST/root/plugin"
    cp -R plugin-codex "$TMPDIR_TEST/root/plugin-codex"
    cp -R .agents "$TMPDIR_TEST/root/.agents"
    cp -R .claude-plugin "$TMPDIR_TEST/root/.claude-plugin"
    cp plugin-contract.json "$TMPDIR_TEST/root/plugin-contract.json"
    cp crates/wenlan-mcp/src/main.rs "$TMPDIR_TEST/root/crates/wenlan-mcp/src/main.rs"
}

assert_rejects() {
    local name="$1"
    shift
    copy_fixture
    "$@"
    if python3 "$VALIDATOR" --root "$TMPDIR_TEST/root" 2>/dev/null; then
        echo "FAIL $name: validator accepted drift"
        exit 1
    fi
    echo "PASS $name"
}

assert_rejects_for() {
    # Like assert_rejects, but the refusal must name this guardrail, so a
    # mutation caught only as generator drift does not count as a pass.
    local name="$1" expected="$2"
    shift 2
    copy_fixture
    "$@"
    local output
    if output="$(python3 "$VALIDATOR" --root "$TMPDIR_TEST/root" 2>&1)"; then
        echo "FAIL $name: validator accepted drift"
        exit 1
    fi
    case "$output" in
        *"$expected"*) echo "PASS $name" ;;
        *) echo "FAIL $name: refused for another reason: $output"; exit 1 ;;
    esac
}

copy_fixture
python3 "$VALIDATOR" --root "$TMPDIR_TEST/root"
echo "PASS valid plugin contract"

assert_rejects "brief adapter renamed to a tool that does not exist" \
    perl -0pi -e 's/mcp__wenlan__brief/mcp__wenlan__ghost_tool/g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/brief/SKILL.md"

assert_rejects "brief mandatory session-start regression" \
    perl -0pi -e 's/It is not a mandatory\s+every-session boot step\./Call FIRST at session start./g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/brief/SKILL.md"

assert_rejects "brief Markdown authority regression" \
    perl -0pi -e 's/must\s+never be read as product state/must cat ~\/.wenlan\/sessions\/_status\/<project>.md/gi' \
    "$TMPDIR_TEST/root/plugin/skills/brief/SKILL.md"

assert_rejects "handoff missing Brief read" \
    perl -0pi -e 's/This read is mandatory before any Brief\s+delta is authored for a registered Space\./Compose deltas from conversation./g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects "handoff auto-demotion regression" \
    perl -0pi -e 's/Never auto-demote untouched Active work\./Auto-demote untouched Active items./g' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md"

assert_rejects "handoff direct status rewrite regression" \
    perl -0pi -e 's/Never read, edit, or overwrite that receipt as\s+authority\./Overwrite `~\/.wenlan\/sessions\/_status\/<project>.md`./g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects "handoff missing repo-basename fallback" \
    perl -0pi -e 's/cwd-repo-new/unscoped/g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects "handoff guesses past Space absence probe" \
    perl -0pi -e 's/For `cwd-repo-new`, prove the Space is absent with\s+`spaces show` before composing deltas\./Treat any read failure as a first-handoff absence./g' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md"

assert_rejects "handoff invents a non-repository Space" \
    perl -0pi -e 's/Outside a Git repository, do not derive a new Space from the directory\s+basename\./Outside a Git repository, use the directory basename as a new Space./g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects_for "handoff updates pages again" "retired handoff state 'Update the pages this session used'" \
    perl -0pi -e 's/## 3\. Gather evidence/## 3. Gather evidence\n\n## 5. Update the pages this session used/' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md" "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects_for "handoff calls write_page again" "retired handoff state 'write_page'" \
    perl -0pi -e 's/## 3\. Gather evidence/## 3. Gather evidence\n\nCall `write_page` for each page./' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md" "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects_for "handoff drops the Brief-only rule" "A handoff changes the Brief only." \
    perl -0pi -e 's/A handoff changes the Brief only\./A handoff saves what it learned./g' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md" "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects_for "handoff stores a memory again" "retired handoff state 'capture -t'" \
    perl -0pi -e 's/## 3\. Gather evidence/## 3. Gather evidence\n\nRun `wenlan capture -t lesson "<content>"` for each lesson./' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md" "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects_for "handoff writes a session log again" "retired handoff state 'sessions/<YYYY'" \
    perl -0pi -e 's/## 3\. Gather evidence/## 3. Gather evidence\n\nWrite `~\/.wenlan\/sessions\/<YYYY-MM-DD>.md`./' \
    "$TMPDIR_TEST/root/plugin/skills/handoff/SKILL.md" "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects "handoff same-item snapshot version drift" \
    perl -0pi -e 's/Every delta for one existing item uses the same version from the pre-handoff Brief snapshot./Chain item versions inside the request./g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/handoff/SKILL.md"

assert_rejects "steep reshape dropped stable source memory IDs" \
    bash -c 'perl -0pi -e "s/source_memory_id/source_reference/g" "$1/plugin/skills/steep/references/reshape-knowledge.md"; node "$PWD/scripts/gen-codex-plugin.mjs" --root "$1" >/dev/null' _ \
    "$TMPDIR_TEST/root"

assert_rejects "steep rebuild dropped forced-page protection" \
    bash -c 'perl -0pi -e "s/force=true/force=false/g" "$1/plugin/skills/steep/references/rebuild-pages.md"; node "$PWD/scripts/gen-codex-plugin.mjs" --root "$1" >/dev/null' _ \
    "$TMPDIR_TEST/root"

python3 - "$TMPDIR_TEST/root/plugin-codex/.mcp.json" <<'PY'
import json
import sys

server = json.load(open(sys.argv[1], encoding="utf-8"))["mcpServers"]["wenlan"]
if server.get("cwd") != ".":
    raise SystemExit("FAIL codex MCP plugin-relative cwd: expected cwd='.'")
# Codex hands a plugin's server only the variables named here: without them
# Wenlan's daily run is not locked to its Space.
for name in ("WENLAN_SPACE", "WENLAN_NO_AUTOSTART"):
    if name not in server.get("env_vars", []):
        raise SystemExit(f"FAIL codex MCP env_vars: {name} is not passed on")
PY
echo "PASS codex MCP plugin-relative cwd"

assert_rejects "codex skill autocomplete drift" \
    perl -0pi -e 's/user-invocable: true/user-invocable: false/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/brief/SKILL.md"

assert_rejects "claude skill copied into codex" \
    bash -c 'rm -rf "$1"; cp -R "$2" "$1"' _ \
    "$TMPDIR_TEST/root/plugin-codex/skills/handoff" \
    "$TMPDIR_TEST/root/plugin/skills/handoff"

assert_rejects "missing destructive confirmation wording" \
    perl -0pi -e 's/does not destroy the memory/destroys the memory/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/forget.md"

assert_rejects "missing curate ambiguity guardrail" \
    perl -0pi -e 's/Ambiguous replies do not mutate/Ambiguous replies are clarified/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/curate.md"

assert_rejects "claude curate refinements explicit-only drift" \
    perl -0pi -e 's/Use `\/wenlan curate refinements` only when the user explicitly asks to inspect or\s+review the daemon proposal\/refinement queue\./Inspect refinements whenever useful./' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "codex curate refinements explicit-only drift" \
    perl -0pi -e 's/Use `\$wenlan curate refinements` only when the user explicitly asks to inspect or\s+review the daemon proposal\/refinement queue\./Inspect refinements whenever useful./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/curate.md"

assert_rejects "claude curate refinements mutation gate drift" \
    perl -0pi -e 's/Perform no mutation\s+until the user gives an unambiguous item-level reject decision\./Apply likely decisions immediately./' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "codex curate refinements mutation gate drift" \
    perl -0pi -e 's/Perform no mutation\s+until the user gives an unambiguous item-level reject decision\./Apply likely decisions immediately./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/curate.md"

assert_rejects "claude curate refinements skip drift" \
    perl -0pi -e 's/Skip or cancel is a no-op\./Skip accepts the proposal./' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "codex curate refinements skip drift" \
    perl -0pi -e 's/Skip or cancel is a no-op\./Skip accepts the proposal./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/curate.md"

assert_rejects "claude curate missing refinement reject permission" \
    perl -0pi -e 's/, "mcp__plugin_wenlan_wenlan__reject_refinement"//' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "claude curate hands the AI the accept tool" \
    perl -0pi -e 's/, "mcp__plugin_wenlan_wenlan__reject_refinement"/, "mcp__plugin_wenlan_wenlan__accept_refinement", "mcp__plugin_wenlan_wenlan__reject_refinement"/' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "claude brief tells the AI to accept a revision" \
    perl -0pi -e 's/- dismiss, when the person turns one down:/- accept: `mcp__plugin_wenlan_wenlan__accept_revision(target_source_id="<id>")`\n- dismiss, when the person turns one down:/' \
    "$TMPDIR_TEST/root/plugin/skills/brief/SKILL.md"

assert_rejects "codex curate tells the AI to accept from the CLI" \
    perl -0pi -e 's/curate dismiss <revision_source_id>/curate accept <revision_source_id>/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/curate.md"

assert_rejects "claude curate drops the person-only accept rule" \
    perl -0pi -e 's/Only the person accepts a proposal, in the Wenlan app\.//' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "claude curate missing existing capture permission" \
    perl -0pi -e 's/, "mcp__plugin_wenlan_wenlan__capture"//' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "claude curate added unintended mutation permission" \
    perl -0pi -e 's/"Bash",/"Bash", "mcp__plugin_wenlan_wenlan__delete_page",/' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "claude curate lint repair review route drift" \
    perl -0pi -e 's/A generic accept does not apply\s+`lint_repair_review`; route that action through `\/wenlan lint repair` instead\./A generic accept applies `lint_repair_review` directly./' \
    "$TMPDIR_TEST/root/plugin/skills/curate/SKILL.md"

assert_rejects "codex curate lint repair review route drift" \
    perl -0pi -e 's/A generic accept does not apply\s+`lint_repair_review`; route that action through `\$wenlan lint repair` instead\./A generic accept applies `lint_repair_review` directly./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/curate.md"

assert_rejects "codex skill hand-edited instead of generated" \
    perl -0pi -e 's/Capture a single memory in the moment\./Capture a memory./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/capture/SKILL.md"

assert_rejects "codex overlay no longer matches the Claude skill" \
    perl -0pi -e 's/Right after `\/plugin install wenlan\@7xuanlu-wenlan`\./Right after the plugin is installed./' \
    "$TMPDIR_TEST/root/plugin/skills/setup/SKILL.md"

assert_rejects "codex skill carries a Claude-only token" \
    perl -0pi -e 's/Forget a memory by its `source_id`\./Forget a memory by its `source_id` (never via AskUserQuestion)./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/forget.md"

assert_rejects "codex background-consent command drift" \
    perl -0pi -e 's/wenlan steep disable/wenlan background off/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/setup.md"

assert_rejects "codex README entry command drift" \
    perl -0pi -e 's|\$wenlan|\$init|g' \
    "$TMPDIR_TEST/root/plugin-codex/README.md"

assert_rejects "codex resolver parity drift" \
    perl -0pi -e 's/locked-env/codex-locked-env/' \
        "$TMPDIR_TEST/root/plugin-codex/bin/resolve-space.sh"

assert_rejects "codex version-drift parity drift" \
    perl -0pi -e 's/result=same/result=equal/' \
        "$TMPDIR_TEST/root/plugin-codex/bin/version-drift.sh"

assert_rejects "codex resolver checkout-only path regression" \
    perl -0pi -e 's|find "\$HOME/.codex/plugins/cache"|find "\$HOME/.codex/plugins/stale"|' \
    "$TMPDIR_TEST/root/plugin-codex/skills/recall/SKILL.md"

assert_rejects "codex MCP plugin-relative cwd drift" \
    perl -0pi -e 's/"cwd": "\."/"cwd": ".."/' \
    "$TMPDIR_TEST/root/plugin-codex/.mcp.json"

assert_rejects "marketplace source drift" \
    perl -0pi -e 's|"path": "./plugin-codex"|"path": "./plugin"|' \
    "$TMPDIR_TEST/root/.agents/plugins/marketplace.json"

assert_rejects "claude marketplace category drift" \
    perl -0pi -e 's/"category": "productivity"/"category": "memory"/' \
    "$TMPDIR_TEST/root/.claude-plugin/marketplace.json"

assert_rejects "claude manifest displayName drift" \
    perl -0pi -e 's/"displayName": "Wenlan"/"displayName": "Origin"/' \
    "$TMPDIR_TEST/root/plugin/.claude-plugin/plugin.json"

assert_rejects "claude manifest category reintroduced" \
    perl -0pi -e 's/"displayName": "Wenlan",/"displayName": "Wenlan",\n  "category": "productivity",/' \
    "$TMPDIR_TEST/root/plugin/.claude-plugin/plugin.json"

assert_rejects "claude MCP runner path drift" \
    perl -0pi -e 's|/scripts/wenlan-mcp-runner\.sh|/bin/wenlan-mcp-runner.sh|' \
    "$TMPDIR_TEST/root/plugin/.mcp.json"

assert_rejects "claude marketplace description drift" \
    perl -0pi -e 's/"description": "Tell one agent/"description": "A memory layer/' \
    "$TMPDIR_TEST/root/.claude-plugin/marketplace.json"

assert_rejects "claude marketplace keywords drift" \
    perl -0pi -e 's/"wiki",/"memory-layer",/' \
    "$TMPDIR_TEST/root/.claude-plugin/marketplace.json"

assert_rejects "claude stdio default drift" \
    perl -0pi -e 's/"claude-code"/"codex"/' \
    "$TMPDIR_TEST/root/crates/wenlan-mcp/src/main.rs"

assert_rejects "claude lint general-call drift" \
    perl -0pi -e 's/General uses exactly one lint MCP call/General uses one lint MCP call/g' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint agent-submit drift" \
    perl -0pi -e 's/submit verdicts exactly once/submit verdicts when useful/g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude capture relation order drift" \
    perl -0pi -e 's/for both named endpoints first/for both named endpoints after capture/' \
    "$TMPDIR_TEST/root/plugin/skills/capture/SKILL.md"

assert_rejects "codex capture relation order drift" \
    perl -0pi -e 's/for both named endpoints first/for both named endpoints after capture/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/capture/SKILL.md"

assert_rejects "claude capture explicit-relation policy drift" \
    perl -0pi -e 's/only when the user explicitly states a durable relation/whenever a relation seems useful/' \
    "$TMPDIR_TEST/root/plugin/skills/capture/SKILL.md"

assert_rejects "codex capture explicit-relation policy drift" \
    perl -0pi -e 's/only when the user explicitly states a durable relation/whenever a relation seems useful/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/capture/SKILL.md"

assert_rejects "claude capture ordinary entity policy drift" \
    perl -0pi -e 's/Do not call\s+`create_entity` for ordinary captures\./Call `create_entity` for ordinary captures./' \
    "$TMPDIR_TEST/root/plugin/skills/capture/SKILL.md"

assert_rejects "codex capture ordinary entity policy drift" \
    perl -0pi -e 's/Do not call\s+`create_entity` for ordinary captures\./Call `create_entity` for ordinary captures./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/capture/SKILL.md"

assert_rejects "claude capture inference policy drift" \
    perl -0pi -e 's/Never infer a\s+relation the\s+user did not state\./Infer likely relations./' \
    "$TMPDIR_TEST/root/plugin/skills/capture/SKILL.md"

assert_rejects "codex capture inference policy drift" \
    perl -0pi -e 's/Never infer a\s+relation the\s+user did not state\./Infer likely relations./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/capture/SKILL.md"

assert_rejects "claude lint counterevidence authorization drift" \
    perl -0pi -e 's/authorized\s+record refs \(`evidence_refs` plus `counterevidence_refs`\)/unbounded record refs/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint counterevidence authorization drift" \
    perl -0pi -e 's/authorized\s+record refs \(`evidence_refs` plus `counterevidence_refs`\)/unbounded record refs/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint bounded semantic completion drift" \
    perl -0pi -e 's/Population truncation is honest coverage metadata/Population truncation is always incomplete/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint bounded semantic completion drift" \
    perl -0pi -e 's/Population truncation is honest coverage metadata/Population truncation is always incomplete/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint outcome-funnel drift" \
    perl -0pi -e 's/Lead repair output with exactly one compact typed-count funnel/Render the repair totals/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint outcome-funnel drift" \
    perl -0pi -e 's/Lead repair output with exactly one compact typed-count funnel/Render the repair totals/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint multi-approval drift" \
    perl -0pi -e 's/one or more exact approval lines/one exact approval line/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint multi-approval drift" \
    perl -0pi -e 's/one or more exact approval lines/one exact approval line/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint prevalidation drift" \
    perl -0pi -e 's/Validate the complete reply before the first apply/Validate after applying the first manifest/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint prevalidation drift" \
    perl -0pi -e 's/Validate the complete reply before the first apply/Validate after applying the first manifest/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint cross-plan approval drift" \
    perl -0pi -e 's/ready tuples from the same displayed plan/ready tuples from any displayed plan/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint cross-plan approval drift" \
    perl -0pi -e 's/ready tuples from the same displayed plan/ready tuples from any displayed plan/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint ready-only approval drift" \
    perl -0pi -e 's/contain only ready tuples/contain ready tuples/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint ready-only approval drift" \
    perl -0pi -e 's/contain only ready tuples/contain ready tuples/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint mixed-content approval drift" \
    perl -0pi -e 's/no duplicates, blank\s+lines, prose, or code fences/duplicates and prose are accepted/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint mixed-content approval drift" \
    perl -0pi -e 's/no duplicates, blank\s+lines, prose, or code fences/duplicates and prose are accepted/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint single-line compatibility drift" \
    perl -0pi -e 's/A single\s+line remains valid/A single line is rejected/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint single-line compatibility drift" \
    perl -0pi -e 's/A single\s+line remains valid/A single line is rejected/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint fresh-per-manifest drift" \
    perl -0pi -e 's/Immediately rerun\s+fresh General once/Reuse the prepared lint reports/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint fresh-per-manifest drift" \
    perl -0pi -e 's/Immediately rerun\s+fresh General once/Reuse the prepared lint reports/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint verify-before-next drift" \
    perl -0pi -e 's/Only after one manifest is `verified` may the next approved\s+manifest begin/Start the next manifest before verification/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint verify-before-next drift" \
    perl -0pi -e 's/Only after one manifest is `verified` may the next approved\s+manifest begin/Start the next manifest before verification/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint result-state drift" \
    perl -0pi -e 's/`verified`,\s+`applied_unverified`,\s+`failed`, or `not_attempted`/`done`/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint result-state drift" \
    perl -0pi -e 's/`verified`,\s+`applied_unverified`,\s+`failed`, or\s+`not_attempted`/`done`/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint ready-order drift" \
    perl -0pi -e 's/in\s+the\s+order\s+they\s+appear among ready tuples in the displayed plan/in any order/g' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint ready-order drift" \
    perl -0pi -e 's/in\s+the\s+order\s+they\s+appear among ready tuples in the displayed plan/in any order/g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint copy-block drift" \
    perl -0pi -e 's/one contiguous\s+copy-pasteable block/individual scattered lines/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint copy-block drift" \
    perl -0pi -e 's/one contiguous\s+copy-pasteable block/individual scattered lines/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint stop-before-next drift" \
    perl -0pi -e 's/Do not\s+apply any later\s+approved manifest/Continue with later approved manifests/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint stop-before-next drift" \
    perl -0pi -e 's/Do not\s+apply any later\s+approved manifest/Continue with later approved manifests/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint daemon handoff drift" \
    perl -0pi -e 's/`next_apply`/`next_hint`/g' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint daemon handoff drift" \
    perl -0pi -e 's/`next_apply`/`next_hint`/g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint fallback drift" \
    perl -0pi -e 's/CLI fallback: `wenlan lint --profile deep --agent-assist`/There is no CLI fallback./g' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "claude pages revision-id resolver drift" \
    perl -0pi -e 's/--resolve-id/--show-id/g' \
    "$TMPDIR_TEST/root/plugin/skills/pages/SKILL.md"

assert_rejects "codex pages revision-id resolver drift" \
    perl -0pi -e 's/--resolve-id/--show-id/g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/pages.md"

assert_rejects "codex lint repair mode drift" \
    perl -0pi -e 's|\$wenlan lint repair|\$wenlan lint-repair|g' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint exact approval drift" \
    perl -0pi -e 's/Match every\s+line byte-for-byte/Accept the later reply semantically/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint exact approval drift" \
    perl -0pi -e 's/Match every\s+line byte-for-byte/Accept the later reply semantically/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "codex lint read-only boundary drift" \
    perl -0pi -e 's|Plain `\$wenlan lint`, `\$wenlan lint deep`, the lint MCP tool, and `/api/lint` are fully\s+read-only|Plain `\$wenlan lint` may write|' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "codex lint stale-general fallback drift" \
    perl -0pi -e 's/If Deep is incomplete, its producer receipt differs from General, or its DB\s+analysis digest differs from General, rerun fresh General exactly once after\s+Deep before prepare; do not rerun Deep\./Reuse the original General after Deep./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "codex lint cross-profile Page receipt drift" \
    perl -0pi -e 's/Do not compare General and Deep Page\s+digests across profiles because their Page scan coverage intentionally\s+differs\./Compare every General and Deep receipt./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "claude lint appended fix argument" \
    perl -0pi -e 's/(argument-hint: "[^"]+)"/$1 --fix"/' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "claude lint dropped repair permission" \
    perl -0pi -e 's/, "mcp__plugin_wenlan_wenlan__lint_repair_apply"//' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "claude lint dropped prepare permission" \
    perl -0pi -e 's/, "mcp__plugin_wenlan_wenlan__lint_repair_prepare"//' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "codex lint review-choice flow drift" \
    perl -0pi -e 's/Lint creates durable Review Items for choices that are not yet exact\./Lint silently resolves every Review Item./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/lint.md"

assert_rejects "codex entry added undeclared permission" \
    perl -0pi -e 's/"Bash"/"Bash", "mcp__wenlan__unknown"/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/SKILL.md"

assert_rejects "claude entry dropped workflow-first guardrail" \
    perl -0pi -e 's/Load the workflow.s\s+instructions before calling any of its MCP tools/Call MCP tools directly/' \
    "$TMPDIR_TEST/root/plugin/skills/wenlan/SKILL.md"

assert_rejects "codex entry dropped pass-through guardrail" \
    perl -0pi -e 's/Never add `repair`, `rebuild`, `--yes`, or an id the user did not give\./Add flags when helpful./' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/SKILL.md"

assert_rejects "claude entry missing ambiguity guardrail" \
    perl -0pi -e 's/Do not guess\./Guess the closest./' \
    "$TMPDIR_TEST/root/plugin/skills/wenlan/SKILL.md"

assert_rejects "claude hidden workflow shown in menu" \
    perl -0pi -e 's/user-invocable: false\n//' \
    "$TMPDIR_TEST/root/plugin/skills/lint/SKILL.md"

assert_rejects "claude front skill hidden from menu" \
    perl -0pi -e 's/(allowed-tools: .*\n)/$1user-invocable: false\n/' \
    "$TMPDIR_TEST/root/plugin/skills/recall/SKILL.md"

assert_rejects "codex hidden reference gained frontmatter" \
    perl -0pi -e 's/\A/---\nname: setup\n---\n/' \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/setup.md"

assert_rejects "codex stale hidden skill dir left behind" \
    bash -c 'mkdir -p "$(dirname "$1")" && cp "$2" "$1"' _ \
    "$TMPDIR_TEST/root/plugin-codex/skills/forget/SKILL.md" \
    "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/forget.md"

assert_rejects "codex hidden reference missing" \
    rm "$TMPDIR_TEST/root/plugin-codex/skills/wenlan/references/steep.md"

assert_rejects "contract hidden workflow without codex reference" \
    python3 -c 'import json,sys; p=sys.argv[1]; d=json.load(open(p)); [s.pop("codex_reference",None) for s in d["skills"] if s.get("name")=="forget"] if isinstance(d["skills"],list) else d["skills"]["forget"].pop("codex_reference"); json.dump(d,open(p,"w"),indent=2)' \
    "$TMPDIR_TEST/root/plugin-contract.json"

echo "PASS all plugin contract drift cases"
