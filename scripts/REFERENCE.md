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
