# 把既有資料帶進 Wenlan

[English](import-guide.md) · [繁體中文](import-guide.zh-Hant.md) · [回到 README](readme/README.zh-Hant.md#開始使用)

開啟「設定 → 來源」，依手上的資料選擇匯入方式。

## 連接 Obsidian vault

1. 在「已連接的來源」選擇「新增來源…」（尚未連接時為「新增第一個來源」），再選「資料夾」。
2. 選取 vault 資料夾，再按「接上」。

vault 裡的每篇 Markdown 筆記都會變成一個頁面，兩邊保持一致。Wenlan 執行時約每 30 秒檢查一次修改、新增、改名和刪除的筆記。你在 Wenlan 對這些頁面做的變更會寫回 vault；刪除頁面時，對應的筆記會移到 vault 的 `.trash/`。

起初 **AI 對筆記內容的修改要先經過你同意**。連接 vault 的隔天起，Wenlan 會問一次：「要讓 AI 直接改（你的 vault）裡的筆記嗎？」。在你回答「好」之前，這類修改會先等你處理；回答「好」之後，修改會直接寫入，並記在頁面歷史裡，可以還原。改名和搬移不會等你同意：AI 工具把這些頁面改名或搬移會立刻生效，vault 也會跟著改。

出現在「已連接的來源」裡的 vault，是以來源方式讀取，不是上面的連接方式。Wenlan **沒有你同意，不會改動它的筆記**。整個 vault、每個資料夾和每篇筆記，在來源資訊裡都有「AI 修改」設定：

- **不能改**（筆記的預設）：AI 只會引用這篇筆記。PDF 一律是「不能改」。
- **先問我**：AI 可以提出修改建議。AI 想改的筆記會出現在首頁和選單列，你按「接受」才會寫進檔案。

資料夾或筆記可以有自己的設定，以最接近的那一層為準。

Wenlan 自己的筆記也可以放進這種 vault。來源資訊會顯示它們放在哪裡，並提供搬進 vault 的選項，搬過去後就能在 Obsidian 裡和你的筆記一起打開。Wenlan 會重新啟動背景服務來完成搬移，或請你重新開啟 Wenlan。

## 連接 Logseq 圖譜：唯讀

1. 選擇「新增來源…」，再選「資料夾」，選取圖譜資料夾（裡面有 `pages/`、`journals/` 和 `logseq/` 的那個）。
2. 加入後直接持續同步，不會另外詢問：你繼續在 Logseq 寫，Wenlan 約每 30 秒跟上修改、新增、改名和刪除的頁面。不想同步時，在來源資訊裡關掉「持續同步」；在那裡按「重新整理」可以馬上讀入變更。

Wenlan 讀取 `pages/` 和 `journals/` 裡的 Markdown 頁面。大綱會整理成一般段落和清單，日記用日期當標題，`id::` 這類區塊屬性會略過。Logseq 放在 `logseq/bak/` 的備份不會讀取，也不會寫回 Logseq。新版 Logseq 資料庫版把頁面存在資料庫而不是檔案裡，請先匯出成 Markdown 再連接。

## 匯入 ChatGPT／Claude 對話 ZIP

1. 在 AI 帳戶中申請匯出：
   - **ChatGPT：** 設定 → 資料控制 → 匯出資料。[官方說明](https://help.openai.com/en/articles/7260999-exporting-your-chatgpt-history-and-data)。
   - **Claude：** 設定 → 隱私 → 匯出資料。[官方說明](https://support.claude.com/en/articles/9450526-export-your-claude-data)。
2. 下載匯出檔。選擇「新增來源…」，再選「以前的 AI 聊天」，然後點「想帶入完整記錄？」連結，將 ZIP 拖到那裡，或選取檔案。在終端機也可以執行 `wenlan sources add <檔案>.zip`。不必解壓縮。
3. 查看匯入結果。先前匯入過的對話只會補上還沒有的訊息，放在它目前所在的 Space；沒有新訊息就略過。你在 Wenlan 裡換掉過文字的對話保持原樣。後續處理可能仍在背景進行。

這裡匯入的是成對的使用者與助理文字，不含附件或其他多模態內容。若 Claude 提供的是 manifest JSON，請依清單下載對話 ZIP 並分別匯入；manifest 本身無法匯入。這是匯入當次匯出的紀錄，不會持續連接你的 AI 帳戶。

## 貼上文字匯入記憶

1. 選擇「新增來源…」，再選「以前的 AI 聊天」，然後選「貼上 AI 記得的你」，會開啟「匯入記憶」畫面。
2. 選擇 ChatGPT、Claude 或其他來源，貼上想保留的記憶，**每行一則**。需要時可使用表單提供的提示詞，請 AI 匯出它記住的內容。
3. 檢查文字後按「匯入」，再開啟「查看記憶」，確認保存的內容。

這種方式適合已有的簡短偏好、決定、事實或經驗；完整對話紀錄請用上方的 ZIP 匯入。

## 透過 AI 工具存下郵件、頁面或討論串

如果你的 AI 工具讀得到 Gmail、Notion、Google Drive、Slack、GitHub 或網頁，可以請它把讀到的內容存進 Wenlan，例如「把這封信存進 Wenlan」。接上 Wenlan 外掛後，工具會連同原文連結一起存下，引用它的筆記就能點回原本的郵件或頁面。也可以用命令列存一份：`wenlan sources save --url <連結> --title <標題> --label gmail < email.txt`。

Wenlan 保留存下的那一份，不會再去抓原文。原文更新後，請工具用同一個連結再存一次，Wenlan 會換成新的內容，並把引用它的頁面標記為需要更新。這要用本機工具，例如 Claude Code 或 Codex；claude.ai 和 ChatGPT 的網頁存取無法存來源，就算你允許那個 App 寫入也一樣。
