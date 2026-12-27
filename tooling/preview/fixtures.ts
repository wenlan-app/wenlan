// SPDX-License-Identifier: AGPL-3.0-only
// Fixture data for the browser preview harness. Mirrors the shapes in
// PageDetail.citations.test.tsx so the preview shows the same states the
// tests assert.
import type {
  Page,
  PageCitation,
  PageLinksResponse,
  PageSourceWithMemory,
  ListPageRevisionsResponse,
  PendingRevisionItem,
  RecentActivityItem,
  RefinementProposalSummary,
  MemoryItem,
  Entity,
  EntityDetail,
  RelationWithEntity,
  DistillReviewResponse,
  PageChange,
  ListMemoryRevisionsResponse,
  RegisteredSource,
  SessionDetail,
  PageSessionEntry,
  KnowledgeGraph,
  ThingNightPoints,
} from "../../app/ui/lib/tauri";

const cite = (
  occurrence: number,
  marker: number,
  over: Partial<PageCitation> = {},
): PageCitation => ({
  occurrence,
  marker,
  source_kind: "memory",
  locator: `mem-${marker}`,
  score: 0.9,
  status: "verified",
  scope: "sentence",
  ...over,
});

const CITED_CONTENT = `# Wenlan Daemon Architecture

The wenlan daemon runs entirely on the local machine, with no cloud dependency for core recall.[1] Storage is backed by libSQL with vector search extensions.[2]

## Storage layer

Distilled pages and raw memories share a single database file.[3] The schema versioning strategy follows the upstream design notes.[4]

## Distillation

Pages are compiled from source memories by the pipeline described in [[Memory Distillation]].[5] Authored sections survive re-distillation untouched.[6]

See also [[LibSQL Storage]].
`;

const base = {
  summary: null,
  entity_id: null,
  domain: "architecture",
  source_memory_ids: ["mem-1", "mem-2"],
  version: 3,
  status: "active",
  created_at: "2026-06-20T09:00:00+00:00",
  last_compiled: "2026-07-02T18:30:00+00:00",
  last_modified: "2026-07-02T18:30:00+00:00",
};

