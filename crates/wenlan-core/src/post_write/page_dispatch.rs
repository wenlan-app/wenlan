use super::{
    page_create::{
        attach_page_sources_checked, create_page_impl, replace_source_page_impl,
        write_document_source_page_impl, CreatePageInput,
    },
    page_update::update_page_impl,
    WriteResult,
};
use crate::{
    db::{BasisWrite, MemoryDB},
    error::WenlanError,
};
use std::path::Path;
use wenlan_types::requests::{CreateConceptRequest, UpdatePageRequest};

pub enum PageWrite<'a> {
    Attach {
        page_id: &'a str,
        source_memory_ids: &'a [String],
        link_reason: &'a str,
        agent: &'a str,
    },
    Create {
        page_id: Option<&'a str>,
        req: CreateConceptRequest,
        agent: &'a str,
        knowledge_path: Option<&'a Path>,
        page_min_cluster_size: usize,
        page_match_threshold: f64,
        citations_json: Option<String>,
        /// R7: the notes the new page relies on, `(basis_page_id,
        /// read_version)`, recorded in the create transaction (a refused mark
        /// creates nothing). Ignored when the write attaches to an existing
        /// page instead of creating one.
        basis_marks: Vec<(String, i64)>,
        /// A Space-locked caller's Space: each basis must still be in it
        /// inside the create transaction. `None` for a Global caller.
        basis_space_guard: Option<crate::read_scope::ReadScope>,
        /// Automatic lanes must not attach new sources to a page a person
        /// edited or locked for review.
        skip_protected_title_match: bool,
        /// A member create may only reuse a title match the member can read.
        member_write: bool,
        research_write: Option<crate::db::research_write::ResearchWriteFence>,
    },
    Update {
        page_id: &'a str,
        req: UpdatePageRequest,
        edited_by: &'a str,
        require_stale: bool,
        expected_source_revision: Option<i64>,
        knowledge_path: Option<&'a Path>,
        citations: Option<(String, String)>,
        /// Space scope for a member-caused secondary rewrite. The transaction
        /// checks the same page eligibility predicate as shared reads.
        member_scope: Option<crate::read_scope::ReadScope>,
        /// True only when `req.content` is the member's projected page body.
        /// Secondary rewrites operate on the full stored body and leave this
        /// false while still using the member authorization fence.
        member_projected_body: bool,
    },
    /// An agent's `agent_refresh` of a Page it names (`agent`, from the
    /// `x-agent-name` header), under a source-revision fence. Identical to
    /// `Update` for `agent_refresh` except the changelog entry records `agent`.
    /// When `basis.person_asked` carries the person's words, the write is
    /// recorded as `person_asked` instead (UX-WHO-2).
    AgentUpdate {
        page_id: &'a str,
        req: UpdatePageRequest,
        agent: Option<&'a str>,
        expected_source_revision: i64,
        knowledge_path: Option<&'a Path>,
        /// The notes this write relied on (R7) and the `minor` flag. Applied
        /// in the write's own transaction, only if the write lands.
        basis: BasisWrite,
        /// `Some((citations_json, stats_summary))` when the agent cited its
        /// sources and the daemon checked them; `None` clears the page's
        /// citations, as for every write that carries none.
        citations: Option<(String, String)>,
    },
    /// UX-SKILL-14: save or remove one rule the person explicitly asked for,
    /// on a "Rules I saved" page. Recorded as `skill_grow::RULE_SAVE`, the
    /// literal no other write can carry, with the tool and the person's
    /// words in the history entry. The write is refused unless `content` is
    /// the page at `expected_version` with exactly one rule added or taken
    /// out. A locked page takes a card instead.
    RuleSave {
        page_id: &'a str,
        content: String,
        source_memory_ids: Vec<String>,
        expected_version: i64,
        agent: &'a str,
        person_asked: String,
        knowledge_path: Option<&'a Path>,
    },
    /// Explicit user-forced rebuild of a Page body (Re-distill). Like `Update`
    /// under a source-revision fence with no stale requirement, except a
    /// `user_edited` Page is rewritten rather than staged, and that flag and
    /// the Page's staleness are released by the same UPDATE that lands the
    /// body. Authored Pages still stage a revision card. `expected_fence` is
    /// the page fence captured before the page and its sources were read;
    /// every terminal action (body write, card, acknowledgement) matches its
    /// source revision AND incarnation, so a page deleted and recreated under
    /// the same id during generation is never touched.
    UserForcedUpdate {
        page_id: &'a str,
        req: UpdatePageRequest,
        edited_by: &'a str,
        expected_fence: &'a crate::db::PageFence,
        knowledge_path: Option<&'a Path>,
        citations: Option<(String, String)>,
    },
    /// Human content edit that preserves the source set from the exact Page
    /// generation selected inside the update CAS. HTTP callers do not own the
    /// source list, so it must not be snapshotted outside the gate.
    UpdatePreservingSources {
        page_id: &'a str,
        req: UpdatePageRequest,
        edited_by: &'a str,
        knowledge_path: Option<&'a Path>,
        /// `minor`, and a `confirm` (R11) that lands only in this save's
        /// transaction.
        basis: BasisWrite,
    },
    ReplaceSource {
        page_id: &'a str,
        title: &'a str,
        summary: Option<&'a str>,
        content: &'a str,
        source_memory_ids: &'a [String],
        agent: &'a str,
    },
    DocumentSource {
        page_id: &'a str,
        title: &'a str,
        summary: Option<&'a str>,
        content: &'a str,
        source_memory_ids: &'a [String],
        queue_source_id: &'a str,
        file_path: &'a str,
        expected_content_hash: Option<&'a str>,
        expected_page_version: Option<i64>,
        /// Space for a newly created page; an existing page keeps its Space.
        space: Option<&'a str>,
        agent: &'a str,
    },
}

