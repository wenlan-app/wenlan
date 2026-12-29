<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="./docs/assets/readme-banner-mobile.png">
    <img src="./docs/assets/readme-banner.png" alt="Wenlan: One brain for you, your team, and your agents." width="100%">
  </picture>
</p>

<p align="center">
  <strong>Tell one agent, and the others know it.</strong><br>
  It remembers your decisions, keeps docs current with sources, and syncs rules and skills to your agents.
</p>

<p align="center">
  English | <a href="./docs/readme/README.zh-Hans.md">简体中文</a> | <a href="./docs/readme/README.zh-Hant.md">繁體中文</a> | <a href="./docs/readme/README.es-ES.md">Español</a>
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
<p align="center">A real Wenlan screen with sample data. The terminal text comes from real Claude Code and Codex runs, shortened.</p>

<a id="why-wenlan"></a>

## Why Wenlan

Claude Code doesn't know what you told Codex. Your teammate's agent knows neither. And your docs still show last month's answer.

Wenlan is a shared brain for you, your team and your AI agents. It is a free, open-source alternative to Notion and Obsidian, with the best of both: pages you can share with a team, kept as Markdown files on your computer.

Like an LLM wiki, it turns your notes and what your agents remember into pages that cite their sources. Use them from the browser, desktop app, terminal or AI tool.