export const PAGES: Record<string, Page> = {
  "page-how-i-work": {
    ...base,
    id: "page-how-i-work",
    title: "How I work — Wenlan",
    summary: null,
    space: "Wenlan",
    domain: "Wenlan",
    creation_kind: "authored",
    source_memory_ids: [],
    version: 4,
    created_at: "2026-11-12T18:00:00+00:00",
    last_compiled: "2026-11-15T11:00:00+00:00",
    last_modified: "2026-11-15T11:00:00+00:00",
    content: `# How I work — Wenlan

These are this Space's approved working rules. Wenlan suggests the first version; only the person accepts it. After that Wenlan may maintain grounded lines automatically. Edit a line to make it yours; delete it to keep that line out.

- [rule] 先討論再動手寫程式 — Source: 工作方式 (page-working-style) r3 at 1794211200 — Quote: "先討論再動手寫程式" <!-- wenlan-rule:rule-preview-1 -->
- [decision] PR 只走合併佇列，不直接推上 main — Source: 發版流程 (page-release-flow) r8 at 1794211200 — Quote: "完成後直接推上 main" <!-- wenlan-rule:rule-preview-2 -->
- [rule] 回覆用繁體中文，先講結論 — Source: 溝通偏好 (page-communication) r2 at 1794038400 — Quote: "回覆用繁體中文，先講結論" <!-- wenlan-rule:rule-preview-3 -->
- [pitfall] 測試要用獨立資料夾，別碰真的圖書館 — Source: 測試隔離 (page-test-isolation) r5 at 1793952000 — Quote: "測試要用獨立資料夾，別碰真的圖書館" <!-- wenlan-rule:rule-preview-4 -->
`,
    citations: [],
  } as Page,
  // A page whose sentences came from an AI conversation (UX-WHO-6):
  // `?page=page-said&said=1`.
  "page-said": {
    ...base,
    id: "page-said",
    title: "0.21 發布",
    content: `# 0.21 發布

我們決定 0.21 一次發，等 Zotero 那幾個 PR 進來。[1] 首頁只放你自己對話裡在做的事。[2]
`,
    citations: [
      cite(1, 1, { locator: "mem_said_release" }),
      cite(2, 2, { locator: "mem_said_home" }),
    ],
  } as Page,
  "page-cited": {
    ...base,
    id: "page-cited",
    title: "Wenlan Daemon Architecture",
    content: CITED_CONTENT,
    citations: [
      cite(1, 1),
      cite(2, 2, { status: "unverified" }),
      cite(3, 3, { locator: "mem-9" }),
      cite(4, 4, {
        source_kind: "external_url",
        locator: "https://docs.turso.tech/libsql",
      }),
      cite(5, 5, {
        source_kind: "external_file",
        locator: "/Users/lucian/notes/distillation-design.md",
      }),
      cite(6, 6, { source_kind: "authored", locator: "authored" }),
    ],
  } as Page,
  // Notes citing documents an agent saved from other apps (save_source).
  "page-saved-sources": {
    ...base,
    id: "page-saved-sources",
    title: "Q4 Launch Planning",
    content: `# Q4 Launch Planning

The launch date moved to November after the vendor confirmed the revised invoice.[1] The roadmap keeps onboarding as the first milestone and defers the import work.[2] The team agreed to publish the notes once the checklist is complete.[3]
`,
    citations: [
      cite(1, 1, {
        source_kind: "external_url",
        locator: "https://mail.google.com/mail/u/0/#inbox/FMfcgzQVxkLpRt",
      }),
      cite(2, 2, {
        source_kind: "external_url",
        locator: "https://www.notion.so/team/Q4-roadmap-1a2b3c",
      }),
      cite(3, 3, {
        source_kind: "external_url",
        locator: "https://example.com/blog/local-first",
      }),
    ],
  } as Page,
  "page-saved-sources-zh": {
    ...base,
    id: "page-saved-sources-zh",
    title: "第四季發表規劃",
    content: `# 第四季發表規劃

供應商確認修正後的發票後，發表日期延到十一月。[1] 路線圖仍以新手引導為第一個里程碑，匯入功能往後排。[2] 團隊決定在檢查清單完成後公開這份筆記。[3]
`,
    citations: [
      cite(1, 1, {
        source_kind: "external_url",
        locator: "https://mail.google.com/mail/u/0/#inbox/FMfcgzQVxkLpRt",
      }),
      cite(2, 2, {
        source_kind: "external_url",
        locator: "https://www.notion.so/team/Q4-roadmap-1a2b3c",
      }),
      cite(3, 3, {
        source_kind: "external_url",
        locator: "https://example.com/blog/local-first",
      }),
    ],
  } as Page,
  // One memory cited twice (issue #907): both chips read 1, the footnote
  // number of its first citation, not their position among the markers.
  "page-cited-repeat": {
    ...base,
    id: "page-cited-repeat",
    title: "Recall Pipeline",
    content: `# Recall Pipeline

Wenlan keeps recall on the local machine, so a query never leaves the device.[1] Search combines keyword and vector matches before ranking.[2] Each result names the memory it came from, and the reranker runs on the device as well.[1] The storage layout follows the libSQL notes.[3]
`,
    citations: [
      cite(1, 1),
      cite(2, 2),
      cite(3, 1),
      cite(4, 3, { source_kind: "external_url", locator: "https://docs.turso.tech/libsql" }),
    ],
  } as Page,
  "page-cited-repeat-zh": {
    ...base,
    id: "page-cited-repeat-zh",
    title: "回想流程",
    content: `# 回想流程

Wenlan 把回想留在本機，查詢不會離開這台裝置。[1] 搜尋會先合併關鍵字與向量比對，再排序結果。[2] 每筆結果都會標出來源記憶，重新排序也在裝置上執行。[1] 儲存配置沿用 libSQL 的說明文件。[3]
`,
    citations: [
      cite(1, 1),
      cite(2, 2),
      cite(3, 1),
      cite(4, 3, { source_kind: "external_url", locator: "https://docs.turso.tech/libsql" }),
    ],
  } as Page,
  "page-cleared": {
    ...base,
    id: "page-cleared",
    title: "Edit-Cleared Citations",
    content: CITED_CONTENT,
    citations: [],
  } as Page,
  "page-mismatch": {
    ...base,
    id: "page-mismatch",
    title: "Mismatched Citations",
    content:
      "# Mismatched Citations\n\nOnly two markers here.[1] But three citations arrive from the wire.[2]",
    citations: [cite(1, 1), cite(2, 2), cite(3, 3)],
  } as Page,
  "page-plain": {
    ...base,
    id: "page-plain",
    title: "Memory Distillation",
    content:
      "# Memory Distillation\n\nA page with no citation markers at all — the pre-citations rendering path.",
    citations: undefined,
  } as Page,
  // A wiki page with Mermaid diagrams (module map and one flow), as
  // `/wenlan wiki` writes them, in English and Traditional Chinese.
  "page-diagram": {
    ...base,
    id: "page-diagram",
    title: "Module map",
    content: `# Module map

Wenlan is one daemon that every tool talks to. The CLI, the MCP server and the desktop app never open the database themselves; they call the daemon's HTTP API.

\`\`\`mermaid
flowchart LR
  cli["wenlan CLI"] --> server
  mcp["wenlan-mcp"] --> server
  app["Desktop app"] --> server
  server["wenlan-server (daemon)"] --> core["wenlan-core"]
  core --> db[("libSQL database")]
  core --> pages["Pages folder"]
\`\`\`

**wenlan-server** owns HTTP and is the only writer to the database. **wenlan-core** holds the business logic: storage, search, and steep.

## How a page is written

\`\`\`mermaid
flowchart TD
  ask["AI tool calls write_page"] --> check{"Cited code still there?"}
  check -- "yes" --> save["Save page and its code basis"]
  check -- "no" --> refuse["Refuse and name the span"]
  save --> watch["Recheck when the code changes"]
\`\`\`

When the cited code changes later, the page goes on steep's list instead of being rewritten on the spot.

## A wide diagram

\`\`\`mermaid
flowchart LR
  cli["CLI (cli.ts)"] -- "POST /jobs, GET /jobs/:id" --> server["HTTP server (server.ts)"]
  server -- "enqueue" --> queue["In-memory queue (queue.ts)"]
  queue -- "dequeue" --> consumer["Consumer (consumer.ts)"]
  consumer -- "runHandler" --> handlers["Handlers (handlers.ts)"]
  consumer -- "saveJob" --> store[("SQLite store (store.ts)")]
  server -- "getJob" --> store
\`\`\`

## Plain code

\`\`\`sh
pnpm install && pnpm exec vite --config tooling/vite.preview.config.ts --port 1421 --strictPort --host 127.0.0.1
\`\`\`

\`\`\`
wiki/overview.md
\`\`\`

## A diagram Mermaid cannot draw

\`\`\`mermaid
flowchart LR
  a -->
\`\`\`

The rest of the page still reads normally.
`,
    citations: undefined,
  } as Page,
  "page-diagram-zh": {
    ...base,
    id: "page-diagram-zh",
    title: "模組地圖",
    content: `# 模組地圖

Wenlan 只有一個背景服務，所有工具都找它。命令列、MCP 和桌面 App 都不直接碰資料庫，而是呼叫它的 HTTP 介面。

\`\`\`mermaid
flowchart LR
  cli["wenlan 命令列"] --> server
  mcp["wenlan-mcp"] --> server
  app["桌面 App"] --> server
  server["wenlan-server（背景服務）"] --> core["wenlan-core"]
  core --> db[("libSQL 資料庫")]
  core --> pages["頁面資料夾"]
\`\`\`

**wenlan-server** 負責 HTTP，也是唯一會寫資料庫的地方。**wenlan-core** 放真正的邏輯：儲存、搜尋和沉澱。

## 一頁是怎麼寫進來的

\`\`\`mermaid
flowchart TD
  ask["AI 工具呼叫 write_page"] --> check{"引用的程式碼還在嗎？"}
  check -- "在" --> save["存下頁面和程式依據"]
  check -- "不在" --> refuse["拒絕，並指出哪幾行"]
  save --> watch["程式碼改了就重新檢查"]
\`\`\`

之後引用的程式碼若有變動，這頁會排進沉澱清單，而不是當場改寫。
`,
    citations: undefined,
  } as Page,
  // --- page_merge dossier pair 1: subset case (nothing lost) ---
  "page-threads-ranking": {
    id: "page-threads-ranking",
    title: "Threads Ranking Signals",
    summary: null,
    content: `# Threads Ranking Signals

Engagement velocity in the first 30 minutes matters more than raw follower count — a small account with a fast reply burst can outrank a big account's slower engagement. Accounts with a track record of quick, relevant replies get a small ranking boost on their own posts too.

Video and image posts consistently outperform text-only in the For You feed, but only when the caption stays under two sentences; longer captions suppress reach even on identical media.

Quote posts inherit part of the original post's velocity signal, which is why quoting a high-velocity post is a common growth tactic. The feed itself re-ranks every few minutes rather than staying static per session.`,
    entity_id: null,
    domain: "social-media",
    source_memory_ids: [
      "mem-rank-1",
      "mem-rank-2",
      "mem-rank-3",
      "mem-rank-4",
      "mem-rank-5",
      "mem-rank-6",
    ],
    version: 3,
    status: "active",
    created_at: "2026-06-15T10:00:00+00:00",
    last_compiled: "2026-07-08T16:45:00+00:00",
    last_modified: "2026-07-08T16:45:00+00:00",
  } as Page,
  "page-threads-ranking-draft": {
    id: "page-threads-ranking-draft",
    title: "Threads Algorithm Notes (draft)",
    summary: null,
    content: `# Threads Algorithm Notes (draft)

Early notes from digging into how Threads ranks posts in the For You feed, before I had all the details straight.

Engagement velocity in the first 30 minutes after posting seems to matter a lot more than raw follower count — a post from a small account that gets a burst of replies and reposts right away can outrank a big account's post that got the same total engagement spread over a day. Accounts that reply quickly and relevantly to others build up some kind of reputation signal that carries over and nudges their own posts too, though I don't have a clean way to measure how much yet.

Media matters: photo and video posts consistently do better than text-only posts in the For You feed. Caption length interacts with this though — once you go past roughly two sentences, reach drops noticeably even on the same media, so it is not just "add a photo and you are set."

One growth tactic that keeps coming up: quoting a post that already has high velocity passes along some fraction of its engagement signal to the quote post itself, which is presumably why quote-posting trending content is so common. Still need to check whether this decays with time since the original post.`,
    entity_id: null,
    domain: "social-media",
    source_memory_ids: ["mem-rank-1", "mem-rank-2", "mem-rank-3", "mem-rank-4", "mem-rank-5"],
    version: 1,
    status: "active",
    created_at: "2026-06-02T08:30:00+00:00",
    last_compiled: "2026-06-02T08:30:00+00:00",
    last_modified: "2026-06-02T08:30:00+00:00",
  } as Page,
  // --- page_merge dossier pair 2: transfer case (2 sources move) ---
  "page-threads-antipatterns": {
    id: "page-threads-antipatterns",
    title: "Threads Content Anti-Patterns",
    summary: null,
    content: `# Threads Content Anti-Patterns

Posting more than about four times an hour visibly suppresses reach on each post, even when every post performs well on its own. Explicit engagement-bait phrasing ("comment YES if you agree") gets flagged and suppressed rather than boosted.

Reposting the same content within 24 hours reads as spam and tanks both posts. More than two or three hashtags correlates with lower reach — the opposite of old Instagram-era advice. Replying to your own post repeatedly to "bump" it can suppress the original too.`,
    entity_id: null,
    domain: "social-media",
    source_memory_ids: [
      "mem-anti-1",
      "mem-anti-2",
      "mem-anti-3",
      "mem-anti-4",
      "mem-anti-5",
      "mem-anti-6",
    ],
    version: 3,
    status: "active",
    created_at: "2026-06-18T11:15:00+00:00",
    last_compiled: "2026-07-09T09:20:00+00:00",
    last_modified: "2026-07-09T09:20:00+00:00",
  } as Page,
  "page-threads-antipatterns-old": {
    id: "page-threads-antipatterns-old",
    title: "Threads Posting Mistakes (old)",
    summary: null,
    content: `# Threads Posting Mistakes (old)

Older, messier notes on things that seem to hurt reach on Threads — collected before I had a cleaner list.

Engagement-bait phrasing like "comment YES if you agree" or "tag someone who needs this" does not get boosted the way it might on other platforms; it gets flagged and actively suppressed instead, which surprised me at first.

Reposting the exact same content within 24 hours reads as spam to the ranking system and appears to tank the reach of both the original and the repost, not just the newer one. Hashtag stuffing is similarly counterproductive — more than two or three hashtags per post correlates with lower reach, the opposite of the old Instagram-era advice to tag everything.

Replying to your own post multiple times in a row to "bump" it back to the top of followers' feeds reads as spam behavior and can suppress the original post's distribution too.

Two things I have not confirmed yet: whether posting the exact same caption to Threads and Instagram at the same time hurts the Threads post specifically, and whether deleting an underperforming post and immediately reposting it resets its distribution to zero rather than giving it a second look.`,
    entity_id: null,
    domain: "social-media",
    source_memory_ids: [
      "mem-anti-3",
      "mem-anti-4",
      "mem-anti-5",
      "mem-anti-6",
      "mem-anti-7",
      "mem-anti-8",
    ],
    version: 1,
    status: "active",
    created_at: "2026-06-05T14:00:00+00:00",
    last_compiled: "2026-06-05T14:00:00+00:00",
    last_modified: "2026-06-05T14:00:00+00:00",
  } as Page,
};

