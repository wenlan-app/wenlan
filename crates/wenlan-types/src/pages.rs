// SPDX-License-Identifier: Apache-2.0
//! Wire types for compiled knowledge pages.

use serde::{Deserialize, Serialize};

pub const PAGE_PENDING_REBUILD_MESSAGE: &str = "evidence updated, prose rebuild pending";

/// Error-code prefix for an Accept or Dismiss of a page revision card that a
/// newer proposal for the same page replaced. Nothing is applied; the newer
/// card is the one to review. The error text is
/// `page_revision_replaced: <plain-language reason>`.
pub const PAGE_REVISION_REPLACED: &str = "page_revision_replaced";

/// The section of a page a search matched best (a `page_chunks` row).
///
/// `byte_start..byte_end` index the page's `content` at `page_version`; a
/// reader compares `page_version` with the page's own `version` to tell the
/// pointer is stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSectionHit {
    /// `page_chunks.chunk_index`.
    pub index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    pub byte_start: u64,
    pub byte_end: u64,
    pub page_version: i64,
}

/// A compiled knowledge page — structured, cross-referenced, backed by source memories.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub summary: Option<String>,
    pub content: String,
    pub entity_id: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    /// Kept for dual-write transition; prefer concept_sources join table for new reads.
    pub source_memory_ids: Vec<String>,
    pub version: i64,
    pub status: String,
    pub created_at: String,
    pub last_compiled: String,
    pub last_modified: String,
    /// How many source memories were updated since last distillation.
    pub sources_updated_count: i64,
    /// Why this page is stale: "source_updated" | "source_conflict" | None.
    pub stale_reason: Option<String>,
    /// Human-facing compile state for stale pages whose evidence has already
    /// changed but whose prose is waiting for the next compile lane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_rebuild: Option<String>,
    /// Why the last automatic re-synthesis of this stale page was discarded
    /// without a write (today: the fail-closed citation verification gate),
    /// e.g. "citation verification failed (8 verified, 13 unverified, 0
    /// stripped)". `None` on every page whose last refresh landed; cleared by
    /// every successful canonical page write and whenever a source change
    /// re-marks the page stale, so it never describes a page that has since
    /// compiled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_blocked_reason: Option<String>,
    /// Review lock: when true, every machine write (agent refresh or
    /// pipeline) stages a revision card instead of landing, regardless of
    /// `expected_version`. Human edits are never gated by it. Set and cleared
    /// by `PUT /api/pages/{id}/review-required`; absent from the wire while
    /// false so unlocked pages serialize byte for byte as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub review_required: bool,
    /// True if a human has edited this page's content directly.
    pub user_edited: bool,
    /// Relevance score from search (0.0-1.0). Only populated by `search_pages`;
    /// zero for persisted/non-search contexts.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub relevance_score: f32,
    /// The section of this page a search matched best. Only set by page
    /// search, and only when a section matched closer than the page as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_section: Option<PageSectionHit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_edited_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_edited_at: Option<i64>,
    /// When the person last edited the page (their own save, a vault edit, a
    /// restore, an accepted sentence, an undo), unix seconds, from the
    /// changelog's recent entries. `None` when no recent edit is theirs, so
    /// "Recently edited" can leave out pages only the AI touched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_edited_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delta_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    /// Scope axis (P3). Distinct from `space` (category column). Set at creation
    /// time from `CreateConceptRequest.workspace` or the `X-Origin-Space` header.
    /// NULL = no workspace constraint. Enforced only by the scoped-recall page gate
    /// on the cross-rerank search path; direct page lookups (search_pages MCP tool,
    /// exports) do not filter by workspace.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Routing metadata: which mechanism created this page.
    /// One of: "distilled" | "authored" | "research" | "imported" | "source"
    /// | "entity" (the dual-write shadow page behind an entity; `kind` never
    /// serializes, so this is the wire-visible shadow marker).
    /// NOT a trust signal (see `review_status` for that).
    #[serde(default = "default_creation_kind")]
    pub creation_kind: String,
    /// Trust boundary: whether this page has been confirmed as accurate.
    /// One of: "unconfirmed" | "confirmed".
    /// Every newly-created page is born "unconfirmed" regardless of
    /// `creation_kind` (spec 3.1/5.2). `default_review_status()` below is a
    /// wire/deserialization fallback for rows predating this column (backfilled
    /// "confirmed" by migration 62), not the birth value for new pages.
    #[serde(default = "default_review_status")]
    pub review_status: String,
    /// Per-occurrence [N] citation records for this page's body (spec §3).
    /// Empty for pages never citation-distilled or citation-backfilled.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citations: Vec<PageCitation>,
    /// Unified page-kind discriminator (migration 89). One of:
    /// "entity" | "concept" | "source" | "overview" | "authored".
    /// `kind = "entity"` marks the M3 dual-write shadow pages that mirror
    /// `entities` rows. Q1 contract: they are browse/search-visible through the
    /// explicit `_browse` read surfaces (page list, search, recent,
    /// recent-changes, get-by-id and its sub-resources), but stay excluded from
    /// retrieval/context, export, and every page mutation (archive/delete/update
    /// fence on a `kind='entity'` id); the entity API is the only writer.
    ///
    /// `skip_serializing` freezes the wire shape (spec M3 D4): `kind` is an
    /// internal discriminator the daemon uses for the visibility fence, but it
    /// is deliberately absent from every serialized `Page` so the app-visible
    /// contract is byte-identical to pre-M3. `default = "default_page_kind"`
    /// stays so inbound JSON (which never carries `kind`) still deserializes.
    #[serde(default = "default_page_kind", skip_serializing)]
    pub kind: String,
    /// Both M5 truth axes, present only on an entry a truth adapter reduced.
    ///
    /// `None` everywhere else, so the wire stays byte-identical for every reader
    /// that did not ask for it. It is populated exclusively by the
    /// `CollectionEntries` reduction, whose whole precondition is that an entry
    /// carries its state: a provisional page listed without both axes is the
    /// unearned trust the M5 rung exists to prevent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truth: Option<PageTruth>,
}

