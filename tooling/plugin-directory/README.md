# Wenlan

**Tell one agent, and the others know it.** Wenlan remembers your decisions
and keeps docs current with sources.

It is a shared brain for you, your team and your AI agents. It is a free,
open-source alternative to Notion and Obsidian, with the best of both: pages you
can share with a team, kept as Markdown files on your computer.

With this plugin, Claude can look up what you decided, save what is worth
keeping, and keep those pages current.

## What you can type

- `/wenlan`: check the connection, or say in plain words what you want
- `/wenlan:brief`: catch up on a project
- `/wenlan:recall`: find something you saved or decided
- `/wenlan:capture`: save something
- `/wenlan:handoff`: save where you left off

## Set up

1. Install the free Wenlan app on your computer from
   [wenlan.app](https://wenlan.app).
2. For Claude Code on that computer, open Settings, Connections in the Wenlan app
   and turn on Claude Code. Restart Claude Code, then type `/wenlan` in Claude Code.
3. For Claude on the web or phone, open Settings, Connections, Web access in the
   Wenlan app and turn it on. Then connect Wenlan on this plugin's Connectors tab and
   approve it in the Wenlan window. Choose Search and write if Claude should also
   save. Keep that computer on.

## What runs and where your data goes

- The plugin contains instructions, one icon and one connector address. It has
  no hooks and no scripts, installs nothing, starts nothing in the background and
  does not change your settings. Connecting AI tools, syncing rules and skills,
  and teams are done by you in the Wenlan app.
- The instructions ask Claude to use Wenlan's own tools, to run the `wenlan`
  command to look up, save and open things in your library, and to run `git` to
  see which project you are in.
- Claude can save a decision or preference you state without being asked. Ask it
  to forget one at any time.
- If you ask for docs about a code repository, Claude reads its files and saves
  the pages in Wenlan. It does not change the repository.
- In Claude Code, the connection the Wenlan app sets up stays on your computer.
  Claude reads what it looks up, as with anything in a conversation.
- The connector address is `https://relay.wenlan.app/mcp`, Wenlan's own service. Claude
  may contact it to see whether you are signed in. It reaches your library only
  after you turn on Web access and click Allow. Then what Claude looks up or
  saves passes through that service to your computer and back.
- Web access is off by default, and you can turn it off or remove an app at any
  time.
- The Wenlan app is a separate program with its own settings. By default it
  reads the notes Claude Code and Codex keep on your computer and saves what is
  worth keeping as private memories. The AI that reads them sends them to its provider, so notes
  Codex wrote can reach Anthropic, and notes Claude Code wrote can reach OpenAI.
  `wenlan sources ai-memory stop` turns this off. Details:
  [privacy](https://github.com/wenlan-app/wenlan/blob/main/docs/PRIVACY.md).