// Pristine copies so the mock redistill_page can restore after update_page
// clears citations (mirrors the backend edit-path contract).
export const PRISTINE: Record<string, Page> = JSON.parse(JSON.stringify(PAGES));

const memory = (
  id: string,
  title: string,
  content: string,
  lastModified: number,
) => ({
  source: { page_id: "page-cited", memory_source_id: id, linked_at: 1_750_000_000 },
  memory: {
    source_id: id,
    title,
    content,
    summary: null,
    memory_type: "memory",
    domain: null,
    source_agent: "claude-code",
    confidence: 0.92,
    confirmed: true,
    pinned: false,
    supersedes: null,
    last_modified: lastModified,
    chunk_count: 1,
  },
});

export const SOURCES: PageSourceWithMemory[] = [
  memory(
    "mem-1",
    "Local-first decision",
    "We keep the daemon local-first: recall never leaves the machine.",
    1_751_300_000,
  ),
  memory(
    "mem-2",
    "libSQL storage choice",
    "Chose libSQL over sqlite-vss for the built-in vector extension.",
    1_748_000_000,
  ),
  // mem-9 is deliberately absent: exercises the unresolvable-source fallback
  // in CitationChip and the count-vs-rows case in PageInfo.
];

// Recent sources for the repeat-citation pages, so the citation card shows a
// relative time in hours ("15h ago" / "15 小時前") rather than a date.
const nowSeconds = Math.floor(Date.now() / 1000);
const recentSources = (pageId: string): PageSourceWithMemory[] => [
  memory("mem-1", "Local-first decision", "We keep the daemon local-first: recall never leaves the machine.", nowSeconds - 15 * 3600 - 60),
  memory("mem-2", "Hybrid search", "Search merges keyword and vector matches, then ranks them.", nowSeconds - 3 * 86400),
].map((row) => ({ ...row, source: { ...row.source, page_id: pageId } }));
export const REPEAT_CITED_SOURCES: Record<string, PageSourceWithMemory[]> = {
  "page-cited-repeat": recentSources("page-cited-repeat"),
  "page-cited-repeat-zh": recentSources("page-cited-repeat-zh"),
};

export const LINKS: PageLinksResponse = {
  outbound: [
    { label: "Memory Distillation", target_page_id: "page-plain" },
    { label: "LibSQL Storage", target_page_id: null },
  ],
  inbound: [{ source_page_id: "page-plain", label: "Wenlan Daemon Architecture" }],
};

// --- review queue fixtures (DistillReviewPanel + ReviewDialog preview) ---

const reviewMemory = (
  id: string,
  title: string,
  content: string,
  lastModified: number,
): MemoryItem => ({
  source_id: id,
  title,
  content,
  summary: null,
  memory_type: "memory",
  domain: null,
  source_agent: "claude-code",
  confidence: 0.9,
  confirmed: true,
  pinned: false,
  supersedes: null,
  last_modified: lastModified,
  chunk_count: 1,
});

export const REVIEW_MEMORIES: Record<string, MemoryItem> = {
  "mem-pkg": reviewMemory(
    "mem-pkg",
    "JS package manager preference",
    "Lucian prefers npm for JavaScript package management across projects.",
    1_751_300_000,
  ),
  "mem-daemon-port": reviewMemory(
    "mem-daemon-port",
    "Daemon port convention",
    "The wenlan daemon listens on port 7878 and the dev server runs on 1420. Restarting the daemon requires killing the old process first before the port frees up.",
    1_751_100_000,
  ),
  "mem-review-flow": reviewMemory(
    "mem-review-flow",
    "Review workflow",
    "Review happens through the plugin /curate command, one item at a time in the terminal.",
    1_750_900_000,
  ),
  "mem-editor-a": reviewMemory(
    "mem-editor-a",
    "Editor choice",
    "Uses Visual Studio Code as the main editor.",
    1_750_800_000,
  ),
  "mem-editor-b": reviewMemory(
    "mem-editor-b",
    "Editor note",
    "Recently switched to Zed for Rust work.",
    1_751_200_000,
  ),
  "mem-preview-harness": reviewMemory(
    "mem-preview-harness",
    "Preview harness architecture",
    "The preview harness mocks Tauri's invoke() so review-queue UI can be exercised without the daemon running.",
    1_751_400_000,
  ),
};

// --- page_merge dossier fixtures (ReviewPageMerge preview) ---
// Two scenarios exercising deriveMergeLedger's two verdicts:
//  - "ranking" pair: retire's sources are a strict subset of keep's ->
//    onlyRetire = [] -> the green "nothing lost, safe" banner.
//  - "antipatterns" pair: retire has 2 sources keep doesn't -> onlyRetire
//    has 2 -> the indigo "2 sources move" banner.

const RANKING_MEMORIES: Record<string, MemoryItem> = {
  "mem-rank-1": reviewMemory(
    "mem-rank-1",
    "Engagement velocity beats follower count",
    "Threads posts get a ranking boost from replies and reposts in the first 30 minutes, more than from the poster's total follower count.",
    1_749_400_000,
  ),
  "mem-rank-2": reviewMemory(
    "mem-rank-2",
    "Reply reputation carries over",
    "Accounts with a track record of fast, relevant replies to others seem to get a small ranking boost on their own posts too.",
    1_749_500_000,
  ),
  "mem-rank-3": reviewMemory(
    "mem-rank-3",
    "Video and image posts outperform text",
    "Photo and video posts consistently outrank text-only posts in the Threads For You feed.",
    1_749_600_000,
  ),
  "mem-rank-4": reviewMemory(
    "mem-rank-4",
    "Caption length suppresses reach",
    "Captions longer than about two sentences reduce reach on Threads even when the underlying media is identical.",
    1_749_700_000,
  ),
  "mem-rank-5": reviewMemory(
    "mem-rank-5",
    "Quote posts inherit engagement signal",
    "Quoting a post with high engagement velocity passes along part of that signal to the quote post — a common growth tactic.",
    1_749_800_000,
  ),
  // Only in the keep page: observed after the draft page was written, which
  // is why the draft's 5 sources are a strict subset of these 6.
  "mem-rank-6": reviewMemory(
    "mem-rank-6",
    "For You feed re-ranks continuously",
    "The Threads For You feed appears to re-rank every few minutes rather than staying static per session; scrolling back up surfaces a new ordering.",
    1_751_950_000,
  ),
};

