<!-- README_SYNC: source=README.md sha256=6d097bf8002375ddefe870c3515f1145bfc0181a209b05c40da44f344187306a -->

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="./docs/assets/readme-banner-zh-Hans-mobile.png">
    <img src="./docs/assets/readme-banner-zh-Hans.png" alt="文澜：会自己更新的图书馆，你的 AI 工具都拿来做事。" width="100%">
  </picture>
</p>

<p align="center">
  <strong>各个 AI 工具共用一套规则、技能和记忆。</strong><br>
  在 Claude Code 改一条规则，下次用 Codex 接着做时，规则已经同步。
</p>

<p align="center">
  <a href="./README.md">English</a> | 简体中文 | <a href="./README.zh-Hant.md">繁體中文</a> | <a href="./README.es-ES.md">Español</a>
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
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/wenlan-rules-still.png">
    <img src="./docs/assets/wenlan-rules.webp" alt="在 Claude Code 新增一条个人规则，Codex 和 Cursor 也会收到。点击撤销，三个工具都会移除这条规则。" width="100%">
  </picture>
  <br>
  <a href="./docs/assets/wenlan-rules.mp4?raw=1">动画示例 · 下载 26 秒的 MP4</a>
</p>

<a id="why-wenlan"></a>

<br>

## 为什么用文澜

文澜是免费、开源的图书馆，在你的电脑上运行。它让 AI 工具读取的指示保持同步，并把决定、笔记和代码写成附引用的 Markdown 页面。

- **规则改一次就好。** 在个人 `~/.claude/CLAUDE.md` 的末尾加上一行，例如 `- List risks first in code reviews.`。下次同步时，文澜会把它写入其他已连接工具的规则文件。你可以在 **规则** 撤销。
- **复用技能。** 新增的单一文本文件技能可以自动同步到其他工具。如果建议的技能包含脚本或额外文件，你可以先查看变更再决定。
- **也留下原因。** 问某个决定为何做出，可以一路追溯到原始笔记。两个工具的笔记有冲突时，文澜可以暂缓采用该记忆，等你决定。
- **与团队分享。** 把选定的页面、规则和技能发布到你自己搭建的服务器。个人记忆不会进入团队图书馆。

<a id="how-it-compares"></a>

### 文澜，还是每个工具各放一份规则文件？

一个工具、一个仓库，用一份规则文件就够了。文澜让个人指示在各工具间同步，项目指示则留在项目里。例如，它会把仓库的 `AGENTS.md` 当成该项目的规则读取，不会复制到你的全局设置。

