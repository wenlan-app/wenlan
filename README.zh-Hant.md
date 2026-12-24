<!-- README_SYNC: source=README.md sha256=7ed42f1bd95d78a1426c27caee2655606186afb9e5805335c440e302f208a852 -->

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="./docs/assets/readme-banner-zh-Hant-mobile.png">
    <img src="./docs/assets/readme-banner-zh-Hant.png" alt="文瀾：你、團隊與 AI 代理共用一個大腦。" width="100%">
  </picture>
</p>

<p align="center">
  <strong>讓文件保持最新，把規則和技能同步到 AI 代理讀取的檔案。</strong><br>
  把筆記和記憶整理成可追溯來源的頁面，在下次對話中沿用先前的成果。
</p>

<p align="center">
  <a href="./README.md">English</a> | <a href="./README.zh-Hans.md">简体中文</a> | 繁體中文 | <a href="./README.es-ES.md">Español</a>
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
  <img src="./docs/assets/readme-demo-zh-Hant.png" alt="在 Claude Code 存下 30 天免費試用和原因。之後 Codex 把試用加進上市計畫。文瀾的「上市計畫」頁面顯示今天由 Codex 修改，游標移到出處上，就能看到 Claude Code 存下的記憶，並標示「出處核對過」。選單可以在私人和團隊之間切換。" width="100%">
</p>
<p align="center">文瀾 0.24.2 的真實畫面，內容為範例。終端機文字來自真實的 Claude Code 和 Codex 執行紀錄，有刪減。</p>

<a id="why-wenlan"></a>

## 為什麼用文瀾

文瀾是 Notion 文件與 Wiki 的免費開源替代方案，在你的電腦上執行。瀏覽器、桌面版、終端機和 AI 代理共用同一個知識庫。

- **告訴一個 AI 代理，其他的也知道。** 在 Claude Code 存下決定和原因，之後 Codex 找得到，能把它加進上市計畫並附上出處。
- **規則只要設一次。** 在個人 `~/.claude/CLAUDE.md` 的結尾加上一行，例如 `- List risks first in code reviews.`，文瀾會把它寫入其他已連接工具的規則檔。新增的單一文字檔技能也會這樣同步。兩者都能復原。AI 工具存進來的新技能如果有多個檔案或含指令碼，會先等你同意。
- **找出過期的答案。** 更改記憶裡的上市日期後，文瀾會標出引用它的 FAQ。
- **接著修改上次的成果。** 把一張 SVG 圖存成頁面，之後再請 AI 代理修改。先前的版本仍會保留。
- **看得到誰改了什麼。** 「活動」列出改了什麼、是哪個工具改的，以及工具讀取了什麼。在終端機執行 `wenlan activity` 也看得到，還會附上可撤回變更的復原指令。
- **與團隊分享。** 把選定的頁面、規則和技能發布到你自己架設的伺服器。個人記憶不會進入團隊圖書館。

**觀看示範**

- [核對來源，更新 FAQ（10 秒）](./docs/assets/wenlan-launch.mp4?raw=1)
- [讓 Codex 用 Claude Code 記下的決定製作方案卡（20 秒）](./docs/assets/wenlan-two-agents.mp4?raw=1)

<a id="how-it-compares"></a>

### 為什麼不用 Notion、Obsidian 或一份規則檔就好？

- **Notion** 適合全公司使用，編輯體驗和資料庫都很成熟，內容放在它的雲端。如果你想把頁面存成自己電腦上的檔案，並把規則和技能寫進每個 AI 工具自己的檔案，就選文瀾。
- **Obsidian** 適合自己寫、自己連結的筆記。繼續用就好：文瀾可以跟著你的 vault 更新、引用你的筆記，沒有你的允許不會修改。
- **一份規則檔** 對一個工具、一個儲存庫就夠了。同時用好幾個工具時，文瀾才派得上用場。儲存庫自己的 `AGENTS.md` 會留在那個專案裡。