const ANTIPATTERN_MEMORIES: Record<string, MemoryItem> = {
  "mem-anti-1": reviewMemory(
    "mem-anti-1",
    "Overposting kills reach",
    "Posting more than about four times in an hour on Threads visibly suppresses reach on each individual post, even when each one performs well on its own.",
    1_750_100_000,
  ),
  "mem-anti-2": reviewMemory(
    "mem-anti-2",
    "External links throttled",
    "Posts containing an external link get noticeably less initial distribution than link-free posts on Threads.",
    1_750_150_000,
  ),
  "mem-anti-3": reviewMemory(
    "mem-anti-3",
    "Engagement bait phrasing",
    "Explicit engagement-bait phrasing like 'comment YES if you agree' gets flagged and suppressed on Threads rather than boosted.",
    1_750_200_000,
  ),
  "mem-anti-4": reviewMemory(
    "mem-anti-4",
    "Reposting own content too soon",
    "Reposting the same content within 24 hours reads as spam to Threads' ranking system and tanks both posts' reach.",
    1_750_250_000,
  ),
  "mem-anti-5": reviewMemory(
    "mem-anti-5",
    "Hashtag stuffing",
    "More than two or three hashtags per post correlates with lower reach on Threads, the opposite of the old Instagram-era advice.",
    1_750_300_000,
  ),
  "mem-anti-6": reviewMemory(
    "mem-anti-6",
    "Thread-bombing own replies",
    "Replying to your own post multiple times in a row to 'bump' it reads as spam and can suppress the original post's distribution.",
    1_750_350_000,
  ),
  // Only in the retired page: unconfirmed hypotheses the draft raised but
  // the canonical page hasn't absorbed yet — these 2 are what "moves".
  "mem-anti-7": reviewMemory(
    "mem-anti-7",
    "Cross-posting identical captions",
    "Posting the exact same caption simultaneously to Threads and Instagram measurably reduces the Threads post's own reach.",
    1_750_900_000,
  ),
  "mem-anti-8": reviewMemory(
    "mem-anti-8",
    "Deleting and reposting resets reach",
    "Deleting an underperforming post and reposting it immediately resets it to zero distribution instead of giving it a second chance.",
    1_750_950_000,
  ),
};

function mergeSource(
  pageId: string,
  mem: MemoryItem,
  linkedAt: number,
): PageSourceWithMemory {
  return { source: { page_id: pageId, memory_source_id: mem.source_id, linked_at: linkedAt }, memory: mem };
}

export const MERGE_SOURCES: Record<string, PageSourceWithMemory[]> = {
  "page-threads-ranking": [
    RANKING_MEMORIES["mem-rank-1"],
    RANKING_MEMORIES["mem-rank-2"],
    RANKING_MEMORIES["mem-rank-3"],
    RANKING_MEMORIES["mem-rank-4"],
    RANKING_MEMORIES["mem-rank-5"],
    RANKING_MEMORIES["mem-rank-6"],
  ].map((mem) => mergeSource("page-threads-ranking", mem, mem.last_modified + 1_800)),
  "page-threads-ranking-draft": [
    RANKING_MEMORIES["mem-rank-1"],
    RANKING_MEMORIES["mem-rank-2"],
    RANKING_MEMORIES["mem-rank-3"],
    RANKING_MEMORIES["mem-rank-4"],
    RANKING_MEMORIES["mem-rank-5"],
  ].map((mem) => mergeSource("page-threads-ranking-draft", mem, mem.last_modified + 900)),
  "page-threads-antipatterns": [
    ANTIPATTERN_MEMORIES["mem-anti-1"],
    ANTIPATTERN_MEMORIES["mem-anti-2"],
    ANTIPATTERN_MEMORIES["mem-anti-3"],
    ANTIPATTERN_MEMORIES["mem-anti-4"],
    ANTIPATTERN_MEMORIES["mem-anti-5"],
    ANTIPATTERN_MEMORIES["mem-anti-6"],
  ].map((mem) => mergeSource("page-threads-antipatterns", mem, mem.last_modified + 1_800)),
  "page-threads-antipatterns-old": [
    ANTIPATTERN_MEMORIES["mem-anti-3"],
    ANTIPATTERN_MEMORIES["mem-anti-4"],
    ANTIPATTERN_MEMORIES["mem-anti-5"],
    ANTIPATTERN_MEMORIES["mem-anti-6"],
    ANTIPATTERN_MEMORIES["mem-anti-7"],
    ANTIPATTERN_MEMORIES["mem-anti-8"],
  ].map((mem) => mergeSource("page-threads-antipatterns-old", mem, mem.last_modified + 900)),
};

const reviewRevisions = (): PendingRevisionItem[] => [
  {
    target_source_id: "mem-pkg",
    revision_source_id: "mem-pkg-rev",
    revision_content:
      "Lucian prefers pnpm for JavaScript package management across projects, keeping npm only for one-off npx invocations.",
    source_agent: "claude-code",
    last_modified: 1_752_000_000,
    target_kind: "memory" as const,
  },
  {
    target_source_id: "mem-daemon-port",
    revision_source_id: "mem-daemon-port-rev",
    revision_content:
      "The wenlan daemon listens on port 7878 and the dev server runs on 1420. The preview harness uses 1421.",
    source_agent: "codex",
    last_modified: 1_752_000_100,
    target_kind: "memory" as const,
  },
  {
    target_source_id: "mem-review-flow",
    revision_source_id: "mem-review-flow-rev",
    revision_content:
      "Review happens in the desktop app: a queue page with a before/after diff dialog, approve or dismiss per item.",
    source_agent: "claude-code",
    last_modified: 1_752_000_200,
    target_kind: "memory" as const,
  },
];

// `?mode=review&revision=replaced` (UX-WHO-2): a page card that a newer
// proposal for the same page has already replaced. Approving or dismissing it
// gets the daemon's `page_revision_replaced` conflict (mocks/core.ts), and the
// queue's refetch then holds the newer card in its place.
export const REPLACED_REVIEW =
  typeof window !== "undefined"
  && new URLSearchParams(window.location.search).get("revision") === "replaced";

export const REPLACED_PAGE_CARD: PendingRevisionItem = {
  target_source_id: "page-plain",
  revision_source_id: "mem-plain-rev-old",
  revision_content:
    "# Memory Distillation\n\nDistillation turns related memories into one page that cites each memory it rests on.",
  source_agent: "claude-code",
  last_modified: 1_752_000_500,
  target_kind: "page" as const,
  review_reason: "owned",
};

export const NEWER_PAGE_CARD: PendingRevisionItem = {
  target_source_id: "page-plain",
  revision_source_id: "mem-plain-rev-new",
  revision_content:
    "# Memory Distillation\n\nDistillation turns related memories into one page that cites each memory it rests on, and it reruns when one of those memories changes.",
  source_agent: "codex",
  last_modified: 1_752_000_600,
  target_kind: "page" as const,
  review_reason: "owned",
};

const reviewProposals = (): RefinementProposalSummary[] => [
  {
    id: "prop-merge-vscode",
    action: "entity_merge",
    source_ids: ["ent-vscode", "ent-vs-code"],
    payload: {
      action: "entity_merge",
      existing_id: "ent-vscode",
      new_id: "ent-vs-code",
      similarity: 0.93,
    } as RefinementProposalSummary["payload"],
    confidence: 0.93,
    created_at: "2026-07-08T14:20:00Z",
  },
  {
    id: "prop-contra-editor",
    action: "detect_contradiction",
    source_ids: ["mem-editor-a", "mem-editor-b"],
    payload: { action: "detect_contradiction" } as RefinementProposalSummary["payload"],
    confidence: 0.78,
    created_at: "2026-07-09T09:05:00Z",
  },
  {
    id: "prop-page-merge-arch",
    action: "page_merge",
    // Daemon order: source_ids[0] survives, source_ids[1] is absorbed.
    // Subset case: the draft's 5 sources are all present in the keep page's
    // 6, so the merge dossier renders the green "nothing lost" verdict.
    source_ids: ["page-threads-ranking", "page-threads-ranking-draft"],
    payload: {
      action: "page_merge",
      left_page_id: "page-threads-ranking",
      right_page_id: "page-threads-ranking-draft",
      source_overlap: 5,
      source_overlap_ratio: 1.0,
    } as RefinementProposalSummary["payload"],
    confidence: 1.0,
    created_at: "2026-07-10T08:26:41Z",
  },
  {
    id: "prop-page-merge-antipatterns",
    action: "page_merge",
    // Transfer case: the retired page has 2 sources (unconfirmed
    // hypotheses) not yet in the keep page, so the dossier renders the
    // indigo "2 sources move" verdict instead of the safe one.
    source_ids: ["page-threads-antipatterns", "page-threads-antipatterns-old"],
    payload: {
      action: "page_merge",
      left_page_id: "page-threads-antipatterns",
      right_page_id: "page-threads-antipatterns-old",
      source_overlap: 4,
      source_overlap_ratio: 0.67,
    } as RefinementProposalSummary["payload"],
    confidence: 0.88,
    created_at: "2026-07-10T11:05:00Z",
  },
  {
    id: "prop-rel-conflict-editor",
    action: "relation_conflict",
    // Daemon order: source_ids[0] is the new relation, [1] the existing one.
    source_ids: ["rel-uses-new", "rel-uses-old"],
    payload: {
      action: "relation_conflict",
      existing_id: "rel-uses-old",
      new_id: "rel-uses-new",
      from: "Lucian",
      to: "Zed",
      old_type: "EVALUATES",
      new_type: "USES_DAILY",
    } as RefinementProposalSummary["payload"],
    confidence: 0.82,
    created_at: "2026-07-09T18:40:00Z",
  },
  {
    id: "prop-keep-or-archive-scratch",
    action: "page_keep_or_archive",
    source_ids: ["page-cleared"],
    payload: {
      action: "page_keep_or_archive",
      page_id: "page-cleared",
      source_count: 1,
    } as RefinementProposalSummary["payload"],
    confidence: 1.0,
    created_at: "2026-07-10T07:12:00Z",
  },
  {
    id: "prop-suggest-entity-tauri",
    action: "suggest_entity",
    source_ids: ["mem-preview-harness", "mem-daemon-port"],
    payload: {
      action: "suggest_entity",
      name_hint: "Tauri",
    } as RefinementProposalSummary["payload"],
    confidence: 0.8,
    created_at: "2026-07-10T10:00:00Z",
  },
];

