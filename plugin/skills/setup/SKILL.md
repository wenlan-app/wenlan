---
name: setup
description: >
  Frictionless setup. Detects a missing local runtime, installs or repairs it,
  configures local memory, and verifies the full plugin -> MCP -> local runtime
  round-trip. Run after `/plugin install wenlan@7xuanlu-wenlan`, or any time the user
  says "set up wenlan", "is wenlan working", "fix wenlan".
allowed-tools: ["Bash", "mcp__plugin_wenlan_wenlan__brief", "mcp__plugin_wenlan_wenlan__list_skills"]
user-invocable: false
---

# Setup

Reached through `/wenlan`: bare `/wenlan` starts this when Wenlan is not
ready, and so does asking to set up or fix it.

Self-healing setup. Goal: two user actions max: install plugin, type `/wenlan`.
Default backend is local memory: no local model, no API key, no prompts.

## Check the skill list

For a missing skill or a count question, start here. A working Brief can
still hide an older MCP server. For a check alone, report the result and
stop. Leave installations, sharing and disabled choices alone.

1. On the same local library, compare the names in `list_skills().skills`
   with the names marked `held` in `wenlan --format json skills list`.
   If the CLI is off PATH, try `~/.wenlan/bin/wenlan`, then
   `~/.local/bin/wenlan`. Report local-only skills separately.
2. Compare the CLI's `delivered` entries for this tool with the skills
   it has enabled. Match by installed file or provider and declared name.
   A folder name can differ from the command. Recheck after providers
   load. Report missing names, disabled choices, duplicate entries and
   other providers separately. Equal totals can hide a missing skill.
3. If the held names differ, compare the connected MCP version with the
   daemon and check which binary this tool started. Report any difference
   or unavailable check. After a requested repair, repeat the comparison
   in a fresh session before reporting success.
4. If the person asked to use a skill, try it on the requested task within
   their permissions and check the result. Mark untested use as unchecked.

## Steps

Run in order. Stop and report at the first failure that needs human attention.
Otherwise, push through automatically.

### 1. Health probe

```bash
for i in 1 2 3; do
  no_proxy="127.0.0.1,localhost,${no_proxy:-${NO_PROXY:-}}" \
    curl -fsS -m 3 "${WENLAN_HOST:-http://127.0.0.1:7878}/api/health" && break
  sleep 1
done
```

- 200 OK: continue to version drift probe.
- Anything else: continue to bootstrap.

### 2. Version drift probe

Compare daemon version vs plugin manifest version:

```bash
PLUGIN_JSON="${CLAUDE_PLUGIN_ROOT}/.claude-plugin/plugin.json"
"${CLAUDE_PLUGIN_ROOT}/scripts/version-drift.sh" --health-url "${WENLAN_HOST:-http://127.0.0.1:7878}/api/health" --manifest "$PLUGIN_JSON"
```

It prints one line, `daemon=<v> expected=<v> release=<v> result=<result>`,
comparing numerically per component with build metadata (`+g<sha>`) stripped.
`older` means the daemon is older than the plugin.

- `result=same`: continue to doctor.
- If the probe cannot run because the runtime is down: continue to bootstrap.
- `result=unknown` with a healthy runtime (manifest unreadable or no version
  reported): continue to doctor; the next `/wenlan` will report the mismatch
  again if one exists.
- If mismatch, check the direction before repairing. `result=newer`: the
  daemon release is newer than the plugin release, so the plugin cache is
  stale, not the runtime. Skip the repair below (it would only reinstall the
  same-or-latest runtime and restart a healthy daemon) and go straight to the
  stop message in step 4 — update the plugin, restart, rerun.
- Only if the daemon release is older than the plugin release, repair the
  runtime (`result=older`):

```bash
npx -y wenlan@0.24.11 setup
export PATH="$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin:$PATH"
```

That is the same pinned package step 3 uses; the same platform limits and
manual fallback apply. Then continue to the health and version re-probe below.
The package deliberately installs the latest stable runtime. Do not downgrade a
newer runtime to match a stale plugin cache.

### 3. Bootstrap

Detect whether the `wenlan` CLI is installed:

```bash
[ -n "$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan)" ] && echo present || echo absent
```

If absent, install and configure local memory with the `wenlan` npm package,
pinned to this plugin's exact version. It installs the runtime into
`~/.wenlan/bin`, writes the settings, starts Wenlan, connects the AI tools it
finds and says what each got:

```bash
npx -y wenlan@0.24.11 setup
export PATH="$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin:$PATH"
```