跟 Obsidian、Notion AI 和各种记忆工具的比较：[wenlan.app/learn](https://wenlan.app/learn)。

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

**自己用。** 从你的 AI 工具开始，不用装 App。

1. 运行一行命令（需要 Node.js）。它会装好、启动文澜，连上它找到的 AI 工具，并把这些工具已有的规则和技能带进来。

   ```sh
   npx -y wenlan setup
   ```

   设置时可以添加笔记文件夹，或按 Enter 跳过。若使用 Codex，请查看设置时提供的 hooks，再到 Codex 用 `/hooks` 信任你想启用的项目。[其他安装方式](docs/setup-and-data.zh-Hans.md#installation)。

   之后：`wenlan connect cursor` 再连一个工具，`wenlan sources add ~/notes` 再加一个文件夹。[更多](docs/import-guide.md)。

2. 在已连接的工具里开一个新会话，保存决定。再请同一个空间（你的项目工作区）里的第二个工具回想这项决定。

   > 存到文澜：我们每周二发版，测试过了才发。

   > 问文澜：我们什么时候发版？

   装了[插件](docs/setup-with-ai.md)，这两句就是 `/capture` 和 `/recall`。[全部指令](plugin/skills/README.md)。

3. 运行 `wenlan open` 浏览图书馆。**规则** 会显示哪些工具收到了你的指示。**技能** 可按工具筛选插件、技能和连接器。打开插件即可查看内容。

   简单的个人规则和技能变更默认会同步，可用 **撤销**。需要你决定的变更，可以在 AI 工具里或文澜中查看提议的文字。也可以运行 `wenlan rules review`。

想要的话再装：[桌面 App](https://github.com/wenlan-app/wenlan/releases/latest)（macOS、Windows、Linux）多了导入和一键连接 AI 工具。

**团队用。** 架一台文澜服务器。[团队服务器说明](docs/team-server.md)。

- 成员可以在文澜读取已发布的页面，或用只读邀请从 AI 工具搜索。
- 所有者可以把规则和文本技能分享给队友的工具。成员可以提出变更。规则变更由所有者或管理员审核，技能变更由所有者审核。
- 所有者和管理员可以锁定安全或权限规则，让文澜最后发送。AI 工具仍可能忽略这些规则。请用仓库权限落实访问控制。

https://github.com/user-attachments/assets/730f2395-0540-4d9c-9be1-563d94bf18fe

支持 Claude Code、Codex、Cursor、GitHub Copilot、Gemini CLI 和其他 MCP 工具：[设置说明](docs/setup-with-ai.md)。`wenlan connect` 没有 GitHub Copilot CLI 的选项，由 App 设置。VS Code 里的 Copilot 用 `wenlan connect vscode`。

### AI 工具记得什么

在链接到空间的文件夹里，Claude Code 和 Codex 最多可以收到两条与消息明确相关的记忆。其他已连接的工具可在需要时查找。

设置后台模型后，文澜默认也会读取 Claude Code 和 Codex 的记忆笔记。运行 `wenlan sources ai-memory` 可查看导入内容及撤回方式。运行 `wenlan sources ai-memory stop` 即可关闭。用 `wenlan memories --held` 查看冲突，再用 `wenlan memories decide` 解决。[记忆分享方式](docs/release-notes/0.23.3.md)。

**在 0.23.5 发布后的 `main` 分支上**，你可以按项目浏览记忆、查看每条记忆来自哪个工具，并请 AI 把至少有 20 条记忆的项目整理成主题。运行 `wenlan activity` 查看变更及工具读取了什么。

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## 能带进什么

- **文件和文件夹：** Markdown、文本文件、文本型 PDF、DOCX。导入一次，或让文澜持续留意这个文件夹。
- **Obsidian 仓库和 Logseq 图谱：** 持续同步或只导入一次。你自己写的笔记默认是“不能改”：AI 只读，不会改。
- **网页链接：** 在页面里粘贴链接，就会保存为来源。
- **Gmail、Notion、Google Drive、Slack、GitHub：** 你的 AI 工具读取后存下重点，附上原文链接。
- **AI 对话：** 决定和发现会存成记忆。ChatGPT 和 Claude 导出的 ZIP 也能带进来。
- **代码仓库：** AI 工具读代码，写出对应到代码的文档。[代码文档](#code-repository-wiki)。

OKF 文件夹也可以。扫描版 PDF 需要先提取文字。[导入指南](docs/import-guide.md)。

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
<br>

## 它怎么帮你整理

你的 AI 工具把你带进来的资料写成 Markdown 页面，连起相关的页面、标出引用的出处，并保持最新。

<p align="center">
  <img src="./docs/assets/wenlan-updates-history-zh-Hans.animated.svg" alt="示意流程：AI 对话、文件与文件夹（含 Obsidian）、代码和网页内容进入沉淀。它把几条记忆写成新页、合并重复的页，并更新旧页，引用会对照来源核查；锁定的页会等你点头。它也会找出新关联，处理矛盾时改用较新的说法，旧的留在记录可还原。下次再问，AI 工具会引用更新后的页面。" width="100%">
</p>
<p>示意图依据当前的更新行为绘制；并非 App 截图。</p>

- **有出处的页面：** 引用大多对不上来源的页面，文澜不会保存。通过检查不代表内容一定正确。
- **跟着来源更新：** 来源、记忆或引用的代码变了，依据它们的页面会被标出来等更新。
- **AI 能改什么由你决定：** 锁定一页，AI 的每个修改都等你点头；也能还原到之前的版本。
- **两种方式：** 你的 AI 工具边工作边写（默认），或由你选的模型在后台处理。[沉淀指南](docs/steep.md)。
- **技能。** 打开建议即可查看变更，选择更新所有工具或略过。[技能与插件控制](docs/release-notes/0.23.5.md)。
- **在你的 AI 工具里：** 用平常的话说，提到文澜就行。装了插件还有 `/wenlan` 快捷指令。[全部指令](plugin/skills/README.md)。
- **在 App 里：** 不连 AI 也能加资料、改页面、看你的规则、审核修改建议。在浏览器里，文件夹和文件要从 App 或 `wenlan sources add` 添加。

https://github.com/user-attachments/assets/908fb7ef-49ac-46a7-8c95-0ecae4138c38

https://github.com/user-attachments/assets/5de34d88-bc24-4718-8ee7-a78f2e65038f

https://github.com/user-attachments/assets/02ec8fa5-2854-429a-acea-613bc42558f7

已经用 Claude Code 或 Codex 管一个笔记文件夹？继续用就好。文澜补上引用检查和每一页的修改控制。

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## 帮代码仓库写文档

在仓库里，AI 工具读代码，写一篇总览，每个部分再各写一个页面。

```sh
cd your-repo
wenlan init
```

它会连上找到的 AI 工具，并问一次要不要每天开 pull request。装了插件，打 `/wenlan docs` 马上写出文档。

- **对得回代码：** 每句重点都标出它依据的代码行；代码变了，你看得到。
- **以 pull request 放进仓库：** 点一下按钮，或每天自动跑一次。
- **现有文档也一起修：** 同一个 pull request 会修正仓库文档中与代码不再相符的句子。
- **项目规则也一起送：** 项目规则会写进 `AGENTS.md`，队友的 AI 工具都读得到。
- **保留你的修改：** 在仓库里改过的页面会保留。引用你的记忆或对话的页面不会放进去。

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## 给技术读者

**共用本地知识库。** App、CLI 与已连接的 AI 工具通过文澜的本地服务读写。页面是 Markdown 文件。记忆、关系和搜索索引存在本地 libSQL。服务、CLI 和 MCP server 用 Rust 编写。桌面 App 使用 Tauri、React 和 TypeScript。团队知识库直接由团队服务器提供已发布的页面。

<p align="center">
  <img src="./docs/assets/wenlan-architecture-zh-Hans.png" alt="架构示意：App 与 AI 工具共用本地知识库，后台整理模型为可选项。" width="100%">
</p>

- **检索：** 用 SQLite FTS5 找出相同词句、BGE 向量找出相近语义（libSQL 的 DiskANN 向量索引），再以加权 RRF 合并排名；基础搜索不需要 API key。共同实体会提高相关记忆的排名，另可启用 cross-encoder reranking 精排。选定空间就只返回该项目的内容。
- **图谱：** 配置整理模型后，实体抽取与实体消歧会把不同来源里提到的同一人物、项目或概念连起来；用 Label Propagation（默认）或 Leiden 把相关主题分组。
- **记忆：** 发现存成一条一条独立的小记忆，不必载入整段对话或整个页面就能找回。

[检索、引用与模型](docs/technical-foundations.md)。

<a id="evaluation"></a>

### 评估

这些 LongMemEval（LME）测量结果评估的是已存知识的检索，不是 AI 回答质量。Recall@5 表示相关资料出现在前五条结果中的比例。

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

一万个页面的测试（生成的测试页面，M2 Pro 16 GB，v0.20.0）：App 搜索 11 到 50 毫秒，重启不到 0.3 秒，内存峰值约 1.2 GB。0.20.1 修好搜索后，AI 工具在同一个资料库里找到了全部 30 个罕见测试字词。

在 0.20.2 导入一万篇笔记的 Obsidian 仓库（虚构的笔记，M2 Pro Mac 16 GB，debug build，由 Claude Code 写页面）：15 秒后可以搜索，约 2 分钟写出第一个页面，约 4 分钟写出 8 个带引用的页面。

[评估方法与基准详情](docs/eval/README.md)。

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## 数据与隐私

- 页面是你电脑上的 Markdown 文件，只会去你让它去的地方。
- 团队服务器会收到你分享的页面、规则和技能。个人记忆和原始来源文件不会进入团队知识库。分享前请检查页面内容。
- 符合条件的页面可以导出为 Open Knowledge Format（OKF）文件夹。
- 云端 AI 工具可能会把找回的内容传给它的服务商，云端模型也会收到它处理的内容，所以本地存储不代表这些交互都留在本机。
- 使用统计默认关闭。

**网页访问（实验中）：** 在“设置”中开启“网页访问”，就能让 Claude、ChatGPT 或 Muse 等网页 AI 客户端，在你的电脑保持在线时搜索整个资料库或指定空间，并读取你的规则和技能。允许应用时可以选“只能搜索”或“搜索和写入”；可以写入的应用还能新增、修改和删除内容，AI 应用可以在每次改动前先问你。查询与结果会经过中继服务，详见[隐私边界](docs/PRIVACY.md#pre-release-standalone-wenlan-relay-connector)。

[文件位置、备份与移除](docs/setup-and-data.zh-Hans.md#backup-and-removal) · [联网与隐私详情](docs/PRIVACY.md#when-wenlan-reaches-the-network)。

<a id="learn-more"></a>
<a id="whats-new"></a>
<a id="离线队列outbox"></a>

<br>

## 进一步了解

- [开始使用与安装](docs/setup-and-data.zh-Hans.md#installation)
- [连接 AI 工具](docs/setup-with-ai.md)
- [来源与导入](docs/import-guide.md)
- [本地文件、备份与离线使用](docs/setup-and-data.zh-Hans.md)
- [隐私](docs/PRIVACY.md)
- [Doctor 与问题反馈](https://wenlan.app/docs/diagnostics-and-issue-reports)
- [团队服务器](docs/team-server.md)
- [每次发布的更新记录](CHANGELOG.md)
- [完整文档索引](docs/README.md)

<br>

## 贡献

欢迎加入 [Discord 社区](https://discord.gg/nmzVTTU3HG)。请在 [GitHub issues](https://github.com/wenlan-app/wenlan/issues) 反馈问题或提出功能建议；Issue 公开可见，分享前请遮盖密钥和个人资料。

代码与文档贡献请见[贡献指南](.github/CONTRIBUTING.md)、[安全问题反馈](.github/SECURITY.md)和[行为准则](.github/CODE_OF_CONDUCT.md)。

<a id="code-signing-policy"></a>

<br>

## 代码签名政策

请见[各平台签名与公证说明](docs/code-signing.md)。

<a id="license"></a>

<br>

## 许可

本地 runtime、CLI、MCP server、shared types 和 plugins 使用 [Apache-2.0](LICENSE)。桌面 app 及其前端使用 [AGPL-3.0-only](app/LICENSE)；修改版若作为网络服务运行，须向用户提供其源代码。

<a id="acknowledgments"></a>

<br>

## 源流与同类项目

Wenlan 名称来自文澜阁，产品方向承接 LLM-wiki 与 agent-memory 脉络：[Karpathy 的 LLM-wiki note](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f)、[Rohitg00 的提案](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2)和 [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki)。代码文档方面，最接近的同类项目是 [OpenWiki](https://github.com/langchain-ai/openwiki)；文澜每天开 pull request 的做法参考了它。