const reviewCaptures = (): RecentActivityItem[] => [
  {
    kind: "memory",
    id: "mem-capture-shortcuts",
    title: "Prefers keyboard-first review: Enter approves, D dismisses",
    snippet: "Observed while walking the review queue during the redesign session.",
    timestamp_ms: 1_752_000_300_000,
    badge: { kind: "needs_review" },
  },
  {
    kind: "memory",
    id: "mem-capture-worktree",
    title: "Feature work happens in git worktrees, never directly on main",
    snippet: "Stated as a standing rule for all wenlan-app development.",
    timestamp_ms: 1_752_000_400_000,
    badge: { kind: "needs_review" },
  },
];

export const REVIEW_STATE: {
  revisions: PendingRevisionItem[];
  proposals: RefinementProposalSummary[];
  captures: RecentActivityItem[];
} = {
  revisions: [...(REPLACED_REVIEW ? [REPLACED_PAGE_CARD] : []), ...reviewRevisions()],
  proposals: reviewProposals(),
  captures: reviewCaptures(),
};

export function resetReviewFixtures(): void {
  REVIEW_STATE.revisions = [...(REPLACED_REVIEW ? [REPLACED_PAGE_CARD] : []), ...reviewRevisions()];
  REVIEW_STATE.proposals = reviewProposals();
  REVIEW_STATE.captures = reviewCaptures();
}

// Toggled by the preview harness's "Fail queue" button so problem 1's
// error-state UI (load failed / partial load) is reachable without a real
// daemon outage.
export const REVIEW_FAIL = { queue: false };

export const REVIEW_ENTITIES: Record<string, EntityDetail> = {
  "ent-vscode": {
    entity: {
      id: "ent-vscode",
      name: "Visual Studio Code",
      entity_type: "tool",
      domain: "tools",
      source_agent: "claude-code",
      confidence: 0.95,
      confirmed: true,
      created_at: 1_749_000_000,
      updated_at: 1_751_500_000,
      memory_count: 4,
      status: "established",
      established_by: "manual",
    },
    observations: [
      {
        id: "obs-1",
        entity_id: "ent-vscode",
        content: "Primary editor for TypeScript work.",
        source_agent: "claude-code",
        confidence: 0.9,
        confirmed: true,
        created_at: 1_749_100_000,
      },
    ],
    relations: [],
  },
  "ent-vs-code": {
    entity: {
      id: "ent-vs-code",
      name: "VS Code",
      entity_type: "tool",
      domain: "tools",
      source_agent: "codex",
      confidence: 0.8,
      confirmed: false,
      created_at: 1_751_900_000,
      updated_at: 1_751_900_000,

      memory_count: 1,
      status: "detected",
      established_by: null,
    },
    observations: [
      {
        id: "obs-2",
        entity_id: "ent-vs-code",
        content: "Mentioned as the editor used for the wenlan-app repo.",
        source_agent: "codex",
        confidence: 0.8,
        confirmed: false,
        created_at: 1_751_900_000,
      },
    ],
    relations: [],
  },
};

// --- AtlasView / FocusGraph preview fixture ---
// 16 entities spanning the 5 validated palette slots (project/technology/
// organization/person/concept) plus place (folds to neutral), so every slot
// swatch has a rendered proof. gk-remote-office takes no relation below,
// exercising the empty-focus case. The four gk-z* entities form a second
// community (Zettelkasten is its own degree peak — Knowledge Graph ties it
// at 4 but never exceeds it), so the Atlas cartography layer renders two
// hulls, a minor region label, and the amber bridge edge.
const GRAPH_ENTITY_SEED: { id: string; name: string; entity_type: string }[] = [
  { id: "gk-wenlan", name: "Wenlan", entity_type: "project" },
  { id: "gk-desktop", name: "Wenlan Desktop", entity_type: "project" },
  { id: "gk-rust", name: "Rust", entity_type: "technology" },
  { id: "gk-typescript", name: "TypeScript", entity_type: "technology" },
  { id: "gk-tauri", name: "Tauri", entity_type: "technology" },
  { id: "gk-sqlite", name: "SQLite", entity_type: "technology" },
  { id: "gk-anthropic", name: "Anthropic", entity_type: "organization" },
  { id: "gk-github", name: "GitHub", entity_type: "organization" },
  { id: "gk-lucian", name: "Lucian", entity_type: "person" },
  { id: "gk-ada", name: "Ada", entity_type: "person" },
  { id: "gk-knowledge-graph", name: "Knowledge Graph", entity_type: "concept" },
  { id: "gk-remote-office", name: "Remote Office", entity_type: "place" },
  { id: "gk-zettel", name: "Zettelkasten", entity_type: "concept" },
  { id: "gk-znotes", name: "Field Notes", entity_type: "concept" },
  { id: "gk-zobsidian", name: "Obsidian", entity_type: "technology" },
  { id: "gk-zmochi", name: "Mochi", entity_type: "technology" },
];

// [relationId, fromId, verb, toId] — mirrored below onto both endpoints'
// detail.relations (outgoing on the source's list, incoming on the
// target's), the same way the real daemon returns one relation from either
// entity's perspective. 20 tuples, 11 distinct verbs, both directions.
const GRAPH_RELATION_SEED: [string, string, string, string][] = [
  ["gkr-1", "gk-wenlan", "uses", "gk-rust"],
  ["gkr-2", "gk-wenlan", "uses", "gk-typescript"],
  ["gkr-3", "gk-desktop", "uses", "gk-tauri"],
  ["gkr-4", "gk-desktop", "uses", "gk-sqlite"],
  ["gkr-5", "gk-desktop", "depends_on", "gk-wenlan"],
  ["gkr-6", "gk-lucian", "maintains", "gk-wenlan"],
  ["gkr-7", "gk-lucian", "maintains", "gk-desktop"],
  ["gkr-8", "gk-ada", "contributes_to", "gk-desktop"],
  ["gkr-9", "gk-wenlan", "hosted_on", "gk-github"],
  ["gkr-10", "gk-desktop", "hosted_on", "gk-github"],
  ["gkr-11", "gk-lucian", "works_with", "gk-anthropic"],
  ["gkr-12", "gk-wenlan", "implements", "gk-knowledge-graph"],
  ["gkr-13", "gk-desktop", "visualizes", "gk-knowledge-graph"],
  ["gkr-14", "gk-ada", "works_with", "gk-lucian"],
  ["gkr-15", "gk-knowledge-graph", "relates_to", "gk-rust"],
  ["gkr-16", "gk-zettel", "organizes", "gk-znotes"],
  ["gkr-17", "gk-zobsidian", "implements", "gk-zettel"],
  ["gkr-18", "gk-zmochi", "relates_to", "gk-zettel"],
  ["gkr-19", "gk-znotes", "hosted_on", "gk-zobsidian"],
  // The single inter-community edge — the cartography layer's bridge.
  ["gkr-20", "gk-knowledge-graph", "inspired_by", "gk-zettel"],
];