- **Save a decision once.** Tell Claude Code, and Codex can find it, use it and cite it.
- **Set a rule or skill once.** Wenlan [writes it to your other connected tools](https://wenlan.app/docs/rules-and-skills).
- **Pages catch up together.** Ask an agent to fix one page, and the others can stay wrong. When you change a decision, Wenlan changes the sentences that contradict it on the pages that cite it and leaves the rest as they were. That needs automatic Steep; without it, Wenlan flags those pages and your AI tool can update them.
- **Trust what you read.** Wenlan checks each cited sentence against its source and marks weak matches.
- **Share what you pick.** Publish pages, rules and skills to your team. Your personal memories stay with you.

**Tell Codex a new date, and the pages catch up (18s)**

https://github.com/user-attachments/assets/e4247c96-6946-49df-acd2-e3602854dc92

Real Wenlan screens with sample data. Codex’s reply comes from a real run of the same steps.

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

Prefer an app? [Download it for macOS, Windows or Linux](https://github.com/wenlan-app/wenlan/releases/latest). It offers to connect your AI tools, GitHub Copilot included. Then go to step 2.

1. Run one command (needs Node.js, no API key). It installs Wenlan, connects the AI tools it finds, and brings in their rules and skills. You can [remove it later](docs/setup-and-data.md#backup-and-removal). In Codex, run `/hooks` once to trust Wenlan's hooks.

   ```sh
   npx -y wenlan setup
   ```

2. Tell one agent something, then ask another about it.

   > **Claude Code:** Save this in Wenlan: we release on Tuesdays, after the tests pass.

   > **Codex, later:** Use the release decision in Wenlan to draft our release checklist.

3. Run `wenlan open` to see your library in the browser.

Use Claude? Find Wenlan in Claude's plugin directory. It needs the Wenlan app open on your computer, with Web access on. Already set up in Claude Code? You don't need it there.

Works with Claude Code, Codex, Cursor, GitHub Copilot, Gemini CLI and other MCP tools: [setup guide](docs/setup-with-ai.md). [Other ways to install](docs/setup-and-data.md#installation).

<a id="how-it-compares"></a>

<br>

## Why not just Notion, Obsidian or a rules file?

- **Notion** suits a whole company that wants polished editing and databases in a hosted workspace. Wenlan keeps pages as files on your computer, and your AI agents read them, update them and cite their sources.
- **Obsidian** suits notes you write and link yourself. Wenlan has your AI agents help write them and keep them current. Already have a vault? Wenlan can follow it.
- **One rules file** is enough for one tool in one repository. Wenlan helps when you use several tools.

[More comparisons](https://wenlan.app/learn).

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## What you can bring in

- **Files and folders:** Markdown, text, text-based PDF and DOCX. Import once, or have Wenlan watch the folder.
- **Obsidian and Logseq:** Wenlan follows your vault. Your notes stay unedited unless you allow it.
- **Web links:** paste a link into a page and it becomes a source.
- **AI chats:** ChatGPT and Claude export ZIPs.
- **Gmail, Notion, Google Drive, Slack, GitHub:** your AI tool reads them and saves what matters, with a link.
- **A code repository:** your AI tool writes [docs tied to the code](#code-repository-wiki).

[Import guide](docs/import-guide.md).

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

## How pages stay current

Your AI tool turns what you bring in into linked pages with sources. Wenlan tracks which sources each page cites, so it knows which pages a change affects.

**Steep** updates those pages together. Tell your AI tool "steep my Wenlan pages", and it:

1. updates the flagged pages from their current sources,
2. works new notes into the right pages, or starts a new page,
3. has Wenlan check the citations before it saves a page.

To have this happen by itself, turn on automatic Steep and choose a local or cloud model. It works while your computer is idle, and can also merge repeated memories that AI wrote.

- **A match is not proof:** The citation check compares words. Wenlan refuses an AI-written page when most of its citations don't match.
- **One answer, not two:** When Claude Code's or Codex's own notes disagree with a saved memory, Wenlan can stop using that memory until you pick the right one.
- **You decide:** Lock a page, and every AI change to it waits for your OK. Some updates to pages you wrote wait too. You can restore any earlier version of a page, and run `wenlan activity` to see which tool changed what.
- **Decisions come back by themselves:** Link a folder to a Space, your area for one project. Codex, and Claude Code with the [Wenlan plugin](docs/setup-with-ai.md#claude-code), then get the saved memories that clearly match your message.

[How it works](docs/steep.md).

<a id="team"></a>

<br>

## With a team

- **Your own server:** Run one Wenlan server on a computer you control.
- **Pages:** Teammates read published pages in Wenlan, or from their own AI tools with a read-only invite.
- **Rules and skills:** The owner can share rules and text skills with everyone, and members can propose changes for review. An AI tool can still ignore a written rule, so use repository permissions to enforce access.

[Team server guide](docs/team-server.md).

**Share one page with a teammate (23s)**

https://github.com/user-attachments/assets/e4ffeaeb-a919-4990-ab8b-50d7c3dd1758

Real Wenlan screens with sample data.

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## Docs for your code repository

```sh
cd your-repo
wenlan init
```

Your AI tool writes an overview and a page for each part, and links key sentences to the code behind them. When the code changes, you see which sentences need another look. You can publish updates as a pull request, which also fixes sentences in your existing docs that the code no longer matches. Your own edits in the repository are kept, and pages that cite your private memories are left out.

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## Data and privacy

- Your library is on your computer. Pages are Markdown files.
- A cloud AI tool may send what it reads from Wenlan to its provider, like any file it reads.
- A team server receives only what you share with it. Read a page before you share it.
- **Automatic Steep** is off on new installs. If you turn it on, Wenlan also reads your conversations with Claude Code and Codex, and saves points as memories. Any cloud model you choose receives the text it works on. Anthropic receives text from those conversations and from your AI tools' own notes, through your Anthropic model or your installed Claude Code. On a Mac or Linux computer that never had Claude Code, your signed-in Codex can do it instead, and OpenAI receives that text. `wenlan steep disable` turns it off.
- **Your AI tools' own notes.** Wenlan reads the notes Claude Code and Codex keep on this computer, never changes them, and saves what is worth keeping as private memories. With automatic Steep on and one of those set up, its provider receives them as described above. Otherwise your next Claude Code or Codex conversation reads them, so that tool's provider receives them, including notes the other tool wrote. `wenlan sources ai-memory stop` turns it off.
- When you hand off work, Wenlan can add later messages from that conversation to it, even with automatic Steep off.
- Usage statistics are off by default.
- **Web access (experimental)** lets web AI apps such as Claude or ChatGPT use your library through a relay. It is off until you turn it on. An app you allow to write also saves a decision you settle in its chat, with your words, tells you in one line, and takes it back if you say so.

[Privacy details](docs/PRIVACY.md) · [Backup and removal](docs/setup-and-data.md#backup-and-removal)

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## For technical readers

Written in Rust, with a Tauri and React desktop app. The app, CLI and MCP server share one local service. Search combines exact words (SQLite FTS5) and meaning (local embeddings), and needs no API key. [Retrieval, evidence and models](docs/technical-foundations.md).

<a id="evaluation"></a>

Retrieval on LongMemEval. It measures whether the right saved knowledge is found, not AI answer quality. [Method](docs/eval/README.md).

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

<a id="learn-more"></a>
<a id="whats-new"></a>
<a id="offline-queue-outbox"></a>

<br>

## Learn more

[Documentation](docs/README.md) · [What's new](CHANGELOG.md) · [Report a problem](https://wenlan.app/docs/diagnostics-and-issue-reports) · [Discord](https://discord.gg/nmzVTTU3HG) · [Contributing](.github/CONTRIBUTING.md) · [Security](.github/SECURITY.md) · [Code of Conduct](.github/CODE_OF_CONDUCT.md)

<a id="code-signing-policy"></a>

[Code signing](docs/code-signing.md)

<a id="license"></a>

<br>

## License

The local runtime, CLI, MCP server, shared types and plugins use [Apache-2.0](LICENSE). The desktop app and its frontend use [AGPL-3.0-only](app/LICENSE).

<a id="acknowledgments"></a>

Wenlan is named after Wenlan Pavilion. It builds on [Karpathy’s LLM-wiki note](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f), [Rohitg00’s proposal](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2) and [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki). Its code docs follow [OpenWiki](https://github.com/langchain-ai/openwiki).
