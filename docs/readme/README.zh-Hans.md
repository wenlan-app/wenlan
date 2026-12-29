<!-- README_SYNC: source=README.md sha256=40252ee44a31575a632229ad4eaf0a708a8a316648d099b1fa8f78d57e9f7486 -->

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="../assets/readme-banner-zh-Hans-mobile.png">
    <img src="../assets/readme-banner-zh-Hans.png" alt="文澜：你、团队和智能体共用一个大脑。" width="100%">
  </picture>
</p>

<p align="center">
  <strong>告诉一个智能体，其他的也都知道。</strong><br>
  它记得你的决定，让文档保持最新、附上出处，并把规则和技能同步给你的智能体。
</p>

<p align="center">
  <a href="../../README.md">English</a> | 简体中文 | <a href="./README.zh-Hant.md">繁體中文</a> | <a href="./README.es-ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><strong>下&#8288;载</strong></a> ·
  <a href="#start-in-30-seconds">开&#8288;始&#8288;使&#8288;用</a> ·
  <a href="#what-can-i-bring-in">来&#8288;源</a> ·
  <a href="#learn-more">文&#8288;档</a> ·
  <a href="https://discord.gg/nmzVTTU3HG">Discord</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml?query=branch%3Amain"><img alt="CI" src="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml/badge.svg?branch=main&event=push"></a>
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/wenlan-app/wenlan?label=release"></a>
  <a href="#license"><img alt="许可证：Apache-2.0 与 AGPL-3.0" src="https://img.shields.io/badge/license-Apache--2.0%20%2B%20AGPL--3.0-blue.svg"></a>
</p>

<p align="center">
  <img src="../assets/readme-demo-zh-Hans.png" alt="在 Claude Code 存下 30 天免费试用和原因。之后 Codex 把试用加进上市计划。文澜的“上市计划”页面显示今天由 Codex 修改，光标移到出处上，就能看到 Claude Code 存下的记忆，并标注“出处核对过”。菜单可以在私人和团队之间切换。" width="100%">
</p>
<p align="center">文澜的真实画面，内容为示例。终端文字来自真实的 Claude Code 和 Codex 运行记录，有删减。</p>

<a id="why-wenlan"></a>

## 为什么用文澜

Claude Code 不知道你告诉过 Codex 什么，队友的智能体两边都不知道，文档上写的还是上个月的答案。

文澜是你、团队和智能体共用的大脑。它是 Notion 和 Obsidian 的免费开源替代方案，兼具两者的优点：页面可以分享给团队，并以 Markdown 文件存在你的电脑上。

它像 LLM wiki 一样，把你的笔记和智能体记住的事整理成有出处的页面。你可以从浏览器、桌面版、终端或 AI 工具使用这些页面。

