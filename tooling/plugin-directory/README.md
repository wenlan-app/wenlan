# Wenlan

**Tell one agent, and the others know it.** Wenlan remembers your decisions
and keeps docs current with sources.

![In Claude Code, someone saves a 30-day free trial and the reason for it. Later, Codex adds the trial to the launch plan. The page in Wenlan shows the change and the memory it came from.](images/demo.png)

*A real Wenlan screen with sample data. The terminal text comes from real Claude
Code and Codex runs, shortened.*

## Ask Claude

- "Save this in Wenlan: we release on Tuesdays, after the tests pass."
- "What did we decide about the free trial, and why?"
- "Write a page about our launch plan from this chat."
- "Where did we leave off?"

To save and write, choose Search and write when you connect.

What you save here is there for your other AI tools too, once you connect them to
Wenlan. It is a free, open-source alternative to Notion and Obsidian, with the best
of both: pages you can share with a team, kept as Markdown files on your computer.

## Set up

Already set up Wenlan in Claude Code? You don't need this plugin there.

You need the free Wenlan app. Your library lives in it, on your computer.

1. Install the app from [wenlan.app](https://wenlan.app) and open it.
2. In the app, open Settings, Connections, Web access, and turn it on. Keep that
   computer on.
3. In Claude, connect Wenlan from this plugin's connector, then approve it in the
   Wenlan window. Choose Search and write if Claude should also open whole pages
   and save. Search only covers looking things up.

## Shortcuts

- `/wenlan`: check the connection, or ask for a page in plain words
- `/wenlan:brief`: catch up on a project
- `/wenlan:recall`: find something you saved or decided
- `/wenlan:capture`: save something
- `/wenlan:handoff`: save where you left off

## What runs and where your data goes

- The plugin is five short instruction files, two pictures and one connector address.
  It has no hooks and no scripts, runs no commands, installs nothing and changes
  no settings.
- The connector is `https://relay.wenlan.app/mcp`, Wenlan's own service. Claude may
  contact it to see whether you are signed in. It reaches your library only after
  you turn on Web access and click Allow. Then what Claude looks up or saves passes
  through that service to your computer and back, and Claude reads it as part of
  the conversation.
- You choose whether an app may only search or also write. These skills save,
  change or delete only what you ask for. When you allow writing to your whole
  library, the connector itself also asks Claude to save a decision you clearly
  settle and to tell you in one line. It also tells Claude to follow the working
  rules and use the skills you keep in Wenlan, and lets Claude suggest changes to
  them; a plain rule change takes effect at once, and you can undo it.
- Web access is off by default. You can turn it off or remove an app at any time.
- The Wenlan app is a separate program with its own settings. By default it reads
  the notes Claude Code and Codex keep on your computer and saves what is worth
  keeping as private memories. The AI that reads them sends them to its provider,
  so notes Codex wrote can reach Anthropic, and notes Claude Code wrote can reach
  OpenAI. The [privacy page](https://github.com/wenlan-app/wenlan/blob/main/docs/PRIVACY.md) says how to turn this off, and covers
  the rest.