const graphEntitySeedById = new Map(GRAPH_ENTITY_SEED.map((e) => [e.id, e]));

export const GRAPH_ENTITIES: Entity[] = GRAPH_ENTITY_SEED.map((seed, i) => ({
  id: seed.id,
  name: seed.name,
  entity_type: seed.entity_type,
  // Two spaces mirroring the two communities — feeds the Atlas Space selector.
  domain: seed.id.startsWith("gk-z") ? "notes" : "wenlan-dev",
  source_agent: "claude-code",
  confidence: 0.9,
  confirmed: true,
  created_at: 1_752_000_000 + i * 1000,
  updated_at: 1_752_000_000 + i * 1000,
  memory_count: 3,
  status: "established",
  established_by: "auto:memories",
}));

const graphEntityById = new Map(GRAPH_ENTITIES.map((e) => [e.id, e]));

export const GRAPH_DETAILS: Record<string, EntityDetail> = Object.fromEntries(
  GRAPH_ENTITY_SEED.map((seed) => {
    const relations: RelationWithEntity[] = [];
    for (const [id, fromId, verb, toId] of GRAPH_RELATION_SEED) {
      const isSource = fromId === seed.id;
      const isTarget = toId === seed.id;
      if (!isSource && !isTarget) continue;
      const other = graphEntitySeedById.get(isSource ? toId : fromId)!;
      relations.push({
        id,
        relation_type: verb,
        direction: isSource ? "outgoing" : "incoming",
        entity_id: other.id,
        entity_name: other.name,
        entity_type: other.entity_type,
        source_agent: "claude-code",
        created_at: 1_752_000_000,
      });
    }
    return [seed.id, { entity: graphEntityById.get(seed.id)!, observations: [], relations }];
  }),
);

// --- Graph memories preview fixture (served by tooling/preview/mocks/core.ts) ---
// 8 memories tied to GRAPH_ENTITY_SEED ids: five resolve via entity_id, two
// (gm-6, gm-7) resolve only through the title-contains-entity-name fallback
// (entity_id unset), and one (gm-8) matches no entity at all — mirrors a
// stray memory the graph correctly drops rather than rendering as an orphan.
export const GRAPH_MEMORIES: MemoryItem[] = [
  {
    source_id: "gm-1",
    title: "Wenlan runs fully local, no cloud dependency for recall",
    content: "The daemon never sends memory content off-device for core recall.",
    summary: null,
    memory_type: "fact",
    domain: "architecture",
    source_agent: "claude-code",
    confidence: 0.95,
    confirmed: true,
    stability: "confirmed",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_100_000,
    chunk_count: 1,
    entity_id: "gk-wenlan",
  },
  {
    source_id: "gm-2",
    title: "Rust's ownership model prevents data races at compile time",
    content: "No garbage collector; the borrow checker enforces one mutable reference at a time.",
    summary: null,
    memory_type: "fact",
    domain: "engineering",
    source_agent: "claude-code",
    confidence: 0.92,
    confirmed: true,
    stability: "confirmed",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_105_000,
    chunk_count: 1,
    entity_id: "gk-rust",
  },
  {
    source_id: "gm-3",
    title: "Tauri IPC bridge marshals commands over a typed invoke() boundary",
    content: "Frontend calls invoke(cmd, args); Rust commands register via tauri::generate_handler!.",
    summary: null,
    memory_type: "fact",
    domain: "engineering",
    source_agent: "codex",
    confidence: 0.8,
    confirmed: false,
    stability: "learned",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_110_000,
    chunk_count: 1,
    entity_id: "gk-tauri",
  },
  {
    source_id: "gm-4",
    title: "Lucian prefers Zed for Rust work, VS Code for everything else",
    content: "Switched to Zed mid-2026 for the faster LSP experience on large Rust crates.",
    summary: null,
    memory_type: "preference",
    domain: null,
    source_agent: "claude-code",
    confidence: 0.9,
    confirmed: true,
    stability: "confirmed",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_115_000,
    chunk_count: 1,
    entity_id: "gk-lucian",
    is_recap: true,
  },
  {
    source_id: "gm-5",
    title: "Anthropic model routing prefers pinned sources over auto fallback",
    content: "A pinned_unavailable result means the pin isn't configured yet and the chain fell back.",
    summary: null,
    memory_type: "fact",
    domain: "engineering",
    source_agent: "claude-code",
    confidence: 0.7,
    confirmed: false,
    stability: "new",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_120_000,
    chunk_count: 1,
    entity_id: "gk-anthropic",
  },
  {
    source_id: "gm-6",
    title: "GitHub Actions flakiness traced to a shared runner cache",
    content: "Intermittent CI failures cleared up after pinning the cache key to the lockfile hash.",
    summary: null,
    memory_type: "gotcha",
    domain: "engineering",
    source_agent: "codex",
    confidence: 0.75,
    confirmed: false,
    stability: "new",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_125_000,
    chunk_count: 1,
    // No entity_id — resolves via the title→entity-name fallback (GitHub).
  },
  {
    source_id: "gm-7",
    title: "SQLite vacuum reclaims space but blocks writers for its duration",
    content: "Run VACUUM during low-traffic windows; it rewrites the whole file.",
    summary: null,
    memory_type: "fact",
    domain: "engineering",
    source_agent: "claude-code",
    confidence: 0.88,
    confirmed: true,
    stability: "confirmed",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_130_000,
    chunk_count: 1,
    // No entity_id — resolves via the title→entity-name fallback (SQLite).
  },
  {
    source_id: "gm-8",
    title: "Stray note with no matching graph entity",
    content: "Never linked to any knowledge-graph entity — exercises the drop-if-unlinked path.",
    summary: null,
    memory_type: "fact",
    domain: null,
    source_agent: "claude-code",
    confidence: 0.5,
    confirmed: false,
    stability: "new",
    pinned: false,
    supersedes: null,
    last_modified: 1_752_135_000,
    chunk_count: 1,
  },
];

// 3 fixture pages: (1) anchored to gk-wenlan via entity_id, citing 2 memories;
// (2) anchored to gk-remote-office — the entity that otherwise has zero
// relations, so this page gives it its first graph link; (3) no anchor
// entity at all, citing only gm-1, so it appears only when both the Pages
// and Memories toggles are on (needs gm-1's node to exist to link to).
export const GRAPH_PAGES: Page[] = [
  {
    id: "page-wenlan-overview",
    title: "Wenlan Project Overview",
    summary: null,
    content: "# Wenlan\n\nLocal-first personal memory layer: daemon, desktop shell, and knowledge graph.",
    entity_id: "gk-wenlan",
    domain: "architecture",
    source_memory_ids: ["gm-1", "gm-2"],
    version: 1,
    status: "active",
    created_at: "2026-07-10T09:00:00+00:00",
    last_compiled: "2026-07-12T10:00:00+00:00",
    last_modified: "2026-07-12T10:00:00+00:00",
  },
  {
    id: "page-remote-office",
    title: "Remote Office Setup",
    summary: null,
    content: "# Remote Office\n\nNotes on the remote-office arrangement.",
    entity_id: "gk-remote-office",
    domain: null,
    source_memory_ids: [],
    version: 1,
    status: "active",
    created_at: "2026-07-11T09:00:00+00:00",
    last_compiled: "2026-07-11T09:00:00+00:00",
    last_modified: "2026-07-11T09:00:00+00:00",
  },
  {
    id: "page-distillation-pipeline",
    title: "Distillation Pipeline Overview",
    summary: null,
    content: "# Distillation Pipeline\n\nHow memories get synthesized into pages.",
    entity_id: null,
    domain: null,
    source_memory_ids: ["gm-1"],
    version: 1,
    status: "active",
    created_at: "2026-07-09T09:00:00+00:00",
    last_compiled: "2026-07-13T09:00:00+00:00",
    last_modified: "2026-07-13T09:00:00+00:00",
  },
];