- **决定只需存一次。** 告诉 Claude Code，Codex 也找得到、用得上，还能附上出处。
- **规则和技能只需设一次。** 文澜会[把它写入其他已连接的工具](https://wenlan.app/docs/rules-and-skills)。
- **相关页面一起更新。** 让智能体改一页，其他页可能还是旧的。你改了决定，文澜会在引用它的页面上改掉与它矛盾的句子，其余内容保持不变。这需要开启自动沉淀；没打开时，文澜会标出这些页面，你的 AI 工具可以更新它们。
- **读得放心。** 文澜会把每个附引用的句子与来源比对，标出对不太上的地方。
- **只分享你选的。** 把页面、规则和技能发布给团队。个人记忆仍留在你这里。

**告诉 Codex 新日期，页面就跟上（18 秒）**

https://github.com/user-attachments/assets/e4247c96-6946-49df-acd2-e3602854dc92

文澜的真实画面，内容为示例。Codex 的回复取自相同步骤的实际运行结果。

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

## 开始使用

想直接用 App？[下载 macOS、Windows 或 Linux 版](https://github.com/wenlan-app/wenlan/releases/latest)。它会询问是否连接你的 AI 工具，包括 GitHub Copilot。然后从第 2 步开始。

1. 运行一行命令（需要 Node.js，不需要 API key）。它会装好文澜，连上找到的 AI 工具，并把这些工具的规则和技能带进来。之后随时可以[移除](../setup-and-data.zh-Hans.md#backup-and-removal)。使用 Codex 时，请在 Codex 运行一次 `/hooks`，信任文澜的 hooks。

   ```sh
   npx -y wenlan setup
   ```

2. 告诉一个智能体一件事，再问另一个。

   > **Claude Code：** 存到文澜：我们每周二发版，测试过了才发。

   > **之后在 Codex：** 请根据文澜里的发版决定，写出我们的发版检查清单。

3. 运行 `wenlan open`，在浏览器查看你的图书馆。

使用 Claude？在 Claude 的插件目录中就能找到 Wenlan。使用时，电脑上的 Wenlan 要保持打开，并开启“网页访问”。已经在 Claude Code 里设置过 Wenlan？那里就不需要它。

支持 Claude Code、Codex、Cursor、GitHub Copilot、Gemini CLI 和其他 MCP 工具：[设置说明](../setup-with-ai.md)。[其他安装方式](../setup-and-data.zh-Hans.md#installation)。

<a id="how-it-compares"></a>

<br>

## 为什么不用 Notion、Obsidian 或一份规则文件就好？

- **Notion** 适合全公司使用，编辑体验和数据库都很成熟，内容放在它的云端。文澜把页面存成你电脑上的文件，你的智能体可以读取和更新，并附上出处。
- **Obsidian** 适合自己写、自己链接的笔记。文澜让你的智能体帮忙写，并保持最新。已经有 Obsidian 库？文澜可以跟着它更新。
- **一份规则文件** 对一个工具、一个代码仓库就够了。如果你同时用好几个工具，文澜就能帮上忙。

[更多比较](https://wenlan.app/learn)。

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## 能带进什么

- **文件和文件夹：** Markdown、文本文件、文本型 PDF 和 DOCX。导入一次，或让文澜持续留意这个文件夹。
- **Obsidian 和 Logseq：** 文澜会跟着你的笔记库更新。没有你的允许，不会修改你的笔记。
- **网页链接：** 在页面里粘贴链接，就会成为来源。
- **AI 对话：** ChatGPT 和 Claude 导出的 ZIP。
- **Gmail、Notion、Google Drive、Slack、GitHub：** 你的 AI 工具读取后存下重点，附上链接。
- **代码仓库：** 你的 AI 工具写出[对应到代码的文档](#code-repository-wiki)。

[导入指南](../import-guide.md)。

<a id="what-makes-wenlan-distinct"></a>
<a id="两套生命周期一个持续维护的知识系统"></a>
<a id="原子记忆"></a>
<a id="持续维护的页面"></a>
<a id="与-obsidian-共存的本地-markdown"></a>
<a id="持续更新知识并保留历史"></a>
<a id="这是什么"></a>
<a id="浏览和整理个人知识"></a>
<a id="让知识彼此连接"></a>
<a id="探索你的个人知识图谱"></a>
<a id="从关键词语义与关联找回正确内容"></a>
<a id="用-ai-延续已有知识"></a>
<a id="让-ai-接续已有知识"></a>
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

## 页面怎么保持最新

你的 AI 工具会把你带进来的内容整理成互相链接、附上来源的页面。文澜记得每一页引用了哪些来源，所以知道一项改变会影响哪些页面。

**沉淀**（Steep）会把这些页面一起更新。告诉你的 AI 工具“沉淀我的文澜页面”，它就会：

1. 按当前的来源，更新被标出的页面；
2. 把新笔记放进合适的页面，或另开新页；
3. 保存前，由文澜核对引用。

想让这些事自动进行，可以开启自动沉淀，并选一个本地或云端模型。它会在电脑空闲时工作，也可以合并 AI 写下的重复记忆。

- **对得上不等于正确：** 引用核对比的是文字。AI 写的页面如果大多数引用都对不上，文澜不会保存。
- **答案只有一个：** Claude Code 或 Codex 自己的笔记和已存的记忆说法不同时，文澜可以先停用那条记忆，等你选出正确的。
- **由你决定：** 锁定一页，AI 的每个修改都等你同意。你自己写的页面，有些更新也会先等你同意。你可以把页面还原到之前的任何版本，也可以运行 `wenlan activity`，看哪个工具改了什么。
- **决定会自己回来：** 把文件夹链接到空间（一个项目专属的区域）。之后 Codex，以及装了[文澜插件](../setup-with-ai.md#claude-code)的 Claude Code，会自动收到与你这条消息明确相符的记忆。

[运作方式](../steep.md)。

<a id="team"></a>

<br>

## 团队使用

- **自己的服务器：** 在你自己管理的电脑上搭建一台文澜服务器。
- **页面：** 队友可以在文澜读取已发布的页面，或用只读邀请从自己的 AI 工具读取。
- **规则和技能：** 所有者可以把规则和文本技能分享给所有人，成员可以提出变更，交由审核。AI 工具仍可能忽略写下的规则，请用仓库权限落实访问控制。

[团队服务器说明](../team-server.md)。

**与队友分享一个页面（23 秒）**

https://github.com/user-attachments/assets/e4ffeaeb-a919-4990-ab8b-50d7c3dd1758

文澜的真实画面，内容为示例。

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## 帮代码仓库写文档

```sh
cd your-repo
wenlan init
```

你的 AI 工具会写一篇总览，每个部分再各写一个页面，并把重点句子连到背后的代码。代码变了，你看得到哪些句子需要再确认。你可以用 pull request 发布更新，它也会修正现有文档中与代码不再相符的句子。你在仓库里做的修改会保留，引用你私人记忆的页面不会放进去。

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## 数据与隐私

- 你的图书馆在你的电脑上，页面是 Markdown 文件。
- 云端 AI 工具可能会把从文澜读到的内容传给它的服务商，和它读取其他文件时一样。
- 团队服务器只会收到你分享给它的内容。分享前请先检查页面内容。
- **自动沉淀**在新安装时是关闭的。开启后，文澜也会读取你与 Claude Code 和 Codex 的对话，并把重点存成记忆。你选的云端模型会收到它要处理的文字。Anthropic 会通过你的 Anthropic 模型，或你电脑上已安装的 Claude Code，收到这些对话和 AI 工具自己笔记的文字。如果这台 Mac 或 Linux 电脑从没有过 Claude Code，可以改由你已登录的 Codex 来做，这些文字就会由 OpenAI 收到。运行 `wenlan steep disable` 就会关闭。
- **AI 工具自己的笔记。** 文澜会读取 Claude Code 和 Codex 存在这台电脑上的笔记，从不改动它们，并把值得留下的存成私人记忆。开启自动沉淀，并设好上面其中一种时，它的提供商会如上所述收到这些笔记。否则由你下一次的 Claude Code 或 Codex 对话来读，所以那个工具的提供商会收到，包括另一个工具写的笔记。运行 `wenlan sources ai-memory stop` 就会关闭。
- 你交接工作后，即使自动沉淀已关闭，文澜仍可能把同一段对话后来的消息加进那项工作。
- 使用统计默认关闭。
- **网页访问（实验中）** 让 Claude 或 ChatGPT 等网页 AI 应用通过中继服务使用你的图书馆。你开启之前，它都是关闭的。你允许写入的应用，也会把你在对话里定下的决定连同你的原话存下来，用一句话告诉你；你说不要，它就收回。

[隐私详情](../PRIVACY.md) · [备份与移除](../setup-and-data.zh-Hans.md#backup-and-removal)

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## 给技术读者

用 Rust 编写，桌面 App 使用 Tauri 和 React。App、CLI 和 MCP server 共用一个本地服务。搜索结合相同词句（SQLite FTS5）和相近语义（本地向量），不需要 API key。[检索、引用与模型](../technical-foundations.md)。

<a id="evaluation"></a>

LongMemEval 的检索结果。它衡量能否找到正确的已存知识，不是 AI 回答质量。[评估方法](../eval/README.md)。

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

<a id="learn-more"></a>
<a id="whats-new"></a>
<a id="offline-queue-outbox"></a>
<a id="离线队列outbox"></a>

<br>

## 进一步了解

[文档](../README.md) · [更新记录](../../CHANGELOG.md) · [反馈问题](https://wenlan.app/docs/diagnostics-and-issue-reports) · [Discord](https://discord.gg/nmzVTTU3HG) · [贡献指南](../../.github/CONTRIBUTING.md) · [安全](../../.github/SECURITY.md) · [行为准则](../../.github/CODE_OF_CONDUCT.md)

<a id="code-signing-policy"></a>

[代码签名](../code-signing.md)

<a id="license"></a>

<br>

## 许可证

本地 runtime、CLI、MCP server、shared types 与 plugins 采用 [Apache-2.0](../../LICENSE)。桌面 App 与其前端采用 [AGPL-3.0-only](../../app/LICENSE)。

<a id="acknowledgments"></a>

文澜的名称来自文澜阁。它承接了 [Karpathy 的 LLM-wiki note](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f)、[Rohitg00 的提案](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2) 和 [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki)。代码文档的做法参考了 [OpenWiki](https://github.com/langchain-ai/openwiki)。