/// The two M5 truth axes for one page.
///
/// Independent by construction: neither is inferred from the other, and neither
/// is `review_status` — that is the distillation-faithfulness gate, machine
/// despite the name. A page can be machine-supported and unreviewed, or
/// human-reviewed and unsupported, and both facts have to reach the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageTruth {
    /// The claim-entailment axis: are this page's claims entailed by its
    /// evidence? Absence of a support record is not evidence of support.
    pub supported: bool,
    /// The same axis in three states, so a page nobody has judged is not
    /// shown as one that failed. `supported` stays for older readers; it is
    /// true exactly when this is `Supported`. Defaulted for older daemons.
    #[serde(default)]
    pub support: PageSupport,
    /// The human axis, bound to a page version + digest.
    pub human_reviewed: bool,
}

/// Whether a page's claims have been checked against its evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageSupport {
    /// Checked, and the cited evidence backs the prose.
    Supported,
    /// Checked, and it does not.
    Unsupported,
    /// Never checked. Not a verdict.
    #[default]
    Unevaluated,
    /// A value from a newer daemon.
    #[serde(other)]
    Unknown,
}

impl Page {
    /// Project a scoped tool reply, never a stored page. A move can leave
    /// original IDs and detached citations on the page even when its new
    /// Space can no longer read them. A replacement is not the original.
    pub fn retain_readable_source_refs(
        &mut self,
        sources: &[crate::PageSourceWithMemory],
        detached_memory_ids: &[String],
    ) {
        let readable: std::collections::HashSet<_> = sources
            .iter()
            .filter(|row| row.source.page_id == self.id && row.memory.is_some())
            .map(|row| row.source.memory_source_id.as_str())
            .collect();
        self.source_memory_ids
            .retain(|id| readable.contains(id.as_str()));
        // Occurrences and markers index the original prose. Never renumber them.
        self.citations.retain(|citation| {
            readable.contains(citation.locator.as_str())
                || (citation.historical
                    && citation.source_kind == "memory"
                    && detached_memory_ids.contains(&citation.locator))
        });
        // The opaque history can contain incoming_source_ids from older
        // versions, including sources that are no longer linked at all.
        self.changelog = None;
    }
}