export const REVIEW_DISTILL: DistillReviewResponse = {
  pages_created: 0,
  scoped: false,
  created_ids: [],
  pending: [
    {
      source_ids: ["mem-pkg", "mem-daemon-port"],
      contents: [
        "Lucian prefers npm for JavaScript package management across projects.",
        "The wenlan daemon listens on port 7878 and the dev server runs on 1420.",
      ],
      entity_id: "ent-tooling",
      entity_name: "Project tooling",
      space: "Engineering",
      estimated_tokens: 160,
      existing_page_id: "page-cited",
      existing_page_title: "Wenlan Daemon Architecture",
      new_memory_count: 2,
    },
  ],
  stale_pages: [
    {
      page_id: "page-cited",
      title: "Wenlan Daemon Architecture",
      summary: "Source memories changed after the page compiled.",
      source_memory_ids: ["mem-1", "mem-2"],
      sources_updated_count: 2,
      stale_reason: "source_updated",
      user_edited: false,
    },
  ],
  stale_truncated: false,
  orphan_topics: [{ label: "Preview harness", count: 3 }],
};

export const REVISIONS: ListPageRevisionsResponse = {
  page_id: "page-cited",
  current_version: 3,
  user_edited: false,
  stale_reason: null,
  entries: [
    {
      version: 3,
      at: 1_751_480_000,
      edited_by: "distiller",
      delta_summary: "Re-distilled after 2 new source memories",
      incoming_source_ids: ["mem-2"],
      citations_summary: "Citations: 6 (1 unverified)",
    },
    {
      version: 2,
      at: 1_750_400_000,
      edited_by: "user",
      delta_summary: "Manual edit of the storage section",
      incoming_source_ids: null,
      citations_summary: null,
    },
    {
      version: 1,
      at: 1_750_000_000,
      edited_by: "distiller",
      delta_summary: "Initial distillation from 2 memories",
      incoming_source_ids: ["mem-1", "mem-2"],
      citations_summary: "Citations: 4",
    },
  ],
};

// --- ReviewHistory preview: RecentRevisionsSection (list_recent_changes) ---

export const RECENT_CHANGES: PageChange[] = [
  {
    page_id: "page-threads-antipatterns",
    title: "Threads Content Anti-Patterns",
    change_kind: "merged",
    changed_at_ms: 1_752_142_800_000,
  },
  {
    page_id: "page-cited",
    title: "Wenlan Daemon Architecture",
    change_kind: "revised",
    changed_at_ms: 1_752_087_300_000,
  },
  {
    page_id: "page-threads-ranking",
    title: "Threads Ranking Signals",
    change_kind: "created",
    changed_at_ms: 1_752_019_800_000,
  },
  {
    page_id: "page-plain",
    title: "Memory Distillation",
    change_kind: "revised",
    changed_at_ms: 1_751_949_600_000,
  },
  {
    page_id: "page-mismatch",
    title: "Mismatched Citations",
    change_kind: "created",
    changed_at_ms: 1_751_800_200_000,
  },
];

// --- ReviewHistory preview: MemoryRevisionChain (get_memory_revisions) ---
// Keyed by the pending-revision items' target_source_id (reviewRevisions()
// above). "mem-pkg" gets a full 2-entry chain with a protected_revision
// entry; the others get the realistic default (shallow, nothing to show).

export const MEMORY_REVISIONS: Record<string, ListMemoryRevisionsResponse> = {
  "mem-pkg": {
    current_source_id: "mem-pkg",
    chain_depth: 3,
    entries: [
      {
        source_id: "mem-pkg-v1",
        depth: 1,
        title: "Standardize new repos on npm",
        content_preview:
          "New repos should default to npm; older repos already on yarn stay as-is until a deliberate migration.",
        last_modified: 1_750_400_000,
        source_agent: "claude-code",
        supersede_mode: null,
        delta_summary: "Narrowed from a blanket npm preference to new-repos-only",
      },
      {
        source_id: "mem-pkg-v0",
        depth: 2,
        title: "Package manager: leaning npm",
        content_preview:
          "Leaning toward npm since it ships with Node by default; still evaluating pnpm for monorepo speed.",
        last_modified: 1_749_150_000,
        source_agent: "codex",
        supersede_mode: "protected_revision",
        delta_summary: "Early exploratory note, protected before the npm preference firmed up",
      },
    ],
  },
  "mem-daemon-port": { current_source_id: "mem-daemon-port", chain_depth: 1, entries: [] },
  "mem-review-flow": { current_source_id: "mem-review-flow", chain_depth: 1, entries: [] },
};

// Connected sources for settings → Sources. The live page keeps this list
// empty on purpose (registered sources are app-local Tauri state a browser
// can't read), so without fixture rows the row/kebab/error-callout states
// could never be pixel-reviewed. last_sync is relative to load time so the
// "Last synced …ago" meta line stays plausible whenever the preview runs.
const nowSec = Math.floor(Date.now() / 1000);
export const REGISTERED_SOURCES: RegisteredSource[] = [
  {
    id: "fixture-src-vault",
    source_type: "obsidian",
    path: "/Users/lucian/Notes",
    status: "Active",
    last_sync: nowSec - 40 * 60,
    file_count: 214,
    memory_count: 187,
  },
  {
    id: "fixture-src-research",
    source_type: "directory",
    path: "/Users/lucian/Library/CloudStorage/GoogleDrive/research",
    status: "Active",
    last_sync: nowSec - 26 * 3600,
    file_count: 38,
    memory_count: 41,
    last_sync_errors: 3,
    last_sync_error_detail: "google_drive_offline",
  },
  {
    id: "fixture-src-clippings",
    source_type: "directory",
    path: "/Users/lucian/Archive/clippings",
    status: "Paused",
    last_sync: null,
    file_count: 0,
    memory_count: 0,
  },
];

// --- Source conversations (get_page_sessions / get_session_detail) ---
// "page-cited" shows one conversation that wrote it and one it only cites;
// the writer's card has a transcript, the other's was pruned by its tool.

const SESSION_WROTE = {
  id: "ses_preview_wrote",
  tool: "claude-code",
  external_id: "00893aaf-19fa-41d2-8238-13269b9b3ca0",
  title: "Tighten the daemon architecture note",
  repo_root: "/work/wenlan",
  repo_branch: "main",
  repo_commit: "be0283ac71013796e7674387f78b45b82b01d54e",
  transcript_path: "/home/u/.claude/projects/wenlan/00893aaf.jsonl",
  space: "wenlan",
  first_write_at: 1_760_950_320,
  last_write_at: 1_760_953_200,
};
const SESSION_CITED = {
  id: "ses_preview_cited",
  tool: "codex",
  external_id: "019a-thread",
  transcript_path: "/home/u/.codex/sessions/019a.jsonl",
  space: "wenlan",
  first_write_at: 1_760_800_000,
  last_write_at: 1_760_800_900,
};

export const PAGE_SESSIONS: Record<string, PageSessionEntry[]> = {
  "page-cited": [
    { session: SESSION_WROTE, via: "wrote" },
    { session: SESSION_CITED, via: "source" },
  ],
};

export const SESSION_DETAILS: Record<string, SessionDetail> = {
  [SESSION_WROTE.id]: {
    session: SESSION_WROTE,
    memories: [
      { source_id: "mem-1", title: "The daemon owns the only database writer", created_at: 1_760_951_000 },
    ],
    pages: [{ id: "page-cited", title: "Wenlan Daemon Architecture", version: 2, edited_at: 1_760_952_000 }],
    handoffs: [
      { space: "wenlan", brief_version: 7, summary: "Moved the writer into the daemon. Next: document the queue.", created_at: 1_760_953_000 },
    ],
    transcript_available: true,
  },
  [SESSION_CITED.id]: {
    session: SESSION_CITED,
    memories: [{ source_id: "mem-2", title: "Queue replay is idempotent", created_at: 1_760_800_500 }],
    pages: [],
    handoffs: [],
    transcript_available: false,
  },
};

// Library fixture for ?mode=sources: documents an agent saved from other apps
// (source "webpage", source_id = the permanent link) beside a local file.
const savedSource = (title: string, link: string, modified: number) => ({
  source: "webpage",
  source_id: link,
  title,
  url: link,
  chunk_count: 3,
  last_modified: modified,
});
export const SOURCE_LIBRARY_FILES = [
  savedSource("Invoice from Acme, revised", "https://mail.google.com/mail/u/0/#inbox/FMfcgzQVxkLpRt", 1_783_000_000),
  savedSource("Q4 roadmap", "https://www.notion.so/team/Q4-roadmap-1a2b3c", 1_783_100_000),
  savedSource("Launch checklist thread", "https://acme.slack.com/archives/C024/p1712345678", 1_783_200_000),
  savedSource("Budget 2027", "https://docs.google.com/spreadsheets/d/1AbCdEf/edit", 1_783_250_000),
  savedSource("Bug: import stalls on large vaults", "https://github.com/wenlan-app/wenlan/issues/412", 1_783_300_000),
  savedSource("Local-first software", "https://example.com/blog/local-first", 1_783_400_000),
  {
    source: "file",
    source_id: "/Users/lucian/Research/reading-notes.md",
    title: "Reading notes",
    url: null,
    chunk_count: 4,
    last_modified: 1_783_500_000,
  },
];

