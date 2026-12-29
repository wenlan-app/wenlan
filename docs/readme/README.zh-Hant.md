<!-- README_SYNC: source=README.md sha256=40252ee44a31575a632229ad4eaf0a708a8a316648d099b1fa8f78d57e9f7486 -->

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="../assets/readme-banner-zh-Hant-mobile.png">
    <img src="../assets/readme-banner-zh-Hant.png" alt="文瀾：你、團隊與 AI 代理共用一個大腦。" width="100%">
  </picture>
</p>

<p align="center">
  <strong>告訴一個 AI 代理，其他的也都知道。</strong><br>
  它記得你的決定，讓文件保持最新、附上出處，並把規則和技能同步給你的 AI 代理。
</p>

<p align="center">
  <a href="../../README.md">English</a> | <a href="./README.zh-Hans.md">简体中文</a> | 繁體中文 | <a href="./README.es-ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><strong>下&#8288;載</strong></a> ·
  <a href="#start-in-30-seconds">開&#8288;始&#8288;使&#8288;用</a> ·
  <a href="#what-can-i-bring-in">來&#8288;源</a> ·
  <a href="#learn-more">文&#8288;件</a> ·
  <a href="https://discord.gg/nmzVTTU3HG">Discord</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml?query=branch%3Amain"><img alt="CI" src="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml/badge.svg?branch=main&event=push"></a>
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/wenlan-app/wenlan?label=release"></a>
  <a href="#license"><img alt="授權：Apache-2.0 與 AGPL-3.0" src="https://img.shields.io/badge/license-Apache--2.0%20%2B%20AGPL--3.0-blue.svg"></a>
</p>

<p align="center">
  <img src="../assets/readme-demo-zh-Hant.png" alt="在 Claude Code 存下 30 天免費試用和原因。之後 Codex 把試用加進上市計畫。文瀾的「上市計畫」頁面顯示今天由 Codex 修改，游標移到出處上，就能看到 Claude Code 存下的記憶，並標示「出處核對過」。選單可以在私人和團隊之間切換。" width="100%">
</p>
<p align="center">文瀾的真實畫面，內容為範例。終端機文字來自真實的 Claude Code 和 Codex 執行紀錄，有刪減。</p>

<a id="why-wenlan"></a>

## 為什麼用文瀾

Claude Code 不知道你告訴過 Codex 什麼，隊友的 AI 代理兩邊都不知道，文件上寫的還是上個月的答案。

文瀾是你、團隊與 AI 代理共用的大腦。它是 Notion 和 Obsidian 的免費開源替代方案，兼具兩者的優點：頁面可以分享給團隊，並以 Markdown 檔存在你的電腦上。

它像 LLM wiki 一樣，把你的筆記和 AI 代理記住的事整理成有出處的頁面。你可以從瀏覽器、桌面版、終端機或 AI 工具使用這些頁面。

