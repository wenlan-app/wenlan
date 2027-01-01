# Bring existing material into Wenlan

[English](import-guide.md) · [繁體中文](import-guide.zh-Hant.md) · [Back to README](../README.md#get-started)

Open **Settings → Sources** and choose the route that matches your material.

## Connect an Obsidian vault

1. Under **Connected sources**, choose **Add source…** (or **Add your first source**), then **Folder**.
2. Pick your vault folder, then choose **Link**.

Most Markdown notes in the vault become pages, and Wenlan keeps each page and its note in sync, but some notes, such as those in `Templates/` and `log.md`, do not become pages. While Wenlan runs, it checks about every 30 seconds for edited, new, renamed, and deleted notes. What you change on those pages in Wenlan is written to the vault, unless the note also changed there since the last sync, in which case the vault's version wins; a page you delete moves its note to the vault’s `.trash/`.

**AI changes to a note's text wait for your OK** at first. From the day after you link a vault, Wenlan asks once: **Let the AI edit the notes in (your vault) directly?** Until you answer **Yes**, such a change waits for you. After **Yes**, AI can edit its own text directly, but your sentences stay protected; changes are kept in the page's history and can be undone. Renames and moves do not wait for your OK: when an AI tool renames a page or moves it within the linked folder, the vault note follows at sync, but moving a page outside the linked folder can send its vault note to `.trash/` at the next sync.

A vault that shows under **Connected sources** is read as a source, not linked. Wenlan **never edits its notes without your OK**. The vault, each folder, and each note have an **AI changes** setting in the source's info:

- **Never** (where your notes start): AI only cites the note. PDFs are always Never.
- **Ask me first**: AI can suggest a change. Notes an AI wants to change appear on the home and in the menu bar, and the file changes only when you choose **Accept**.

A folder or a note can have its own setting; the nearest one wins.

Wenlan's own pages can live in such a vault too. The source's info shows where they are and offers to move them into the vault, so they open in Obsidian next to your notes. Wenlan restarts its background service to finish the move, or asks you to reopen it.

## Connect a Logseq graph — read-only

1. Choose **Add source…**, then **Folder**, and pick the graph folder (the one that holds `pages/`, `journals/`, and `logseq/`).
2. It is kept in sync without asking: Wenlan follows edits, new pages, renames, and deletions about every 30 seconds while you keep writing in Logseq. To stop that, turn off **Keep in sync** in the source's info; **Refresh** there reads changes right away.

Wenlan reads the Markdown pages in `pages/` and `journals/`. Outlines become plain paragraphs and lists, a journal is titled with its date, and block properties such as `id::` are left out. Logseq's backups in `logseq/bak/` are not read, and nothing is written back to Logseq. Graphs made with the newer Logseq database version keep their pages in a database, not in files: export them to Markdown first.

## Import a ChatGPT or Claude conversation ZIP

1. Request an export from your AI account:
   - **ChatGPT:** Settings → Data controls → Export data. [Official instructions](https://help.openai.com/en/articles/7260999-exporting-your-chatgpt-history-and-data).
   - **Claude:** Settings → Privacy → Export data. [Official instructions](https://support.claude.com/en/articles/9450526-export-your-claude-data).
2. Download the export. Choose **Add source…**, then **Past AI chats**, then the **Full history?** link, and drop the ZIP there or choose the file. In a terminal, run `wenlan sources add <file>.zip`. You do not need to unzip it.
3. Check the import result. A conversation you imported before gets only the messages it does not have yet, in the Space it is in now, and is skipped when there are none. A conversation whose text you replaced in Wenlan is left as it is. Further processing may continue in the background.

This imports paired user and assistant text, not attachments or other multimodal content. If Claude provides a manifest JSON, download the conversation ZIPs listed in it and import each ZIP; the manifest itself cannot be imported. This is a snapshot import, not a live connection to your AI account.

## Import existing memories as text

1. Choose **Add source…**, then **Past AI chats**, then **Paste what your AI remembers about you**. The **Import Memories** screen opens.
2. Select ChatGPT, Claude, or Other. Paste the memories you want to keep, **one memory per line**. If needed, use the prompt provided in the form to ask your AI for an export of its memories.
3. Review the text, choose **Import**, then open **View memories** to check what was saved.

Use this for concise preferences, decisions, facts, or lessons you already have. Use the ZIP route above for conversation history.

## Save an email, page, or thread through your AI tool

If your AI tool can read Gmail, Notion, Google Drive, Slack, GitHub, or the web, ask it to keep what it read in Wenlan, for example "save this email to Wenlan". With the Wenlan plugin connected, the tool saves the text together with a link to the original, so pages that cite it open the email or page it came from. You can also save one from the command line: `wenlan sources save --url <link> --title <title> --label gmail < email.txt`.

Wenlan keeps the copy that was saved and does not fetch the original again. When the original changes, ask your tool to save it again with the same link; Wenlan replaces the copy and marks the pages that rely on it for refresh. This works from a local tool such as Claude Code or Codex. Web access for claude.ai and ChatGPT cannot save sources, even for an app you allowed to write.
