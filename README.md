<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="./docs/assets/readme-banner-mobile.png">
    <img src="./docs/assets/readme-banner.png" alt="Wenlan: One brain for you, your team, and your agents." width="100%">
  </picture>
</p>

<p align="center">
  <strong>Keep docs up to date and sync rules and skills to the files your agents read.</strong><br>
  Turn notes and memories into source-backed pages and reuse artifacts across sessions.
</p>

<p align="center">
  English | <a href="./README.zh-Hans.md">简体中文</a> | <a href="./README.zh-Hant.md">繁體中文</a> | <a href="./README.es-ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><strong>Download</strong></a> ·
  <a href="#start-in-30-seconds">Get&nbsp;started</a> ·
  <a href="#what-can-i-bring-in">Sources</a> ·
  <a href="#learn-more">Docs</a> ·
  <a href="https://discord.gg/nmzVTTU3HG">Discord</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml?query=branch%3Amain"><img alt="CI" src="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml/badge.svg?branch=main&event=push"></a>
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/wenlan-app/wenlan?label=release"></a>
  <a href="#license"><img alt="License: Apache-2.0 and AGPL-3.0" src="https://img.shields.io/badge/license-Apache--2.0%20%2B%20AGPL--3.0-blue.svg"></a>
</p>

<p align="center">
  <img src="./docs/assets/readme-demo.png" alt="In Claude Code, someone saves a 30-day free trial and the reason for it. Later, Codex adds the trial to the launch plan. The Launch plan page in Wenlan shows that Codex changed it today, and hovering over the citation shows the memory Claude Code saved, marked source checked. The menu switches between Private and a team." width="100%">
</p>
<p align="center">A real Wenlan 0.24.2 screen with sample data. The terminal text comes from real Claude Code and Codex runs, shortened.</p>

<a id="why-wenlan"></a>

## Why Wenlan

Wenlan is a free, open-source alternative to Notion for docs and wikis. It runs on your computer. Use the same knowledge base in your browser, desktop app, terminal and AI agents.

- **Tell one agent, and the others know it.** Save a decision and its reason from Claude Code. Later, Codex can find it, add it to your launch plan and cite it.
- **Set a rule once.** Add a line such as `- List risks first in code reviews.` to the end of your personal `~/.claude/CLAUDE.md`, and Wenlan writes it to your other connected tools’ rules files. A new single-file text skill travels the same way. You can undo both. If an AI tool saves a new skill with several files or a script, it waits for your OK.
- **Spot outdated answers.** Change the launch date in a saved memory, and Wenlan flags the FAQ that cites it.
- **Build on a past draft.** Save an SVG diagram as a page, then ask your agent for a revision later. The earlier version stays available.
- **See who changed what.** Activity, or `wenlan activity` in the terminal, lists what changed, which tool did it and what your tools read. The terminal also gives the undo command for changes that can be taken back.
- **Share with a team.** Publish selected pages, rules and skills to a server you run. Your personal memories stay out of the team library.

**Watch the demos**

- [Update the FAQ from its source (10s)](./docs/assets/wenlan-launch.mp4?raw=1)
- [Turn a Claude Code decision into a pricing card with Codex (20s)](./docs/assets/wenlan-two-agents.mp4?raw=1)

<a id="how-it-compares"></a>

### Why not just Notion, Obsidian or a rules file?

- **Notion** suits a whole company that wants polished editing and databases in a hosted workspace. Pick Wenlan if you want pages as files on your computer, and your rules and skills written into each AI tool’s own files.
- **Obsidian** suits notes you write and link yourself. Keep it: Wenlan can follow your vault, cite your notes, and leave them unedited unless you allow it.
- **One rules file** is enough for one tool in one repository. Wenlan helps when you use several tools. A repository’s own `AGENTS.md` stays with that project.

