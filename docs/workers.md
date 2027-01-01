# Worker sessions

Read this before you hand work to a worker session (on the maintainer's Mac through
Remote Control, or another agent), and when you are one. Logins, refused steps, cleaning
up and `IN-USE` files are in the root `AGENTS.md` "Real data, logins and worktrees".

A lead that hands work to a worker makes sure the worker's answer reaches the lead's
thread.

## The report

- The worker writes its final report to a file first, then sends it to the lead. On
  the Mac the file is `~/Repos/sol-reviews/helper-reports/<date>-<topic>.md`. If its
  send tool is missing or fails, it says so on its last line and stops.
- A lead that hands work to the Mac sets its own check-in when it does, so the
  work never sits unseen; a missed report is looked into and said, not waited on.
- The lead closes the worker's connection only after reading the final report. A
  closed worker cannot be messaged, so if no report arrived the lead starts a new
  worker to read the report file back, and tells the maintainer the report is missing
  rather than saying nothing.
- The worker's brief says it does not answer the maintainer's messages; the lead does.
  After the connection is closed, the maintainer's messages in the thread reach only
  the lead. If the maintainer types into a finished worker's own window, the worker
  acts on nothing: it copies the message into its report file and replies only that
  the project thread will answer.

## Who does what

- Before a design or a fix starts, look for an open PR in the same place:
  `python3 scripts/pr_open_overlaps.py <requirement id or file>...`. If there is one, agree with its
  thread who does the work. After that, the PR that opens or changes later gets a comment
  when the two change the same requirement or lines (`.github/workflows/same-place.yml`); tell
  the other thread yourself.
- Fable owns designs; Astra 6.3 (Codex, on the Mac) reviews designs; Codex builds. Who reviews a
  change: `docs/how-we-check.md`, "Every PR".
- Codex's sandbox does not stop the apps and plugins of the maintainer's ChatGPT account,
  such as Gmail, or saved rules that let a command run outside it. Start a review with
  `--disable apps --disable plugins --disable remote_plugin --disable tool_suggest
  --ignore-user-config --ignore-rules -c 'web_search="disabled"' -c 'approval_policy="never"'
  --sandbox read-only -m <model>`; build with the same and `--sandbox workspace-write`, in
  its own worktree. A test that needs the config drops `--ignore-user-config`, and one that
  needs a plugin also `--disable plugins`; the rest stays.
  Afterwards check the log for calls to a connected app.
- The lead owns a worker's result (Codex often over-tests and over-engineers): it gives
  a narrow brief and cuts tests, unused abstractions and scope beyond what the brief,
  the spec and the root `AGENTS.md` require. Real review findings are fixed, or stated with the PR
  held; never dropped.