#[derive(Clone, Copy)]
pub(super) struct PageGrowthCommit<'a> {
    pub(super) source_id: &'a str,
    pub(super) expected_memory_version: i64,
    pub(super) expected_page_version: i64,
    pub(super) expected_source_revision: i64,
}

pub async fn page_write(db: &MemoryDB, write: PageWrite<'_>) -> Result<WriteResult, WenlanError> {
    page_write_with_citation_snapshot(db, write, &[]).await
}

pub async fn page_write_with_citation_snapshot(
    db: &MemoryDB,
    write: PageWrite<'_>,
    snapshots: &[crate::db::CitationSourceSnapshot],
) -> Result<WriteResult, WenlanError> {
    page_write_for(
        db,
        write,
        snapshots,
        &crate::truth_contract::TruthGrant::Automatic,
    )
    .await
}

pub async fn page_write_for(
    db: &MemoryDB,
    write: PageWrite<'_>,
    snapshots: &[crate::db::CitationSourceSnapshot],
    grant: &crate::truth_contract::TruthGrant,
) -> Result<WriteResult, WenlanError> {
    page_write_checked(db, write, snapshots, false, grant).await
}

/// [`page_write_with_citation_snapshot`] for a writer that may not add to a
/// page that exists ([`crate::llm_provider::LlmProvider::corrects_sentences`]):
/// a create that finds the subject's page changes nothing, and its result
/// names that page with `wrote` false.
pub(crate) async fn page_write_new_only(
    db: &MemoryDB,
    write: PageWrite<'_>,
    snapshots: &[crate::db::CitationSourceSnapshot],
) -> Result<WriteResult, WenlanError> {
    page_write_checked(
        db,
        write,
        snapshots,
        true,
        &crate::truth_contract::TruthGrant::Automatic,
    )
    .await
}

