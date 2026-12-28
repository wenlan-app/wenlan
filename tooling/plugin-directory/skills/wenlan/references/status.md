# Connection and starting status

When the argument is empty, report status. Read only; change nothing. Run
the three checks in order; only a failed connection check stops early.

1. Project: resolve it.

   Work out the Space in this order, using your own file and shell tools, and
   stop at the first step that gives a name:

   1. The `WENLAN_SPACE` environment variable, when set (`locked-env`).
   2. The `WENLAN_DEFAULT_SPACE` environment variable, when set (`default-env`).
   3. In `~/.wenlan/spaces.toml`, the `[[mapping]]` entry whose `prefix` is the
      current folder or contains it, the longest one when several do; use its
      `space` (`cwd-config`).
   4. Inside a Git repository: the main repository's folder name, when
      `wenlan spaces show <name> --format json` succeeds (`cwd-repo`).
   5. Otherwise none: leave it empty (`unscoped`).

   Then `space` is the name.

2. Connection: call `brief` with `space` when non-empty. Success means Wenlan
   is running and this AI tool reaches it.
   - In Claude Code on the person's computer, when only this plugin's own
     server (`plugin:wenlan:wenlan`) is there, the call went through
     `relay.wenlan.app`. Say so, and that the Wenlan app can connect Claude
     Code on this computer directly, under Settings, Connections.
   - It says the Space is not resolved: the connection works, and this folder
     is not linked to a project yet. Do not guess one.
   - Any other answer from Wenlan, including an error about the Space or the
     request: the connection still works. Say Wenlan is connected but could
     not find this folder's project, and do not run setup.
   - Only when Wenlan cannot be reached at all (the call fails to connect or
     the tool is missing): say Wenlan is not running or this AI tool cannot
     reach it, and follow the **setup** workflow (step 3). It only checks, and
     tells the person what to do in the Wenlan app.
3. Waiting items: call `list_pending_revisions(limit=10)`. If exactly 10 come
   back, say "at least 10". Also run
   `"$(command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")" --format json status`.
   Its `waiting`, when there, lists files Wenlan holds back and what to do: say
   so in one line. For a Git conflict, show both versions and ask which to keep.
   Never pick or merge them yourself, and change or delete nothing before the
   person answers. Skip this when the command is missing or fails.

**New user.** When `brief` ends with a "Getting started" line, the person is
new to Wenlan: answer with that instead of the usual status. In one or two
plain sentences say that Wenlan is connected, how far they are (pages so far,
items waiting), and the one next step it names, as the exact thing to type or
do, in the person's language. Leave out the project sentence and the
waiting-changes count, and never say "steep", "distill" or other internal
words: name writing pages in plain words. For example: "Wenlan is connected.
12 items are waiting to become pages; type `/wenlan write my pages`
and I'll write them." (Chinese: `/wenlan 整理成頁面`) or "Wenlan is connected
and you have 8 pages. Ask me anything about them, like `/wenlan what do my
pages say about the trip?`". Use a real page title only when you already
know one. Do not ask them to link a project. Then stop; no second list of
examples.

Otherwise, answer in one to three short, plain sentences, the way you
would tell a person: that Wenlan is connected, which project this folder belongs to (or
that it is not linked to one yet), and how many changes wait for their OK
(leave this out when there are none). For example: "Wenlan is connected.
This folder is not linked to a project yet." No label
lines such as "Runtime:" or "Project:", nothing about a check that was
skipped or could not run, and no internal words such as runtime, daemon,
Space, MCP, tool names or HTTP status codes. Then give two concrete examples of what to type
next, one of them about pages or waiting items, for example
`/wenlan open my page on the release plan` and `/wenlan curate revisions`. Do not print the Brief body here; that is `/wenlan:brief`.

Import progress only when the user asks about an import: call
`list_pending_imports`. Never call it during plain status.