fn default_creation_kind() -> String {
    "distilled".to_string()
}

fn default_page_kind() -> String {
    "concept".to_string()
}

fn default_review_status() -> String {
    "confirmed".to_string()
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

pub fn pending_rebuild_for_stale_reason(stale_reason: Option<&str>) -> Option<String> {
    match stale_reason {
        Some("source_updated") => Some(PAGE_PENDING_REBUILD_MESSAGE.to_string()),
        _ => None,
    }
}

/// Typed provenance link for a page (P2 successor to `PageSource`).
/// Backed by the `page_evidence` SQL table (migration 60).
/// Additive — `PageSource` / `page_sources` are NOT removed.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageEvidence {
    pub page_id: String,
    pub source_kind: String, // memory | external_url | external_file | authored
    pub locator: Option<String>,
    pub title: Option<String>,
    pub linked_at: i64,
    pub link_reason: Option<String>,
}

/// Immutable original PDF location. Location alone makes no support claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfCitationTarget {
    pub attachment_key: String,
    pub pdf_digest: String,
    pub page: u32,
    pub quote: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfCitationInput {
    pub occurrence: u32,
    #[serde(flatten)]
    pub target: PdfCitationTarget,
}

/// One [N] marker occurrence in a page body, in body order (per-occurrence,
/// NOT per marker number: the same [1] reused in two sentences gets two
/// records with independent statuses). Renderer join rule: the k-th [N]
/// instance scanning the body left-to-right joins the record with
/// occurrence == k.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageCitation {
    pub occurrence: u32,
    pub marker: u32,
    pub source_kind: String,
    pub locator: String,
    /// Claim-vs-this-source-alone content-token overlap (0..=1) at the
    /// recorded `scope` granularity, audit only.
    pub score: f64,
    /// "verified": a model read the source and found the words that back the
    /// sentence. "unverified": it did not, or the sentence does not even share
    /// its source's words. "unevaluated": not read yet; it must not be
    /// presented as either. Shared words alone never store "verified": see
    /// `words`.
    pub status: String,
    /// Granularity that decided the status: "sentence" (the marker's own
    /// sentence cleared the floor) or "paragraph" (sentence failed; the
    /// enclosing paragraph cleared it — small on-device models cite at
    /// paragraph ends, so elaboration sentences would otherwise badge true
    /// claims). The recorded scope keeps the weaker guarantee visible to
    /// renderers. Unverified records carry "paragraph" (both tiers tried).
    #[serde(default = "default_citation_scope")]
    pub scope: String,
    /// The version of the cited source this citation was made against
    /// (`locator@cited_version`). `None` on citations stored before versions
    /// were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited_version: Option<i64>,
    /// Digest of the cited source's text at `cited_version`. A newer source
    /// version with the same digest still supports the citation, so only a
    /// changed text makes it stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited_digest: Option<String>,
    /// The model and prompt behind `status`; `None` until one read the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_by: Option<String>,
    /// Whether the sentence shares enough words with its source. Wenlan writes
    /// a page only when most do, but a sentence can share every word with its
    /// source and still say the opposite, so nobody is shown this as a check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<bool>,
    /// A one-sentence recheck against the source's current version found no
    /// support for a citation that had support at the version it cited.
    #[serde(default, skip_serializing_if = "is_false")]
    pub disproven: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_target: Option<PdfCitationTarget>,
    /// A detached/withdrawn reference retained for traceability, never a
    /// current selected input or an active cites-edge producer.
    #[serde(default, skip_serializing_if = "is_false")]
    pub historical: bool,
}

impl PageCitation {
    /// Whether the sentence shares enough words with its source. A record
    /// stored before `words` was kept says so in its `status`.
    pub fn shares_words(&self) -> bool {
        self.words.unwrap_or(self.status == "verified")
    }
}

fn default_citation_scope() -> String {
    "sentence".to_string()
}

#[cfg(test)]
mod citation_tests {
    use super::*;