async fn page_write_checked(
    db: &MemoryDB,
    write: PageWrite<'_>,
    snapshots: &[crate::db::CitationSourceSnapshot],
    new_page_only: bool,
    grant: &crate::truth_contract::TruthGrant,
) -> Result<WriteResult, WenlanError> {
    match write {
        PageWrite::Attach {
            page_id,
            source_memory_ids,
            link_reason,
            agent,
        } => {
            attach_page_sources_checked(
                db,
                page_id,
                source_memory_ids,
                link_reason,
                agent,
                snapshots,
            )
            .await
        }
        PageWrite::Create {
            page_id,
            req,
            agent,
            knowledge_path,
            page_min_cluster_size,
            page_match_threshold,
            citations_json,
            basis_marks,
            basis_space_guard,
            skip_protected_title_match,
            member_write,
            research_write,
        } => {
            create_page_impl(
                db,
                CreatePageInput {
                    page_id,
                    req,
                    agent,
                    knowledge_path,
                    page_min_cluster_size,
                    page_match_threshold,
                    citations_json: citations_json.as_deref(),
                    citation_snapshots: snapshots,
                    basis_marks: &basis_marks,
                    basis_space_guard: basis_space_guard.as_ref(),
                    skip_protected_title_match,
                    member_write,
                    research_write,
                    new_page_only,
                    grant,
                },
            )
            .await
        }
        PageWrite::Update {
            page_id,
            req,
            edited_by,
            require_stale,
            expected_source_revision,
            knowledge_path,
            citations,
            member_scope,
            member_projected_body,
        } => {
            let basis = BasisWrite {
                member_write: member_scope.is_some(),
                member_projected_body,
                space_guard: member_scope,
                ..BasisWrite::default()
            };
            update_page_impl(
                db,
                page_id,
                req,
                edited_by,
                require_stale,
                expected_source_revision,
                knowledge_path,
                citations,
                None,
                false,
                false,
                None,
                None,
                &basis,
            )
            .await
        }
        PageWrite::AgentUpdate {
            page_id,
            req,
            agent,
            expected_source_revision,
            knowledge_path,
            mut basis,
            citations,
        } => {
            basis.citation_snapshots = snapshots.to_vec();
            // UX-WHO-2: the person's words recorded with the write make it a
            // person-asked write rather than the agent's own refresh.
            let edited_by = if basis.person_asked.is_some() {
                super::page_update::PERSON_ASKED
            } else {
                "agent_refresh"
            };
            update_page_impl(
                db,
                page_id,
                req,
                edited_by,
                false,
                Some(expected_source_revision),
                knowledge_path,
                citations,
                None,
                basis.preserve_source_links,
                false,
                None,
                agent,
                &basis,
            )
            .await
        }
        PageWrite::RuleSave {
            page_id,
            content,
            source_memory_ids,
            expected_version,
            agent,
            person_asked,
            knowledge_path,
        } => {
            let basis = BasisWrite {
                actor: agent.to_string(),
                person_asked: Some(person_asked),
                ..BasisWrite::default()
            };
            update_page_impl(
                db,
                page_id,
                UpdatePageRequest {
                    content,
                    source_memory_ids,
                    expected_version: Some(expected_version),
                    caller_id: None,
                    operation_id: None,
                },
                crate::skill_grow::RULE_SAVE,
                false,
                None,
                knowledge_path,
                None,
                None,
                false,
                false,
                None,
                Some(agent),
                &basis,
            )
            .await
        }
        PageWrite::UserForcedUpdate {
            page_id,
            req,
            edited_by,
            expected_fence,
            knowledge_path,
            citations,
        } => {
            update_page_impl(
                db,
                page_id,
                req,
                edited_by,
                false,
                Some(expected_fence.source_revision),
                knowledge_path,
                citations,
                None,
                false,
                true,
                Some(expected_fence),
                None,
                &BasisWrite::default(),
            )
            .await
        }
        PageWrite::UpdatePreservingSources {
            page_id,
            req,
            edited_by,
            knowledge_path,
            basis,
        } => {
            update_page_impl(
                db,
                page_id,
                req,
                edited_by,
                false,
                None,
                knowledge_path,
                None,
                None,
                true,
                false,
                None,
                None,
                &basis,
            )
            .await
        }
        PageWrite::ReplaceSource {
            page_id,
            title,
            summary,
            content,
            source_memory_ids,
            agent,
        } => {
            replace_source_page_impl(
                db,
                page_id,
                title,
                summary,
                content,
                source_memory_ids,
                agent,
            )
            .await
        }
        PageWrite::DocumentSource {
            page_id,
            title,
            summary,
            content,
            source_memory_ids,
            queue_source_id,
            file_path,
            expected_content_hash,
            expected_page_version,
            space,
            agent,
        } => {
            write_document_source_page_impl(
                db,
                page_id,
                title,
                summary,
                content,
                source_memory_ids,
                queue_source_id,
                file_path,
                expected_content_hash,
                expected_page_version,
                space,
                agent,
            )
            .await
        }
    }
}

/// Create a distilled wiki page. Canonical entry for both agent-triggered
/// (`/api/pages`) and daemon-internal distillation callers.
pub async fn create_page(
    db: &MemoryDB,
    req: CreateConceptRequest,
    agent: &str,
    knowledge_path: Option<&Path>,
) -> Result<WriteResult, WenlanError> {
    let distillation = crate::tuning::DistillationConfig::default();
    create_page_with_tuning(
        db,
        req,
        agent,
        knowledge_path,
        distillation.page_min_cluster_size,
        distillation.page_match_threshold,
    )
    .await
}

pub async fn create_page_with_floor(
    db: &MemoryDB,
    req: CreateConceptRequest,
    agent: &str,
    knowledge_path: Option<&Path>,
    page_min_cluster_size: usize,
) -> Result<WriteResult, WenlanError> {
    create_page_with_tuning(
        db,
        req,
        agent,
        knowledge_path,
        page_min_cluster_size,
        crate::tuning::DistillationConfig::default().page_match_threshold,
    )
    .await
}