More comparisons, including memory tools: [wenlan.app/learn](https://wenlan.app/learn).

<a id="quickstart"></a>
<a id="start-in-30-seconds"></a>
<a id="start-with-the-app"></a>
<a id="open-the-wiki"></a>
<a id="desktop-app"></a>
<a id="claude-code-in-30-seconds"></a>
<a id="codex-plugin"></a>
<a id="mcp-setup"></a>
<a id="mcp-clients"></a>

<br>

## Get started

**On your own.** Start from your AI tool. No app needed.

1. Run one command (needs Node.js). It installs and starts Wenlan, connects the AI tools it finds, and brings in their rules and skills.

   ```sh
   npx -y wenlan setup
   ```

   You can add a folder of notes during setup or press Enter to skip it. If you use Codex, review the hooks offered during setup and use `/hooks` in Codex to trust the ones you want. [Other ways to install](docs/setup-and-data.md#installation).

   Later: `wenlan connect cursor` adds another tool, `wenlan sources add ~/notes` another folder. [More](docs/import-guide.md).

2. Save a decision in a connected agent. Then start a new chat in the same Space (your project workspace), with that agent or another one.

   > Save this in Wenlan: we release on Tuesdays, after the tests pass.

   > Use the release decision in Wenlan to draft the first item on our release checklist.

   With the [plugin](docs/setup-with-ai.md) these are `/capture` and `/recall`. [All commands](plugin/skills/README.md).

3. Run `wenlan open` to browse your library. **Rules** shows which tools received your instructions, and **Skills** holds your skills, plugins and connectors.

   Simple changes to personal rules and skills sync by default, with **Undo**. When a change needs a decision, review it in Wenlan, in your AI tool, or with `wenlan rules review`.

Optional: the [desktop app](https://github.com/wenlan-app/wenlan/releases/latest) for macOS, Windows and Linux adds one-press connections.

**With a team.** Run one Wenlan server. [Team server guide](docs/team-server.md).

- Members can read published pages in Wenlan or search them from an AI tool with a read-only invite.
- The owner can share rules and text skills with teammates’ tools. Members can propose changes. An owner or admin reviews rule changes, and the owner reviews skill changes.
- Owners and admins can lock safety or permission rules so Wenlan delivers them last. An AI tool can still ignore a written rule. Use repository permissions to enforce access.

**Share a page with a teammate (23s)**

https://github.com/user-attachments/assets/730f2395-0540-4d9c-9be1-563d94bf18fe

Works with Claude Code, Codex, Cursor, GitHub Copilot, Gemini CLI, and other MCP tools: [setup guide](docs/setup-with-ai.md). `wenlan connect` has no GitHub Copilot CLI option; the app sets it up. For Copilot in VS Code, use `wenlan connect vscode`.

### What your AI tools remember

- **Used while you work.** In a folder linked to a Space, Claude Code and Codex can receive up to two memories that clearly match your message. Other connected tools look them up when needed.
- **Shared between tools.** With a background model, Wenlan also reads Claude Code’s and Codex’s own memory notes by default. `wenlan sources ai-memory` shows what came in and how to take it back; add `stop` to turn it off.
- **Conflicts wait for you.** When Wenlan finds that a tool’s note contradicts a saved memory, it puts that memory on hold. See them with `wenlan memories --held` and settle them with `wenlan memories decide`.
- **Sorted by project.** Each memory shows which tool it came from. With a background model, projects with at least 20 memories sort themselves into topics.

[How memory sharing works](docs/release-notes/0.23.3.md).

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## What you can bring in

- **Files and folders:** Markdown, text, text-based PDFs, and DOCX. Import once, or have Wenlan watch the folder.
- **Obsidian and Logseq:** keep in sync or import once. Notes you wrote start on **Never**: AI reads them but does not change them.
- **Web links:** paste a link into a page and it becomes a source.
- **Gmail, Notion, Google Drive, Slack, GitHub:** your AI tool reads them and saves what matters, with a link.
- **AI chats:** decisions and findings are saved as memories. Import a ChatGPT or Claude export ZIP in the browser, or run `wenlan sources add export.zip`.
- **A code repository:** your AI tool reads the code and writes docs tied to it. [Docs for code](#code-repository-wiki).

OKF folders work too. Scanned PDFs need text extraction first. [Import guide](docs/import-guide.md).

<a id="what-makes-wenlan-distinct"></a>
<a id="why-is-wenlan-different"></a>
<a id="two-lifecycles"></a>
<a id="two-lifecycles-one-maintained-knowledge-system"></a>
<a id="local-markdown"></a>
<a id="atomic-memory"></a>
<a id="maintained-page"></a>
<a id="local-markdown-that-works-with-obsidian"></a>
<a id="keep-knowledge-current-and-preserve-history"></a>
<a id="steep-keep-knowledge-useful-as-it-changes"></a>
<a id="what-it-does-on-its-own"></a>
<a id="what-does-wenlan-build"></a>
<a id="why-it-compounds"></a>
<a id="what-is-this"></a>
<a id="what-you-get"></a>
<a id="what-can-it-do"></a>
<a id="knowledge-graph"></a>
<a id="browse-and-organize-your-knowledge"></a>
<a id="connect-your-knowledge"></a>
<a id="organize-scattered-material-into-knowledge"></a>
<a id="explore-your-personal-knowledge-graph"></a>
<a id="daily-workflow"></a>
<a id="in-everyday-use"></a>
<a id="how-wenlan-works"></a>
<a id="how-does-it-work"></a>
<a id="use-your-knowledge-with-ai"></a>
<a id="put-your-knowledge-to-work-with-ai"></a>
<a id="if-you-already-use-claude-code-on-your-notes"></a>

<br>

## How it stays organized

Your AI tool turns what you bring in into linked, cited Markdown pages and keeps them current.

<p align="center">
  <img src="./docs/assets/wenlan-updates-history.animated.svg" alt="Illustrative flow: AI chats, documents and folders (including Obsidian), code, and web content go into Steep. It writes a new page from several memories, merges duplicate pages, and updates a page with a citation it checks against the source; a locked page waits for approval. It also finds a new link and resolves a contradiction by keeping the newer statement, with the older one restorable from history. Next time you ask, your AI tool cites the updated page." width="100%">
</p>
<p>Illustration based on current update behavior; not an App screenshot.</p>

- **Pages with sources:** Wenlan refuses a page when most citations don't match. A pass is not proof.
- **Kept current:** When a source, memory, or cited code changes, pages relying on it are flagged.
- **You decide what AI may change:** Lock a page and every AI change waits for your OK. Restore any earlier version.
- **Two ways to run it:** your AI tool as it works (default), or a background model you pick. [Steep guide](docs/steep.md).
- **Skills.** Open a suggestion to see the changes, update all tools or leave it out. [Skill and plugin controls](docs/release-notes/0.23.5.md).
- **In your AI tool:** name Wenlan and ask in plain words. The plugin adds `/wenlan`. [Commands](plugin/skills/README.md).
- **In the app:** add material, edit pages, see your rules, and review changes without connecting an AI. In the browser, add folders and files from the app or `wenlan sources add`.

**A page keeps up with its source (17s)**

https://github.com/user-attachments/assets/908fb7ef-49ac-46a7-8c95-0ecae4138c38

**Check a citation (13s)**

https://github.com/user-attachments/assets/5de34d88-bc24-4718-8ee7-a78f2e65038f

**Edit a skill once, undo it for the other tools (22s)**

https://github.com/user-attachments/assets/02ec8fa5-2854-429a-acea-613bc42558f7

Already run Claude Code on a notes folder? Keep it. Wenlan adds citation checks and per-page control.

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## Docs for your code repository

In a repository, your AI tool reads the code and writes an overview and a page for each part.

```sh
cd your-repo
wenlan init
```

It connects your AI tools and asks once about a daily pull request. With the plugin, `/wenlan docs` writes them now.

- **Tied to the code:** Each key sentence points to the code lines behind it. You see when they change.
- **As a pull request:** Pages go into the repository as a pull request, when you press the button or daily.
- **Existing docs too:** The same pull request fixes doc sentences the code no longer matches.
- **Project rules too:** It also puts the project's rules into `AGENTS.md`, where teammates' AI tools read them.
- **Your edits stay:** Edits made in the repository are kept. Pages that cite your memories or chats stay out.

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## For technical readers

**One local knowledge base.** The app, CLI, and connected AI tools read and write through Wenlan’s local service. Pages are Markdown files. Memories, relationships and search indexes live in local libSQL. The service, CLI and MCP server are written in Rust. The desktop app uses Tauri with React and TypeScript. A team library serves published pages directly from the team server.

<p align="center">
  <img src="./docs/assets/wenlan-architecture.png" alt="Architecture overview: App and AI tools share a local knowledge base, with optional background enrichment models." width="100%">
</p>

- **Retrieval:** SQLite FTS5 finds exact terms and BGE embeddings in a libSQL DiskANN index find similar meaning, fused by weighted Reciprocal Rank Fusion (RRF). Base search needs no API key. Shared-entity links boost related memories, and optional cross-encoder reranking refines the order. Choosing a Space limits results to that project.
- **Graph:** With an enrichment model, entity extraction and resolution link mentions of the same person, project, or concept across sources. Label Propagation (default) or Leiden groups related topics.
- **Memories:** Findings are saved as small, separate memories, so one can be found without loading a whole conversation or page.

[Retrieval, evidence, and models](docs/technical-foundations.md).

<a id="evaluation"></a>

### Evaluation

These LongMemEval (LME) snapshots measure retrieval of saved knowledge, not AI answer quality. Recall@5 measures how much relevant material appears in the top five results.

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

On a test library with 6,000 memories and 2,100 pages, search took 0.15 s in 0.24.1, down from 9.8 s in 0.24.0. [Release notes](docs/release-notes/0.24.1.md).

On a 10,000-page test (generated pages, M2 Pro with 16 GB, v0.20.0), App search answered in 11 to 50 ms, restart took under 0.3 s, and memory peaked at about 1.2 GB. With the search fix in 0.20.1, AI-tool search found all 30 rare test words in that library.

Importing a 10,000-note Obsidian vault in 0.20.2 (invented notes, M2 Pro Mac with 16 GB, debug build, Claude Code writing the pages): searchable in 15 s, the first page in about 2 minutes, and 8 cited pages in about 4 minutes.

[Evaluation method and benchmark details](docs/eval/README.md).

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## Data and privacy

- Pages are Markdown files on your computer, and they go only where you send them.
- A team server receives the pages, rules and skills you share with it. Your personal memories and original source files stay out of the team library. Check the contents of a page before sharing it.
- Export eligible pages as an Open Knowledge Format (OKF) folder.
- A cloud AI tool may send what it retrieves to its provider, and a cloud model receives the material it processes, so local storage does not keep those interactions local.
- Usage statistics are off by default.

**Web access (experimental):** Turn on **Web access** in Settings to let web AI clients such as Claude, ChatGPT, or Muse search your library or a chosen Space, and read your rules and skills, while your computer is online. When you allow an app, choose search only or search and write; a write app can also add, edit and delete, and AI apps can ask you before each change. Queries and results pass through a relay. See the [privacy limits](docs/PRIVACY.md#pre-release-standalone-wenlan-relay-connector).

[File locations, backup, and removal](docs/setup-and-data.md#backup-and-removal) · [Network and privacy details](docs/PRIVACY.md#when-wenlan-reaches-the-network).

<a id="learn-more"></a>
<a id="whats-new"></a>

<a id="offline-queue-outbox"></a>

<br>

## Learn more

- [Get started and install](docs/setup-and-data.md#installation)
- [Connect an AI tool](docs/setup-with-ai.md)
- [Sources and imports](docs/import-guide.md)
- [Local files, backups, and offline use](docs/setup-and-data.md)
- [Privacy](docs/PRIVACY.md)
- [Doctor and issue reports](https://wenlan.app/docs/diagnostics-and-issue-reports)
- [Team server](docs/team-server.md)
- [What's new in each release](CHANGELOG.md)
- [Full documentation index](docs/README.md)

<br>

## Contributing

Join the [Discord community](https://discord.gg/nmzVTTU3HG). Report bugs or request features in [GitHub issues](https://github.com/wenlan-app/wenlan/issues); issues are public, so redact secrets and personal information.

For code and docs, see [Contributing](.github/CONTRIBUTING.md), [Security](.github/SECURITY.md), and the [Code of Conduct](.github/CODE_OF_CONDUCT.md).

<a id="code-signing-policy"></a>

<br>

## Code signing policy

See the [platform signing and notarization details](docs/code-signing.md).

<a id="license"></a>

<br>

## License

The local runtime, CLI, MCP server, shared types, and plugins use [Apache-2.0](LICENSE). The desktop app and its frontend use [AGPL-3.0-only](app/LICENSE); modified versions run as a network service must offer their source to users.

<a id="acknowledgments"></a>

<br>

## Lineage and peers

Wenlan takes its name from Wenlan Pavilion. Its direction builds on the LLM-wiki and agent-memory lineages: [Karpathy’s LLM-wiki note](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f), [Rohitg00’s proposal](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2), and [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki). For code docs, the closest peer is [OpenWiki](https://github.com/langchain-ai/openwiki); Wenlan’s daily pull request follows its pattern.