The package supports macOS Apple Silicon, Linux x64 or ARM64, and Windows x64,
and needs Node.js. On Windows the folder is `%USERPROFILE%\.wenlan\bin`. On any other
platform, or when `npx` is missing or the command fails, do not fetch or run an
installer yourself. Stop and tell the user to install the runtime by following
<https://github.com/wenlan-app/wenlan/blob/main/docs/setup-with-ai.md#install-the-runtime>,
then run `/wenlan` again.

If present but the local runtime is down:

```bash
export PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"
wenlan background on
```

This starts Wenlan in the background and keeps its settings as they are. Do not
run `wenlan setup --basic` here: older versions erase a saved API key, local
model and Steep choice.

Once the daemon answers, run `wenlan setup --finish`, in a new shell after the
same `export PATH` line: it also turns tool sync on and brings the person's
AI-tool setup in, then prints a short report.
Show the person that report, including its `Undo` line. There is no
separate adopt step.

### 4. Re-probe health and version

If `wenlan background on` exited non-zero, print its output and stop: it
already waited for the daemon and named what went wrong. Otherwise poll for up
to 240 seconds, the budget the first-run checks use, because a first boot
downloads the embedding model (about 210 MB) before it answers:

```bash
healthy=
deadline=$((SECONDS + 240))
while [ "$SECONDS" -lt "$deadline" ]; do
  if no_proxy="127.0.0.1,localhost,${no_proxy:-${NO_PROXY:-}}" \
    curl -fsS -m 3 "${WENLAN_HOST:-http://127.0.0.1:7878}/api/health" >/dev/null 2>&1; then
    healthy=1
    break
  fi
  sleep 1
done
if [ -z "$healthy" ]; then
  W="$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
  "$W" doctor
  exit 1
fi
```

When the loop ends without a healthy answer, the doctor output names the daemon
state and where its logs are (a file path on macOS, `journalctl` on Linux);
stop there. Likely causes: the model download is still running or failed,
launchd load failure, port 7878 already in use, or a local runtime crash.

Once healthy, rerun the step 2 command. If `result` is still `older` or
`newer`, stop instead of claiming setup succeeded:

```text
Runtime and plugin versions still differ after repair; update the Wenlan plugin,
restart Claude Code, then run /wenlan again.
```

This usually means the runtime is newer than the plugin cached by the current
Claude Code process. Updating the plugin is safer than silently downgrading the
runtime, and the restart is required before this session can load new plugin
code.

### 5. Doctor

Run the Wenlan CLI doctor through the resolved binary path:

```bash
W="$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
"$W" doctor
```

Expected: local memory configured. Capture the mode string for the final report.

### 6. MCP round-trip

Call the Wenlan MCP `brief` tool as a read-only round-trip.

```text
brief()
```

If the call fails, stop and tell the person:
"wenlan-mcp did not respond. Restart Claude Code so the plugin's `.mcp.json`
respawns the server."

For a skill repair, repeat the skill list check above. If a skill is still
missing or either comparison could not run, explain the gap and stop here.

### 7. Ready report

Print:

```text
Wenlan ready.
  Runtime:  up on 127.0.0.1:7878
  Mode:     <mode from CLI doctor>
  MCP:      connected
  Data:     ~/.wenlan/  (pages, sessions; database location in docs/setup-and-data.md)
  Try:      /wenlan <what you want>, /capture <thing>, /recall <query>
```

End here. Do not invoke `/wenlan` or any other skill after the report; the
`Try:` line is the whole orientation.

## Optional upgrades

Steep keeps pages in step with their sources. It runs in two modes: On demand, where a connected AI tool does it with `/wenlan steep`, and Automatic, where Wenlan's own model does it in the background. Automatic needs a model and is not set up by default. To set it up:

Run `wenlan steep status`, help the user choose the exact Everyday and Synthesis
sources, then run `wenlan steep configure --everyday <source> --synthesis
<source>`. The CLI itself shows the task mapping and cloud/on-device disclosure
and obtains the one confirmation. Never add `--yes` unless the user already
stated that exact mapping. `wenlan steep disable` reverses the consent
without deleting the model or key.

## When to use

- Right after `/plugin install wenlan@7xuanlu-wenlan`.
- The plugin reported "Wenlan is not running" or a version mismatch and named
  `/wenlan` as the fix.
- User says "set up wenlan", "is it working", "reinstall wenlan".

## When NOT to use

- For a project update after setup, use `/brief`. Recheck reported mismatches.
- Editing one config field: rerun the CLI doctor command from Step 5 or edit the
  settings file directly.