pub async fn create_page_with_tuning(
    db: &MemoryDB,
    req: CreateConceptRequest,
    agent: &str,
    knowledge_path: Option<&Path>,
    page_min_cluster_size: usize,
    page_match_threshold: f64,
) -> Result<WriteResult, WenlanError> {
    page_write(
        db,
        PageWrite::Create {
            page_id: None,
            req,
            agent,
            knowledge_path,
            page_min_cluster_size,
            page_match_threshold,
            citations_json: None,
            basis_marks: Vec::new(),
            basis_space_guard: None,
            skip_protected_title_match: false,
            member_write: false,
            research_write: None,
        },
    )
    .await
}

/// Update a distilled wiki page. Canonical entry for all page-update paths:
/// daemon-internal distillation, refinery re-distill, fs watcher, and
/// future agent-HTTP routes.
///
/// Two write modes via `require_stale`:
/// - `false` — unconditional write (post-ingest, distill, page_growth callers)
/// - `true`  — CAS: only writes when `stale_reason IS NOT NULL` (refinery callers).
///   Returns `Ok(WriteResult { warnings: vec![] })` without writing when not stale.
///
/// Hallucination guard runs for human writers (`manual_edit`, `fs_edit`) and
/// for any writer the gate does not recognize. `agent_refresh` and the LLM
/// rewrite stages (`distill`, `re_distill`, `page_growth`, `refinery_merge`)
/// skip it — incremental updates may push aggregate cosine sim below 0.6 and
/// would silently drop legitimate writes. See `Writer::skips_hallucination_guard`,
/// which is the single source of truth; `WRITER_TABLE` pins it per writer.
///
/// `citations`: `Some((citations_json, stats_summary))` when the caller has
/// freshly verified [N] markers against a numbered source list for this
/// exact `req.content` — persisted atomically with the content, and
/// `stats_summary` is recorded on the changelog entry. `None` always resets
/// `citations` to SQL `NULL` (a stale marker-to-source map must not survive a
/// content change without fresh verification, and the new body must remain
/// eligible for bounded annotation).
#[allow(clippy::too_many_arguments)]
pub async fn update_page(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    edited_by: &str,
    require_stale: bool,
    knowledge_path: Option<&Path>,
    citations: Option<(String, String)>,
) -> Result<WriteResult, WenlanError> {
    page_write(
        db,
        PageWrite::Update {
            page_id,
            req,
            edited_by,
            require_stale,
            expected_source_revision: None,
            knowledge_path,
            citations,
            member_scope: None,
            member_projected_body: false,
        },
    )
    .await
}

/// [`update_page`] for a check that follows `memory_id`: see
/// [`BasisWrite::decision`].
pub(crate) async fn update_page_for_decision(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    memory_id: &str,
    knowledge_path: Option<&Path>,
    citations: Option<(String, String)>,
) -> Result<WriteResult, WenlanError> {
    let basis = BasisWrite {
        decision: Some(memory_id.to_string()),
        ..BasisWrite::default()
    };
    update_page_impl(
        db,
        page_id,
        req,
        "re_distill",
        false,
        None,
        knowledge_path,
        citations,
        None,
        false,
        false,
        None,
        None,
        &basis,
    )
    .await
}

/// Update only the Page body while preserving the sources from the exact
/// generation loaded inside PageWrite's CAS. This is the manual-editor seam:
/// the HTTP request does not own `source_memory_ids`, so a source attached
/// between request parsing and the write gate must survive.
pub async fn update_page_preserving_sources(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    edited_by: &str,
    knowledge_path: Option<&Path>,
) -> Result<WriteResult, WenlanError> {
    page_write(
        db,
        PageWrite::UpdatePreservingSources {
            page_id,
            req,
            edited_by,
            knowledge_path,
            basis: BasisWrite::default(),
        },
    )
    .await
}

/// Update a Page under an explicit source-revision fence. Unlike the generic
/// `update_page` (which never fences on the source counter at all), every
/// caller here supplies a real `expected_source_revision`. `pub`, not
/// `pub(crate)`: wenlan-server's agent-refresh route writes through this
/// wrapper too, not just wenlan-core's own page-growth callers.
#[allow(clippy::too_many_arguments)]
pub async fn update_page_at_source_revision(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    edited_by: &str,
    require_stale: bool,
    expected_source_revision: i64,
    knowledge_path: Option<&Path>,
    citations: Option<(String, String)>,
) -> Result<WriteResult, WenlanError> {
    page_write(
        db,
        PageWrite::Update {
            page_id,
            req,
            edited_by,
            require_stale,
            expected_source_revision: Some(expected_source_revision),
            knowledge_path,
            citations,
            member_scope: None,
            member_projected_body: false,
        },
    )
    .await
}