// ── The big map with things being worked on (UX-CHAT-5) ────────────────────
// `/tooling/preview/?mode=atlas&things=1`: a small fixed map of twenty topics and
// three pages, and three things whose nights wrote points onto it. Two of
// "Big map growth loop"'s points and one of "Release notes"' link to topics,
// so those frames sit beside what they are about; "Reading list" links to
// nothing and sits beside the map. Fictional throughout.
const THING_MAP_AT = 1_783_700_000;
const THING_MAP_TOPICS = ["Wenlan", "SQLite", "Tauri", "React", "Rust", "Sigma", "Graph", "Search", "Embeddings", "Daemon", "MCP", "CLI", "Pages", "Spaces", "Brief", "Atlas", "Release", "Vite", "Playwright", "Docs"];
export const THING_MAP_GRAPH: KnowledgeGraph = {
  entities: THING_MAP_TOPICS.map((name, i) => ({
    id: `tm-e${i}`,
    name,
    entity_type: ["project", "technology", "concept", "organization"][i % 4]!,
    domain: null,
    space: "wenlan",
    source_agent: null,
    confidence: null,
    confirmed: true,
    created_at: THING_MAP_AT,
    updated_at: THING_MAP_AT,
    memory_count: 0,
    status: "detected",
    established_by: null,
  })) as unknown as KnowledgeGraph["entities"],
  relations: [
    ...THING_MAP_TOPICS.slice(1).map((_, k) => {
      const i = k + 1;
      return { id: `tm-r${i}`, from_entity: `tm-e${i % 5 === 0 ? 0 : i - 1}`, to_entity: `tm-e${i}`, relation_type: "uses", source_agent: null, created_at: THING_MAP_AT };
    }),
    { id: "tm-rx1", from_entity: "tm-e0", to_entity: "tm-e7", relation_type: "uses", source_agent: null, created_at: THING_MAP_AT },
    { id: "tm-rx2", from_entity: "tm-e3", to_entity: "tm-e12", relation_type: "uses", source_agent: null, created_at: THING_MAP_AT },
  ] as unknown as KnowledgeGraph["relations"],
  memories: [],
  memory_links: [
    { memory_id: "tm-n-site-2", entity_id: "tm-e15" },
    { memory_id: "tm-n-site-4", entity_id: "tm-e15" },
    { memory_id: "tm-n-rel-2", entity_id: "tm-e16" },
  ],
  pages: ["Release checklist", "Map design", "Search tuning"].map((title, i) => ({
    id: `tm-p${i}`, title, space: "wenlan", creation_kind: "distilled", entity_id: null, last_modified: "2026-07-01T12:00:00Z",
  })) as unknown as KnowledgeGraph["pages"],
  page_links: [
    { from: { kind: "page", id: "tm-p0" }, to: { kind: "entity", id: "tm-e16" }, link_type: "about" },
    { from: { kind: "page", id: "tm-p1" }, to: { kind: "entity", id: "tm-e15" }, link_type: "about" },
    { from: { kind: "page", id: "tm-p2" }, to: { kind: "entity", id: "tm-e7" }, link_type: "about" },
  ] as unknown as KnowledgeGraph["page_links"],
};
const nightPoint = (memory_id: string, title: string, hoursAgo: number, decided = true) => ({
  memory_id, title, decided, created_at: THING_MAP_AT - hoursAgo * 3600,
});
export const THING_MAP_POINTS: ThingNightPoints[] = [
  {
    thing_id: "tm-site",
    title: "Big map growth loop",
    spaces: ["wenlan"],
    points: [
      nightPoint("tm-n-site-1", "Things are drawn as dashed frames round their points, never as one more node competing with the entities", 48),
      nightPoint("tm-n-site-2", "夜裡寫下的點按 id 雜湊排在事情的中心附近，所以每次打開地圖位置都一樣，不會跳動；拖動過的點記在本機，下次打開還在同一個地方", 48, false),
      nightPoint("tm-n-site-3", "A small moon marks each point a night wrote, so the owner can tell it from what they saved themselves", 24),
      nightPoint("tm-n-site-4", "Positions are kept per space and per viewer; a point dragged once stays where it was put across restarts", 24),
      nightPoint("tm-n-site-5", "新的一晚加了點，框只會往外長一點，原本的點不會移動，標題也留在原來的位置", 1, false),
    ],
  },
  {
    thing_id: "tm-rel",
    title: "Release notes for 0.21",
    spaces: ["wenlan"],
    points: [
      nightPoint("tm-n-rel-1", "The changelog groups entries by feature rather than by pull request, so the release reads like a story", 2),
      nightPoint("tm-n-rel-2", "Ship only after the merge queue has drained and the release PR is the last thing queued, alone", 1, false),
      nightPoint("tm-n-rel-3", "發布說明要附上新地圖的截圖，淺色和深色各一張，寬度 1280，放在每一段功能說明的下面，並且在說明裡寫清楚這張圖是在哪個縮放層級拍的", 0.2),
    ],
  },
  {
    thing_id: "tm-read",
    title: "Reading list",
    spaces: ["wenlan"],
    points: [
      nightPoint("tm-n-read-1", "Read one book a month, and write a short note on each chapter the same evening while it is still fresh", 2),
      nightPoint("tm-n-read-2", "先讀哪一層書架還沒決定：工作相關的放前面，還是先把去年買了沒讀的那幾本讀完", 1, false),
    ],
  },
];

/** Preview only: what the daemon would pick for each memory (UX-WHO-6). */
const SAID_AT = Math.floor(Date.now() / 1000) - 3 * 3600;
export const SAID_CONVERSATION = {
  session_id: "ses_said_release",
  tool: "claude-code",
  title: "0.21 怎麼發",
  first_index: 0,
  lines: [
    { speaker: "you" as const, text: "0.21 要分幾次發？Zotero PDF 那幾個 PR 還沒好。", at: SAID_AT },
    { speaker: "ai" as const, text: "分開發比較穩；一次發比較簡單，但要等 Codex 那幾個 PR 進來。", at: SAID_AT + 20 },
    { speaker: "you" as const, text: "那就一次發 0.21，等 Zotero 那幾個 PR 進來。", at: SAID_AT + 95 },
    { speaker: "ai" as const, text: "好，0.21 一次發。我先把首頁修好，Zotero 的 PR 合了再開版本 PR。", at: SAID_AT + 110 },
    { speaker: "you" as const, text: "首頁那個修好就裝到我 Mac 上。", at: SAID_AT + 600 },
  ],
};
export const MEMORY_SAID: Record<string, unknown> = {
  mem_said_release: {
    session_id: SAID_CONVERSATION.session_id,
    tool: SAID_CONVERSATION.tool,
    title: SAID_CONVERSATION.title,
    lines: [2, 3].map((index) => ({
      index,
      line: SAID_CONVERSATION.lines[index],
      before: SAID_CONVERSATION.lines[index - 1],
      after: SAID_CONVERSATION.lines[index + 1],
    })),
  },
  // A point on a thing's page (`?mode=home`, the first thing).
  mem_home_c: {
    session_id: SAID_CONVERSATION.session_id,
    tool: SAID_CONVERSATION.tool,
    title: "Home layout",
    lines: [
      { index: 6, line: { speaker: "you", text: "卡片要完整，不要左右滑，放不下就換行。", at: SAID_AT - 7200 } },
      { index: 7, line: { speaker: "ai", text: "好：卡片一張張完整顯示，不再橫向捲動。", at: SAID_AT - 7180 } },
    ],
  },
  // The conversation is there, but no line says this.
  mem_said_home: {
    session_id: SAID_CONVERSATION.session_id,
    tool: SAID_CONVERSATION.tool,
    title: SAID_CONVERSATION.title,
    lines: [],
  },
};
