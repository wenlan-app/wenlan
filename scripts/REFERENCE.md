# REFERENCE.md - scripts/

Long rationale moved out of `scripts/AGENTS.md` so the instruction chain stays
under Codex's 32 KiB default. Read it when the task touches these probes.

## Windows first-run probes

- A tri-state is only tri-state as far as its result travels, and a witness only
  counts if it CO-VARIES with the claim it ratifies. Two rules for the first-run
  Windows probes, and both were found by review after the tri-state landed:
  `Stop-Daemon` computed three states, printed them and returned success, so
  every caller saw one; it returns the state now and both call sites record a
  row. And `Get-ProcessTableWitness` checked "is this a process table" (pid 4,
  ten rows) to ratify "wenlan-server is not in it" — so a targeted read could
  throw its absence error while the whole-table read CONTAINED the process, and
  the negative was ratified anyway. The witness is told what it is covering; the
  listener probe cross-checks its table-derived negative with a targeted read
  for the same reason, which closes the truncated-table residual on the
  PowerShell side that `netstat` still has on the POSIX side. Disagreement
  between two reads is "could not measure", never the negative.

- Where a probe's negative depends on a timing constant, the constant is a
  measurement and the control must observe it. A refused loopback connect takes
  ~2.05 s on Windows (the SYN is retried), so `-TimeoutSec 2` turned every
  genuine refusal into a Timeout and the negative became unreachable in
  principle. `GAUNTLET_HEALTH_TIMEOUT_SEC` raises the 5 s default for a slower
  runner and is floored at it; below the floor the probe cannot return its own
  negative, which is the defect, not a tuning choice.

## Individual harnesses

For iterating on one negative control. A green here is evidence about that
harness only; it is not a sweep (`scripts/negative-controls/run-all.sh`) and
must not be reported as one.

```bash
python3 scripts/negative-controls/posix-probes-negative-controls.py
bash    scripts/negative-controls/lib-ps1-negative-controls.sh
python3 scripts/negative-controls/authenticode-step-receipt.py
python3 scripts/negative-controls/a-drift-guard-inventory.py
python3 scripts/negative-controls/a-drift-guard-replica.py
bash    scripts/negative-controls/port-precheck-controls.sh
bash    scripts/negative-controls/dev-runtime-scan-controls.sh
bash    scripts/negative-controls/dev-runtime-record-controls.sh
bash    scripts/negative-controls/dev-runtime-stage-controls.sh
bash    scripts/negative-controls/dev-runtime-lock-race-controls.sh
python3 scripts/negative-controls/windows-probes-negative-controls.py
```

## Scratch runs

For a worker or agent job (Codex included), linked from the root `AGENTS.md`.

- The worker AI tool runs in its own session under its native login. Never copy its
  login files into a temporary home for that session.
- Every Wenlan process the job starts for testing (daemon, CLI, MCP) is scratch: first
  unset the tool-folder variables as `scripts/product-check.sh` does, then start the
  daemon with `scripts/real-data-daemon.sh` on a real-data copy or a fresh setup laid
  out as `product-check.sh --fresh` builds it (the script stays running, so run it in the
  background; ending it stops the daemon), run each command as
  `scripts/scratch-run.py <copy> -- <command>` (it checks the folders and the daemon
  first; on a Mac it also blocks writes to the real home and the real Wenlan's port, and
  elsewhere nothing blocks a write, so it refuses where it sees a real library), and
  start `wenlan-mcp --origin-url "$WENLAN_HOST"` the same way. For a signed-in
  Codex chat add `--own-login` (Mac only; the script's header says what it needs), and
  give Codex the copy's Wenlan with `-c mcp_servers.wenlan...` and its `--origin-url`.
  Claude Code has no such mode. Off a Mac a
  command can still reach real AI-tool settings by a full path: read what it writes first.
- The worker's own Wenlan tools stay on the real library, so it uses them only for what
  the brief asks (such as saving a handoff), never to test a change.
- What a test must isolate and check is in the root
  `AGENTS.md` "Real data, logins and worktrees". For a scratch daemon, the CLI reads `WENLAN_HOST` (a full URL such as
  `http://127.0.0.1:17917`, not a port), `wenlan-mcp` takes `--origin-url`, and a
  `WENLAN_DATA_DIR` other than the installed app's root puts the default pages folder
  at `$WENLAN_DATA_DIR/pages`; such a daemon refuses a `knowledge_path` inside the
  real pages folder.

## Lock owner probe: four statuses

`lock_owner_file_appeared` is the one probe here with FOUR statuses, and the
  fourth is not decoration: `0` an owner appeared, `1` the lock DIRECTORY went
  away while waiting, `2` the directory could not be read, `3` the lock is still
  there and still names nobody. 1 and 3 were one status, and the caller refused
  on both — while the source comment promised 1 would go round again and let
  `mkdir` arbitrate. A lock that was released mid-wait is not an unattributable
  lock; a lock that is still standing with no owner in it is, and recovering
  THAT is how two commands come to share a lock directory. When a fourth answer
  exists, spell it; folding it into a neighbour is the same defect as folding
  "could not measure" into "no".

## Real-setup copy

`real-data-copy.sh` copies the person's database, pages, embedding model, three
settings, the AI tools' rule and skill files (no settings or logins) and the rules
sync, and `real-data-copy-seal.py` switches off what reaches outside. `real-data-daemon.sh` checks the copy again before every start, downloads no
model, and is refused unless its data root and pages are inside the copy. After
changing these, run `scripts/real-data-copy.test.ts` with `WENLAN_BIN_DIR` and
`FASTEMBED_CACHE_DIR` set. It adds a minute of `lsof` samples; they miss brief opens,
so they do not prove the copy is isolated.