/// An on-demand steep rewrite: the stale rebuild of
/// [`update_page_at_source_revision`], asked for by an agent. `agent` is named
/// on the changelog and on a revision card, and `space_guard` is the Space the
/// agent was locked to when it claimed the page: the rewrite, or its card,
/// lands only while the page is still there, checked in the write's own
/// transaction.
///
/// `code_rewrite` is `None` for a rewrite from the page's sources. It is
/// `Some(owned)` for a rewrite made because the code the page relies on
/// changed: such a page is not stale by its sources, and it goes to the user
/// as a revision card only when `owned` (a person edited it, or it is locked
/// for review). A note an agent wrote from code is Wenlan's own even though
/// it has no sources, so it is written directly; `expected_version` keeps
/// that from landing over an edit made after the claim.
#[allow(clippy::too_many_arguments)]
pub async fn steep_update_page(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    agent: Option<&str>,
    space_guard: Option<crate::read_scope::ReadScope>,
    expected_source_revision: i64,
    code_rewrite: Option<bool>,
    knowledge_path: Option<&Path>,
    citations: Option<(String, String)>,
) -> Result<WriteResult, WenlanError> {
    steep_update_page_with_bases(
        db,
        page_id,
        req,
        agent,
        space_guard,
        expected_source_revision,
        code_rewrite,
        knowledge_path,
        citations,
        Vec::new(),
        None,
        Vec::new(),
    )
    .await
}

/// [`steep_update_page`] for a note that relies on other pages: `marks` are
/// those pages as `(page id, version)` the rewrite read. A direct write
/// confirms each one still at that version in the write's own transaction; a
/// revision card carries them and confirms them when it is accepted. Marks
/// ride only an agent's edit (`code_rewrite` is `Some(false)`).
#[allow(clippy::too_many_arguments)]
pub async fn steep_update_page_with_bases(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    agent: Option<&str>,
    space_guard: Option<crate::read_scope::ReadScope>,
    expected_source_revision: i64,
    code_rewrite: Option<bool>,
    knowledge_path: Option<&Path>,
    citations: Option<(String, String)>,
    marks: Vec<(String, i64)>,
    steep_sources: Option<crate::steep::SteepSources>,
    left_out: Vec<wenlan_types::steep::SteepLeftOut>,
) -> Result<WriteResult, WenlanError> {
    // Steep still sends its rewrite of a page a person wrote or edited to
    // them as a card, so that rewrite uses the explicit rebuild's writer,
    // which a person's ownership gates. The background refresh's writer
    // (`re_distill`) now changes such a page sentence by sentence (design v5
    // D5); steep moves to that rule in its own change.
    let human_owned = match code_rewrite {
        None => match db.get_page(page_id).await? {
            Some(page) => crate::sentences::is_the_persons(db, &page).await?,
            None => false,
        },
        Some(_) => false,
    };
    let edited_by = match code_rewrite {
        Some(false) => "agent_refresh",
        Some(true) => "distill",
        None if human_owned => "distill",
        None => "re_distill",
    };
    update_page_impl(
        db,
        page_id,
        req,
        edited_by,
        code_rewrite.is_none(),
        Some(expected_source_revision),
        knowledge_path,
        citations,
        None,
        false,
        false,
        None,
        agent,
        &BasisWrite {
            actor: agent.unwrap_or("unknown").to_string(),
            space_guard,
            follows: !marks.is_empty(),
            marks,
            steep_sources,
            left_out,
            ..BasisWrite::default()
        },
    )
    .await
}

/// Page-growth-only update path. Unlike the generic update helper, the CAS
/// token comes from the pre-inference match and is not refreshed after the
/// model returns. The memory receipt shares the DB transaction with the Page
/// write, so neither can claim a stale inference landed.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn update_page_growth_at_versions(
    db: &MemoryDB,
    page_id: &str,
    req: UpdatePageRequest,
    expected_page_version: i64,
    expected_source_revision: i64,
    source_id: &str,
    expected_memory_version: i64,
    knowledge_path: Option<&Path>,
    citations: Option<(String, String)>,
) -> Result<WriteResult, WenlanError> {
    update_page_impl(
        db,
        page_id,
        req,
        "page_growth",
        false,
        None,
        knowledge_path,
        citations,
        Some(PageGrowthCommit {
            source_id,
            expected_memory_version,
            expected_page_version,
            expected_source_revision,
        }),
        false,
        false,
        None,
        None,
        &BasisWrite::default(),
    )
    .await
}
