# Wenlan

**Tell one agent, and the others know it.** Wenlan remembers your decisions,
keeps docs current with sources, and syncs rules and skills to your agents.

It is a shared brain for you, your team and your AI agents. It is a free,
open-source alternative to Notion and Obsidian, with the best of both: pages you
can share with a team, kept as Markdown files on your computer.

With this plugin, Claude can look up what you decided, save what is worth
keeping, and keep those pages current.

## What you can type

- `/wenlan`: check the connection, set up, or say in plain words what you want
- `/wenlan:brief`: catch up on a project
- `/wenlan:recall`: find something you saved or decided
- `/wenlan:capture`: save something
- `/wenlan:handoff`: save where you left off

## Set up

1. Install the free Wenlan app on your computer from
   [wenlan.app](https://wenlan.app).
2. In Claude Code on that computer, type `/wenlan`. It connects Claude Code to
   Wenlan on the same computer after you agree.
3. For Claude on the web or phone, open Settings, Connections, Web access in the
   Wenlan app and turn it on. Then connect Wenlan on this plugin's Connectors tab and
   approve it in the Wenlan window. Choose Search and write if Claude should also
   save. Keep that computer on.

## What runs and where your data goes

- The plugin contains instructions, one icon and one connector address. It has
  no hooks and no scripts of its own. The instructions ask Claude to run the
  `wenlan` command, to check Wenlan at `127.0.0.1`, and to run `git` to see
  which project you are in.
- Setup starts Wenlan in the background. The first start downloads a search model
  of about 210 MB. If you agree, setup also connects the AI tools it finds on your
  computer, brings in their rules and skills, and keeps them in sync.
- Claude can save a decision or preference you state without being asked. Ask it
  to forget one at any time.
- Wenlan also reads the notes Claude Code and Codex keep on your computer, never
  changes them, and saves what is worth keeping as private memories. The AI that
  reads them sends them to its provider, so notes Codex wrote can reach Anthropic,
  and notes Claude Code wrote can reach OpenAI. `wenlan sources ai-memory stop`
  turns this off.
- If you ask for docs about a code repository, Claude reads its files. It pushes a
  branch and opens a GitHub pull request only after you say yes.
- In Claude Code, Wenlan's local connection stays on your computer. Claude reads
  what it looks up, as with anything in a conversation.
- The connector address is `https://relay.wenlan.app/mcp`. Claude may contact it to
  see whether you are signed in. It reaches your library only after you turn on
  Web access and click Allow. Then what Claude looks up or saves passes through
  that service to your computer and back.
- Web access is off by default, and you can turn it off or remove an app at any
  time. Details: [privacy](https://github.com/wenlan-app/wenlan/blob/main/docs/PRIVACY.md).