- **決定只要存一次。** 告訴 Claude Code，Codex 也找得到、用得上，還能附上出處。
- **規則和技能只要設一次。** 文瀾會[把它寫入其他已連接的工具](https://wenlan.app/docs/rules-and-skills)。
- **相關頁面一起更新。** 請 AI 代理改一頁，其他頁可能還是舊的。你改了決定，文瀾會在引用它的頁面上改掉與它矛盾的句子，其餘內容保持不變。這需要開啟自動沉澱；沒打開時，文瀾會標出這些頁面，你的 AI 工具可以更新它們。
- **讀得放心。** 文瀾會把每個附引用的句子與來源比對，標出對不太上的地方。
- **只分享你選的。** 把頁面、規則和技能發布給團隊。個人記憶仍留在你這裡。

**告訴 Codex 新日期，頁面就跟上（18 秒）**

https://github.com/user-attachments/assets/e4247c96-6946-49df-acd2-e3602854dc92

文瀾的真實畫面，內容為範例。Codex 的回覆取自相同步驟的實際執行結果。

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

## 開始使用

想直接用 App？[下載 macOS、Windows 或 Linux 版](https://github.com/wenlan-app/wenlan/releases/latest)。它會詢問是否連接你的 AI 工具，包括 GitHub Copilot。接著從第 2 步開始。

1. 執行一行指令（需要 Node.js，不需要 API key）。它會裝好文瀾，連上找到的 AI 工具，並把這些工具的規則和技能帶進來。之後隨時可以[移除](../setup-and-data.zh-Hant.md#backup-and-removal)。使用 Codex 時，請在 Codex 執行一次 `/hooks`，信任文瀾的 hooks。

   ```sh
   npx -y wenlan setup
   ```

2. 告訴一個 AI 代理一件事，再問另一個。

   > **Claude Code：** 存到文瀾：我們每週二發版，測試過了才發。

   > **之後在 Codex：** 請根據文瀾裡的發版決定，寫出我們的發版檢查清單。

3. 執行 `wenlan open`，在瀏覽器查看你的圖書館。

使用 Claude？在 Claude 的外掛目錄中就能找到 Wenlan。使用時，電腦上的 Wenlan 要保持開啟，並打開「網頁存取」。已經在 Claude Code 裡設定過 Wenlan？那裡就不需要它。

支援 Claude Code、Codex、Cursor、GitHub Copilot、Gemini CLI 和其他 MCP 工具：[設定說明](../setup-with-ai.md)。[其他安裝方式](../setup-and-data.zh-Hant.md#installation)。

<a id="how-it-compares"></a>

<br>

## 為什麼不用 Notion、Obsidian 或一份規則檔就好？

- **Notion** 適合全公司使用，編輯體驗和資料庫都很成熟，內容放在它的雲端。文瀾把頁面存成你電腦上的檔案，你的 AI 代理可以讀取和更新，並附上出處。
- **Obsidian** 適合自己寫、自己連結的筆記。文瀾讓你的 AI 代理幫忙寫，並保持最新。已經有 vault？文瀾可以跟著它更新。
- **一份規則檔** 對一個工具、一個儲存庫就夠了。如果你同時用好幾個工具，文瀾就能幫上忙。

[更多比較](https://wenlan.app/learn)。

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## 能帶進什麼

- **檔案和資料夾：** Markdown、文字檔、文字型 PDF 和 DOCX。匯入一次，或讓文瀾持續留意這個資料夾。
- **Obsidian 和 Logseq：** 文瀾會跟著你的 vault 更新。沒有你的允許，不會修改你的筆記。
- **網頁連結：** 在頁面裡貼上連結，就會成為來源。
- **AI 對話：** ChatGPT 和 Claude 匯出的 ZIP。
- **Gmail、Notion、Google Drive、Slack、GitHub：** 你的 AI 工具讀取後存下重點，附上連結。
- **程式碼儲存庫：** 你的 AI 工具寫出[對應到程式碼的文件](#code-repository-wiki)。

[匯入教學](../import-guide.zh-Hant.md)。

<a id="what-makes-wenlan-distinct"></a>
<a id="兩套生命週期一個持續維護的知識系統"></a>
<a id="原子記憶"></a>
<a id="持續維護的頁面"></a>
<a id="與-obsidian-共存的本地-markdown"></a>
<a id="持續更新知識並保留歷史"></a>
<a id="這是什麼"></a>
<a id="瀏覽與整理個人知識"></a>
<a id="讓知識彼此連結"></a>
<a id="探索你的個人知識圖譜"></a>
<a id="從關鍵字語意與關聯找回正確內容"></a>
<a id="用-ai-延續已有知識"></a>
<a id="讓-ai-接續已有知識"></a>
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

## 頁面怎麼保持最新

你的 AI 工具會把你帶進來的內容整理成互相連結、附上來源的頁面。文瀾記得每一頁引用了哪些來源，所以知道一項改變會影響哪些頁面。

**沉澱**（Steep）會把這些頁面一起更新。告訴你的 AI 工具「沉澱我的文瀾頁面」，它就會：

1. 依目前的來源，更新被標出的頁面；
2. 把新筆記放進合適的頁面，或另開新頁；
3. 存檔前，由文瀾核對引用。

想讓這些事自動進行，可以開啟自動沉澱，並選一個本機或雲端模型。它會在電腦閒置時工作，也可以合併 AI 寫下的重複記憶。

- **對得上不等於正確：** 引用核對比的是文字。AI 寫的頁面如果大多數引用都對不上，文瀾不會存。
- **答案只有一個：** Claude Code 或 Codex 自己的筆記和已存的記憶說法不同時，文瀾可以先停用那則記憶，等你選出正確的。
- **由你決定：** 鎖定一頁，AI 的每個修改都等你同意。你自己寫的頁面，有些更新也會先等你同意。你可以把頁面還原到先前的任何版本，也可以執行 `wenlan activity`，看哪個工具改了什麼。
- **決定會自己回來：** 把資料夾連結到空間（一個專案專屬的區域）。之後 Codex，以及裝了[文瀾外掛](../setup-with-ai.md#claude-code)的 Claude Code，會自動收到與你這則訊息明確相符的記憶。

[運作方式](../steep.zh-Hant.md)。

<a id="team"></a>

<br>

## 團隊使用

- **自己的伺服器：** 在你自己管理的電腦上架一台文瀾伺服器。
- **頁面：** 隊友可以在文瀾讀取已發布的頁面，或用唯讀邀請從自己的 AI 工具讀取。
- **規則和技能：** 擁有者可以把規則和文字技能分享給所有人，成員可以提出變更，交由審查。AI 工具仍可能忽略寫下的規則，請用儲存庫權限落實存取控制。

[團隊伺服器說明](../team-server.md)。

**與隊友分享一個頁面（23 秒）**

https://github.com/user-attachments/assets/e4ffeaeb-a919-4990-ab8b-50d7c3dd1758

文瀾的真實畫面，內容為範例。

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## 幫程式碼儲存庫寫文件

```sh
cd your-repo
wenlan init
```

你的 AI 工具會寫一篇總覽，每個部分再各寫一個頁面，並把重點句子連到背後的程式碼。程式碼變了，你看得到哪些句子需要再確認。你可以用 pull request 發布更新，它也會修正現有文件中與程式碼不再相符的句子。你在儲存庫裡做的修改會保留，引用你私人記憶的頁面不會放進去。

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## 資料與隱私

- 你的圖書館在你的電腦上，頁面是 Markdown 檔。
- 雲端 AI 工具可能會把從文瀾讀到的內容傳給它的服務商，和它讀取其他檔案時一樣。
- 團隊伺服器只會收到你分享給它的內容。分享前請先看過頁面。
- **自動沉澱**在新安裝時是關閉的。開啟後，文瀾也會讀取你與 Claude Code 和 Codex 的對話，並把重點存成記憶。你選的雲端模型會收到它要處理的文字。Anthropic 會透過你的 Anthropic 模型，或你電腦上已安裝的 Claude Code，收到這些對話和 AI 工具自己筆記的文字。如果這台 Mac 或 Linux 電腦從沒有過 Claude Code，可以改由你已登入的 Codex 來做，這些文字就會由 OpenAI 收到。執行 `wenlan steep disable` 就會關閉。
- **AI 工具自己的筆記。** 文瀾會讀取 Claude Code 和 Codex 存在這台電腦上的筆記，從不改動它們，並把值得留下的存成私人記憶。開啟自動沉澱，並設好上面其中一種時，它的供應商會如上所述收到這些筆記。否則由你下一次的 Claude Code 或 Codex 對話來讀，所以那個工具的供應商會收到，包括另一個工具寫的筆記。執行 `wenlan sources ai-memory stop` 就會關閉。
- 你交接工作後，即使自動沉澱已關閉，文瀾仍可能把同一段對話後來的訊息加進那項工作。
- 使用統計預設關閉。
- **網頁存取（實驗中）** 讓 Claude 或 ChatGPT 等網頁 AI 應用程式經由中繼服務使用你的圖書館。你開啟之前，它都是關閉的。你允許寫入的應用程式，也會把你在對話裡定下的決定連同你的原話存下來，用一句話告訴你；你說不要，它就收回。

[隱私詳情](../PRIVACY.md) · [備份與移除](../setup-and-data.zh-Hant.md#backup-and-removal)

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## 給技術讀者

以 Rust 寫成，桌面 App 使用 Tauri 和 React。App、CLI 和 MCP server 共用一個本機服務。搜尋結合相同詞句（SQLite FTS5）和相近語意（本機向量），不需要 API key。[檢索、引用與模型](../technical-foundations.md)。

<a id="evaluation"></a>

LongMemEval 的檢索結果。它衡量能否找到正確的已存知識，不是 AI 回答品質。[評估方法](../eval/README.md)。

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

<a id="learn-more"></a>
<a id="whats-new"></a>
<a id="offline-queue-outbox"></a>
<a id="離線佇列outbox"></a>

<br>

## 進一步了解

[文件](../README.md) · [更新紀錄](../../CHANGELOG.md) · [回報問題](https://wenlan.app/docs/diagnostics-and-issue-reports) · [Discord](https://discord.gg/nmzVTTU3HG) · [貢獻指南](../../.github/CONTRIBUTING.md) · [安全性](../../.github/SECURITY.md) · [行為準則](../../.github/CODE_OF_CONDUCT.md)

<a id="code-signing-policy"></a>

[程式碼簽章](../code-signing.md)

<a id="license"></a>

<br>

## 授權

本機 runtime、CLI、MCP server、shared types 與 plugins 採用 [Apache-2.0](../../LICENSE)。桌面 App 與其前端採用 [AGPL-3.0-only](../../app/LICENSE)。

<a id="acknowledgments"></a>

文瀾的名稱來自文瀾閣。它承接了 [Karpathy 的 LLM-wiki note](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f)、[Rohitg00 的提案](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2) 和 [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki)。程式碼文件的做法參考了 [OpenWiki](https://github.com/langchain-ai/openwiki)。
