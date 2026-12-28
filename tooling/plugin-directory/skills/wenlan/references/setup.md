# Setup

Reached through `/wenlan`: bare `/wenlan` starts this when Wenlan is not
ready, and so does asking to set up or fix it.

Self-healing setup. Goal: the user only types `/wenlan`.
The library is stored on this computer, and there is no key to enter or AI model
to choose. What an AI tool reads from it can go to that tool's provider.

## Claude on the web or phone

On claude.ai, on the phone or in a cloud session, any shell you have is not
the person's computer. Skip the steps below and run no command. Call `brief`
once. If it answers, Wenlan is connected: say so and stop. If the tool is
missing or the call fails, tell the person how to connect:

1. In the Wenlan app on the computer that holds the library, open Settings,
   Connections, Web access, and turn it on. Keep that computer on.
2. In Claude, open this plugin's Connectors tab and connect Wenlan.
3. Approve it in the Wenlan window that names the app asking. Choose Search
   and write if Claude should also save. If the page shows a code instead,
   type it in the Wenlan app under Settings, Connections, Web access, Have a
   code?

Tell them first that what Claude looks up or saves this way passes through
`relay.wenlan.app`. Without the Wenlan app, they install it from
<https://wenlan.app>.

## Check the skill list

For a missing skill or a count question, start here. A working Brief can
still hide an older MCP server. For a check alone, report the result and
stop. Leave installations, sharing and disabled choices alone.

1. On the same local library, compare the names in `list_skills().skills`
   with the names marked `held` in `wenlan --format json skills list`.
   Try `~/.wenlan/bin/wenlan` if the CLI is off PATH. Report local-only
   skills separately.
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

If the person runs Wenlan at another address, skip to Doctor
and report that address at the end.

```bash
for i in 1 2 3; do
  no_proxy="127.0.0.1,localhost,${no_proxy:-${NO_PROXY:-}}" \
    curl -fsS -m 3 http://127.0.0.1:7878/api/health && break
  sleep 1
done
```

- 200 OK: continue to doctor.
- Anything else: continue to bootstrap.

### 2. Bootstrap

Detect whether the `wenlan` CLI is on PATH:

```bash
{ command -v wenlan >/dev/null 2>&1 || [ -x "$HOME/.wenlan/bin/wenlan" ]; } && echo present || echo absent
```

If absent, the runtime is not installed. Do not fetch or run an installer
yourself. Stop and ask the person to install the free Wenlan app from
<https://wenlan.app>, then run `/wenlan` again.

If present but the local runtime is down:

```bash
export PATH="$HOME/.wenlan/bin:$PATH"
wenlan background on
```

This starts Wenlan in the background and keeps its settings as they are. Do not
run `wenlan setup --basic` here: older versions reset those settings.

Once the daemon answers, tell the person that `wenlan setup --finish` connects
the AI tools found on this computer to Wenlan, turns tool sync on and brings
their AI-tool setup in. Run it only after they say yes. It prints a short report.
Show the person that report, including its `To undo` line. There is no
separate adopt step.

### 3. Re-probe health

If `wenlan background on` exited non-zero, print its output and stop: it
already waited for the daemon and named what went wrong. Otherwise poll for up
to 240 seconds, the budget the first-run checks use, because a first boot
downloads the embedding model (about 210 MB) before it answers:

```bash
healthy=
deadline=$((SECONDS + 240))
while [ "$SECONDS" -lt "$deadline" ]; do
  if no_proxy="127.0.0.1,localhost,${no_proxy:-${NO_PROXY:-}}" \
    curl -fsS -m 3 http://127.0.0.1:7878/api/health >/dev/null 2>&1; then
    healthy=1
    break
  fi
  sleep 1
done
if [ -z "$healthy" ]; then
  W="$(command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
  "$W" doctor
  exit 1
fi
```

When the loop ends without a healthy answer, the doctor output names the daemon
state and where its logs are (a file path on macOS, `journalctl` on Linux);
stop there. Likely causes: the model download is still running or failed,
launchd load failure, port 7878 already in use, or a local runtime crash.

### 4. Doctor

Run the Wenlan CLI doctor through the resolved binary path:

```bash
W="$(command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
"$W" doctor
```

Expected: local memory configured. Capture the mode string for the final report.

### 5. MCP round-trip

Call the Wenlan MCP `brief` tool as a read-only round-trip.

```text
brief()
```

Then check Claude Code's MCP settings, even when the call passes. Use the local
server, which keeps the connection on this computer. If it is listed and the
call passed, continue. If the call fails, do not assume the MCP server is missing:
- If the only `wenlan` entry is this plugin's (`plugin:wenlan:wenlan`, at
  `relay.wenlan.app`), the local server is absent. That entry asking for a
  sign-in is expected; the local server does not need it.
- If the local `wenlan` server is absent, ask the person once, then run
  `wenlan connect claude-code`.
- If it is listed but disabled, ask the person to enable it; do not run connect.
- If it is listed and enabled, explain that Claude Code could not reach Wenlan.
  Ask them to check that Wenlan is running and the server entry is configured
  correctly; do not run connect unless the server is absent.
After the person adds or enables the server, ask them to restart Claude Code,
then run `/wenlan` again.

For a skill repair, repeat the skill list check above. If a skill is still
missing or either comparison could not run, explain the gap and stop here.

### 6. Ready report

Print:

```text
Wenlan ready.
  Runtime:  up on 127.0.0.1:7878
  Mode:     <mode from CLI doctor>
  MCP:      connected
  Data:     ~/.wenlan/  (pages, sessions; database location in docs/setup-and-data.md)
  Try:      /wenlan <what you want>, /wenlan:capture <thing>, /wenlan:recall <query>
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

- Right after the Wenlan app set this tool up.
- A Wenlan skill reported "Wenlan is not running" and named `/wenlan` as the
  fix.
- User says "set up wenlan", "is it working", "reinstall wenlan".

## When NOT to use

- For a project update after setup, use `/wenlan:brief`. Recheck reported mismatches.
- Editing one config field: rerun the CLI doctor command from Step 4 or edit the
  settings file directly.
