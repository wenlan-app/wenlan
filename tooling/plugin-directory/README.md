# Wenlan

**One brain for you, your team, and your agents.** Tell one agent, and the others
know it. Wenlan remembers your decisions and keeps docs current with sources.

![In Claude Code, someone saves a 30-day free trial and the reason for it. Later, Codex adds the trial to the launch plan. The page in Wenlan shows the change and the memory it came from.](images/demo.png)

*A real Wenlan screen with sample data. The terminal text comes from real Claude
Code and Codex runs, shortened.*

## What it does for you

- **You stop repeating yourself.** Tell Claude a decision once. Codex, Cursor and your
  other AI tools can use it too, once you connect them to Wenlan.
- **Old decisions come back when you need them.** Ask what you decided and why, and
  see which memory or page the answer came from.
- **Changing your mind is easy.** Say what changed. Claude saves the new decision in
  place of the old one, and can fix the page it was on.
- **It saves as you go.** If you let Claude write to your whole library, it saves a
  decision when you settle it, and tells you in one line.
- **You can check the answers.** Ask where a page came from, and Claude lists its
  sources.

Your library is yours: pages kept as Markdown files on your computer, which you can
share with a team. Wenlan is a free, open-source alternative to Notion and Obsidian,
with the best of both.

## Ask Claude

No commands to learn. For example:

- "Does this plan go against anything we decided?"
- "What did we decide about the free trial, and why?"
- "The launch moved to March 3. Save that and update the launch page."
- "Turn this chat into a page I can use in my other AI tools."
- "Where did we leave off?"

To save and write, choose Search and write when you connect.

## Set up

Already set up Wenlan in Claude Code? You don't need this plugin there.

You need the free Wenlan app. Your library lives in it, on your computer.

1. Install the app from [wenlan.app](https://wenlan.app) and open it.
2. In the app, open Settings, Connections, Web access, and turn it on. Keep that
   computer on.
3. In Claude, connect Wenlan from this plugin's connector (in Claude Code, type
   `/mcp` and pick wenlan-web), then approve it in the Wenlan window. Choose Search
   and write if Claude should also open whole pages and save. Search only covers
   looking things up.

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