    #[test]
    fn old_page_json_deserializes_with_empty_citations() {
        let json = r#"{"id":"p1","title":"T","content":"body","source_memory_ids":[],
            "version":1,"status":"active","created_at":"x","last_compiled":"x",
            "last_modified":"x","sources_updated_count":0,"user_edited":false}"#;
        let p: Page = serde_json::from_str(json).unwrap();
        assert!(p.citations.is_empty());
    }

    #[test]
    fn citation_roundtrip() {
        let c = PageCitation {
            occurrence: 2,
            marker: 1,
            source_kind: "memory".into(),
            locator: "mem_a".into(),
            score: 0.31,
            status: "unverified".into(),
            scope: "paragraph".into(),
            cited_version: Some(4),
            cited_digest: Some("d".into()),
            disproven: false,
            checked_by: None,
            words: None,
            historical: false,
            pdf_target: None,
        };
        let s = serde_json::to_string(&vec![c]).unwrap();
        assert!(!s.contains("disproven"), "a false flag stays off the wire");
        let back: Vec<PageCitation> = serde_json::from_str(&s).unwrap();
        assert_eq!(back[0].occurrence, 2);
        assert_eq!(back[0].status, "unverified");
        assert_eq!(back[0].scope, "paragraph");
        // pre-scope records (old rows) default to "sentence"
        let legacy: PageCitation = serde_json::from_str(
            r#"{"occurrence":1,"marker":1,"source_kind":"memory","locator":"m","score":1.0,"status":"verified"}"#,
        )
        .unwrap();
        assert_eq!(legacy.scope, "sentence");
        assert_eq!(
            legacy.cited_version, None,
            "pre-version citations read as unversioned"
        );
        assert_eq!(back[0].cited_version, Some(4));
    }

    /// `refresh_blocked_reason` is additive: absent from the serialized wire
    /// when unset (byte-identical to the pre-column contract), tolerated as
    /// missing on inbound JSON from older daemons, round-tripped when set.
    #[test]
    fn refresh_blocked_reason_absent_when_none_roundtrips_when_some() {
        let mut page: Page = serde_json::from_str(
            r#"{"id":"p1","title":"T","content":"body","source_memory_ids":[],
                "version":1,"status":"active","created_at":"x","last_compiled":"x",
                "last_modified":"x","sources_updated_count":0,"user_edited":false}"#,
        )
        .unwrap();
        assert_eq!(page.refresh_blocked_reason, None);
        let value: serde_json::Value = serde_json::to_value(&page).unwrap();
        assert!(
            value.get("refresh_blocked_reason").is_none(),
            "unset refresh_blocked_reason must not appear on the wire; got {value}"
        );

        page.refresh_blocked_reason =
            Some("citation verification failed (0 verified, 3 unverified, 0 stripped)".into());
        let s = serde_json::to_string(&page).unwrap();
        let back: Page = serde_json::from_str(&s).unwrap();
        assert_eq!(
            back.refresh_blocked_reason.as_deref(),
            Some("citation verification failed (0 verified, 3 unverified, 0 stripped)")
        );
    }

    /// Wire freeze (spec M3 D4): the `kind` discriminator must never appear in a
    /// serialized `Page`, so the app-visible contract stays byte-identical to
    /// pre-M3. A shadow page (`kind = "entity"`) is fenced from readers, but even
    /// a normal page must not leak the field.
    #[test]
    fn kind_is_never_serialized_onto_the_wire() {
        let mut page: Page = serde_json::from_str(
            r#"{"id":"p1","title":"T","content":"body","source_memory_ids":[],
                "version":1,"status":"active","created_at":"x","last_compiled":"x",
                "last_modified":"x","sources_updated_count":0,"user_edited":false}"#,
        )
        .unwrap();
        // Deserialization still fills `kind` from its default when absent.
        assert_eq!(page.kind, "concept");
        page.kind = "entity".to_string();

        let value: serde_json::Value = serde_json::to_value(&page).unwrap();
        assert!(
            value.get("kind").is_none(),
            "serialized Page must not carry a `kind` key (wire freeze D4); got {value}"
        );
    }
}