更多比較，包括各種記憶工具：[wenlan.app/learn](https://wenlan.app/learn)。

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

**自己用。** 從你的 AI 工具開始，不用裝 App。

1. 執行一行指令（需要 Node.js）。它會裝好、啟動文瀾，連上它找到的 AI 工具，並把這些工具已有的規則和技能帶進來。

   ```sh
   npx -y wenlan setup
   ```

   設定時可以加入筆記資料夾，或按 Enter 略過。若使用 Codex，請查看設定時提供的 hooks，再到 Codex 用 `/hooks` 信任你想啟用的項目。[其他安裝方式](docs/setup-and-data.zh-Hant.md#installation)。

   之後：`wenlan connect cursor` 再連一個工具，`wenlan sources add ~/notes` 再加一個資料夾。[更多](docs/import-guide.zh-Hant.md)。

2. 請已連接的 AI 代理存下一項決定。接著在同一個空間（你的專案工作區）開新對話，可以用原本的代理，也可以換一個。

   > 存到文瀾：我們每週二發版，測試過了才發。

   > 請根據文瀾裡的發版決定，寫出發版檢查清單的第一項。

   裝了[插件](docs/setup-with-ai.md)，這兩句就是 `/capture` 和 `/recall`。[全部指令](plugin/skills/README.md)。

3. 執行 `wenlan open` 瀏覽圖書館。**規則** 會顯示哪些工具收到了你的指示，**技能** 則放著你的技能、外掛和連接器。

   簡單的個人規則和技能變更預設會同步，可用 **復原**。需要你決定的變更，可以在文瀾、AI 工具裡查看，或執行 `wenlan rules review`。

想要的話再裝：[桌面 App](https://github.com/wenlan-app/wenlan/releases/latest)（macOS、Windows、Linux）多了一鍵連接 AI 工具。

**團隊用。** 架一台文瀾伺服器。[團隊伺服器說明](docs/team-server.md)。

- 成員可以在文瀾讀取已發布的頁面，或用唯讀邀請從 AI 工具搜尋。
- 擁有者可以把規則和文字技能分享給隊友的工具。成員可以提出變更。規則變更由擁有者或管理員審查，技能變更由擁有者審查。
- 擁有者和管理員可以鎖定安全或權限規則，讓文瀾最後送出。AI 工具仍可能忽略這些規則。請用儲存庫權限落實存取控制。

**與隊友分享頁面（23 秒）**

https://github.com/user-attachments/assets/730f2395-0540-4d9c-9be1-563d94bf18fe

支援 Claude Code、Codex、Cursor、GitHub Copilot、Gemini CLI 和其他 MCP 工具：[設定說明](docs/setup-with-ai.md)。`wenlan connect` 沒有 GitHub Copilot CLI 的選項，由 App 設定。VS Code 裡的 Copilot 用 `wenlan connect vscode`。

### AI 工具記得什麼

- **工作時用得到。** 在連結到空間的資料夾裡，Claude Code 和 Codex 最多可以收到兩則與你的訊息明確相關的記憶。其他已連接的工具可在需要時查找。
- **工具之間共用。** 設定背景模型後，文瀾預設也會讀取 Claude Code 和 Codex 自己的記憶筆記。`wenlan sources ai-memory` 會顯示匯入了什麼、如何撤回；加上 `stop` 即可關閉。
- **有衝突會等你決定。** 文瀾發現工具的筆記與已存的記憶矛盾時，會先擱置該記憶。用 `wenlan memories --held` 查看，再用 `wenlan memories decide` 解決。
- **依專案整理。** 每則記憶都會顯示來自哪個工具。設定背景模型後，至少有 20 則記憶的專案會自動整理成主題。

[記憶分享方式](docs/release-notes/0.23.3.md)。

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## 能帶進什麼

- **檔案和資料夾：** Markdown、文字檔、文字型 PDF、DOCX。匯入一次，或讓文瀾持續留意這個資料夾。
- **Obsidian vault 和 Logseq 圖譜：** 持續同步或只匯入一次。你自己寫的筆記預設是「不能改」：AI 只讀，不會改。
- **網頁連結：** 在頁面裡貼上連結，就會存成來源。
- **Gmail、Notion、Google Drive、Slack、GitHub：** 你的 AI 工具讀取後存下重點，附上原文連結。
- **AI 對話：** 決定和發現會存成記憶。ChatGPT 和 Claude 匯出的 ZIP 可以在瀏覽器匯入，或執行 `wenlan sources add export.zip`。
- **程式碼儲存庫：** AI 工具讀程式碼，寫出對應到程式碼的文件。[程式碼文件](#code-repository-wiki)。

OKF 資料夾也可以。掃描版 PDF 須先擷取文字。[匯入教學](docs/import-guide.zh-Hant.md)。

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
<br>

## 它怎麼幫你整理

你的 AI 工具把你帶進來的資料寫成 Markdown 頁面，連起相關的頁面、標出引用的出處，並保持最新。

<p align="center">
  <img src="./docs/assets/wenlan-updates-history-zh-Hant.animated.svg" alt="示意流程：AI 對話、文件與資料夾（含 Obsidian）、程式碼和網頁內容進入沉澱。它把幾則記憶寫成新頁、整併重複的頁，並更新舊頁，引用會對照來源查核；鎖定的頁會等你點頭。它也會找出新關聯，處理矛盾時改用較新的說法，舊的留在紀錄可還原。下次再問，AI 工具會引用更新後的頁面。" width="100%">
</p>
<p>示意圖依據目前的更新行為繪製；並非 App 截圖。</p>

- **有出處的頁面：** 引用大多對不上來源的頁面，文瀾不會存。通過檢查不代表內容一定正確。
- **跟著來源更新：** 來源、記憶或引用的程式碼變了，依據它們的頁面會被標出來等更新。
- **AI 能改什麼由你決定：** 鎖定一頁，AI 的每個修改都等你點頭；也能還原到之前的版本。
- **兩種方式：** 你的 AI 工具邊工作邊寫（預設），或由你選的模型在背景處理。[沉澱指南](docs/steep.zh-Hant.md)。
- **技能。** 打開建議即可查看變更，選擇更新所有工具或略過。[技能與外掛控制](docs/release-notes/0.23.5.md)。
- **在你的 AI 工具裡：** 用平常的話說，提到文瀾就行。裝了插件還有 `/wenlan` 快捷指令。[全部指令](plugin/skills/README.md)。
- **在 App 裡：** 不連 AI 也能加資料、改頁面、看你的規則、審核修改建議。在瀏覽器裡，資料夾和檔案要從 App 或 `wenlan sources add` 加入。

**頁面跟著來源更新（17 秒）**

https://github.com/user-attachments/assets/908fb7ef-49ac-46a7-8c95-0ecae4138c38

**核對引用（13 秒）**

https://github.com/user-attachments/assets/5de34d88-bc24-4718-8ee7-a78f2e65038f

**技能改一次，再為其他工具復原（22 秒）**

https://github.com/user-attachments/assets/02ec8fa5-2854-429a-acea-613bc42558f7

已經用 Claude Code 或 Codex 管一個筆記資料夾？繼續用就好。文瀾補上引用檢查和每一頁的修改控制。

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## 幫程式碼儲存庫寫文件

在儲存庫裡，AI 工具讀程式碼，寫一篇總覽，每個部分再各寫一個頁面。

```sh
cd your-repo
wenlan init
```

它會連上找到的 AI 工具，並問一次要不要每天開 pull request。裝了插件，打 `/wenlan docs` 馬上寫出文件。

- **對得回程式碼：** 每句重點都標出它依據的程式碼行；程式碼變了，你看得到。
- **以 pull request 放進儲存庫：** 按一下按鈕，或每天自動跑一次。
- **現有文件也一起修：** 同一個 pull request 會修正儲存庫文件中與程式碼不再相符的句子。
- **專案規則也一起送：** 專案規則會寫進 `AGENTS.md`，隊友的 AI 工具都讀得到。
- **保留你的修改：** 在儲存庫裡改過的頁面會保留。引用你的記憶或對話的頁面不會放進去。

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## 給技術讀者

**共用本地知識庫。** App、CLI 與已連接的 AI 工具透過文瀾的本地服務讀寫。頁面是 Markdown 檔。記憶、關係和搜尋索引存在本地 libSQL。服務、CLI 和 MCP server 用 Rust 寫成。桌面 App 使用 Tauri、React 和 TypeScript。團隊圖書館直接由團隊伺服器提供已發布的頁面。

<p align="center">
  <img src="./docs/assets/wenlan-architecture-zh-Hant.png" alt="架構示意：App 與 AI 工具共用本地知識庫，背景整理模型為選配。" width="100%">
</p>

- **檢索：** 用 SQLite FTS5 找出相同詞句、BGE 向量找出相近語意（libSQL 的 DiskANN 向量索引），再以加權 RRF 合併排名；基礎搜尋不需 API key。共同實體會提高相關記憶的排名，另可啟用 cross-encoder reranking 精排。選定空間就只回傳該專案的內容。
- **圖譜：** 設定整理模型後，實體抽取與實體消歧會把不同來源裡提到的同一人物、專案或概念連起來；用 Label Propagation（預設）或 Leiden 把相關主題分組。
- **記憶：** 發現存成一則一則獨立的小記憶，不必載入整段對話或整個頁面就能找回。

[檢索、引用與模型](docs/technical-foundations.md)。

<a id="evaluation"></a>

### 評估

這些 LongMemEval（LME）測量結果評估的是已存知識的檢索，不是 AI 回答品質。Recall@5 表示相關資料出現在前五筆結果中的比例。

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

在有 6,000 則記憶和 2,100 個頁面的測試圖書館裡，0.24.1 的搜尋花 0.15 秒，0.24.0 則要 9.8 秒。[版本說明](docs/release-notes/0.24.1.md)。

一萬個頁面的測試（產生的測試頁面，M2 Pro 16 GB，v0.20.0）：App 搜尋 11 到 50 毫秒，重新啟動不到 0.3 秒，記憶體峰值約 1.2 GB。0.20.1 修好搜尋後，AI 工具在同一個資料庫裡找到了全部 30 個罕見測試字詞。

在 0.20.2 匯入一萬篇筆記的 Obsidian vault（虛構的筆記，M2 Pro Mac 16 GB，debug build，由 Claude Code 寫頁面）：15 秒後可以搜尋，約 2 分鐘寫出第一個頁面，約 4 分鐘寫出 8 個帶引用的頁面。

[評估方法與基準詳情](docs/eval/README.md)。

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## 資料與隱私

- 頁面是你電腦上的 Markdown 檔，只會去你讓它去的地方。
- 團隊伺服器會收到你分享的頁面、規則和技能。個人記憶和原始來源檔案不會進入團隊圖書館。分享前請檢查頁面內容。
- 符合條件的頁面可以匯出為 Open Knowledge Format（OKF）資料夾。
- 雲端 AI 工具可能會把找回的內容傳給它的服務商，雲端模型也會收到它處理的內容，所以本地儲存不代表這些互動都留在本機。
- 使用統計預設關閉。

**網頁存取（實驗中）：** 在「設定」中開啟「網頁存取」，就能讓 Claude、ChatGPT 或 Muse 等網頁 AI 用戶端，在你的電腦保持連線時搜尋整個資料庫或指定空間，並讀取你的規則和技能。允許應用程式時可以選「只能搜尋」或「搜尋和寫入」；可以寫入的應用程式還能新增、修改和刪除內容，AI 應用程式可以在每次改動前先問你。查詢與結果會經過中繼服務，詳見[隱私界限](docs/PRIVACY.md#pre-release-standalone-wenlan-relay-connector)。

[檔案位置、備份與移除](docs/setup-and-data.zh-Hant.md#backup-and-removal) · [連網與隱私詳情](docs/PRIVACY.md#when-wenlan-reaches-the-network)。

<a id="learn-more"></a>
<a id="whats-new"></a>

<a id="離線佇列outbox"></a>

<br>

## 進一步了解

- [開始使用與安裝](docs/setup-and-data.zh-Hant.md#installation)
- [連接 AI 工具](docs/setup-with-ai.md)
- [來源與匯入](docs/import-guide.zh-Hant.md)
- [本地檔案、備份與離線使用](docs/setup-and-data.zh-Hant.md)
- [隱私](docs/PRIVACY.md)
- [Doctor 與問題回報](https://wenlan.app/docs/diagnostics-and-issue-reports)
- [團隊伺服器](docs/team-server.md)
- [每次發佈的更新紀錄](CHANGELOG.md)
- [完整文件索引](docs/README.md)

<br>

## 貢獻

歡迎加入 [Discord 社群](https://discord.gg/nmzVTTU3HG)。請在 [GitHub issues](https://github.com/wenlan-app/wenlan/issues) 回報問題或提出功能建議；Issue 是公開的，分享前請遮蔽密鑰與個人資料。

程式碼與文件貢獻請見[貢獻指南](.github/CONTRIBUTING.md)、[安全性回報](.github/SECURITY.md)與[行為準則](.github/CODE_OF_CONDUCT.md)。

<a id="code-signing-policy"></a>

<br>

## 程式碼簽章政策

請見[各平台簽章與公證說明](docs/code-signing.md)。

<a id="license"></a>

<br>

## 授權

本地 runtime、CLI、MCP server、shared types 與 plugins 採用 [Apache-2.0](LICENSE)。桌面 app 與其前端採用 [AGPL-3.0-only](app/LICENSE)；若將修改版作為網路服務運行，須向使用者提供其原始碼。

<a id="acknowledgments"></a>

<br>

## 源流與同類專案

Wenlan 名稱來自文瀾閣，產品方向承接 LLM-wiki 與 agent-memory 脈絡：[Karpathy 的 LLM-wiki note](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f)、[Rohitg00 的提案](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2) 與 [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki)。程式碼文件方面，最接近的同類專案是 [OpenWiki](https://github.com/langchain-ai/openwiki)；文瀾每天開 pull request 的做法參考了它。
