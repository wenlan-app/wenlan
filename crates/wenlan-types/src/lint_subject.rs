// SPDX-License-Identifier: Apache-2.0

/// What a check looks at, in words a person who never read Wenlan's code
/// knows. The id itself for a check this version does not know.
pub fn check_subject(check_id: &str) -> &str {
    match check_id {
        "entities.alias_collision_inventory" => "Names that two people or things share",
        "entities.partition_inventory" => "People and things, by kind",
        "entities.structural_integrity" => {
            "People and things with a missing name or kind, or an unknown Space"
        }
        "identity.cache_inventory" => "Saved briefings that are broken",
        "identity.memory_state_integrity" => "Memories with a broken state or an unknown Space",
        "identity.registry_integrity" => "Broken entries for your profile, AI tools or Spaces",
        "identity.session_structure" => "Records of past activity that don't add up",
        "identity.tag_integrity" => "Tags on memories and pages that are gone",
        "kg.advisory_inventory" => "Loose ends among people and things",
        "kg.aggregate_inventory" => "People, things and their links, counted",
        "kg.semantic.entity_relations" => {
            "Links between people and things that may be wrong or missing"
        }
        "kg.semantic.memory_entity_links" => {
            "Links from memories to people and things that may be wrong or missing"
        }
        "kg.substrate_liveness" => "Memories not linked to any person or thing",
        "memories.derived.episode" => "Long memories not yet split up for search",
        "memories.derived.fact" => "Memories with no single facts taken out yet",
        "memories.derived.page_links" => "Memories no page uses yet",
        "memories.derived.summary" => "Memories not in any summary yet",
        "memories.derived.temporal" => "Memories without a date",
        "memories.duplicate_inventory" => "Memories that say the same",
        "memories.embedding_integrity" => "Memories that search by meaning can't find yet",
        "memories.enrichment_failures" => "Memories Wenlan failed to work through",
        "memories.lifecycle_integrity" => "Memories with a broken state",
        "memories.partition_inventory" => "Memories, by state",
        "memories.retrieval_substrate_inventory" => "Memories that search has little to go on for",
        "memories.semantic.classification" => "Memories without a kind",
        "memories.semantic.contradiction" => "Memories that contradict each other",
        "memories.semantic.staleness" => "Memories that may be out of date",
        "memories.structured_conflict_inventory" => {
            "Memories about the same thing with different details"
        }
        "memories.supersession_integrity" => {
            "Memories whose link to the one they replace is broken"
        }
        "memory_entities.integrity" => {
            "Links between a memory and a person or thing where one is gone"
        }
        "observations.duplicate_inventory" => "Notes on a person or thing that say the same",
        "observations.integrity" => {
            "Notes that are empty, or on people and things that are gone or archived"
        }
        "operations.document_queue" => "Files stuck while being read",
        "operations.import_checkpoints" => "Imports that failed or have a broken record",
        "operations.maintenance_backlogs" => "Upkeep that Wenlan is stuck on",
        "operations.refinement_inventory" => "Suggested changes that Wenlan can't read",
        "operations.rejection_inventory" => "Records of turned-down memories that are broken",
        "operations.source_configuration" => "Connected folders, or files in them, with a problem",
        "operations.source_lifecycle_residue" => {
            "Leftovers of files and folders no longer connected"
        }
        "pages.archive_inventory" => "Archived pages",
        "pages.citations.partitions" => "Pages whose source marks are broken",
        "pages.db.partitions" => "Pages with a broken state",
        "pages.duplicate_active_titles" => "Pages with the same title in one Space",
        "pages.duplicate_body_inventory" => "Pages with the same text",
        "pages.links.orphan_labels" => "Links not yet tied to a page that exists",
        "pages.project.artifact_inventory" => "Links to pages that are gone or archived",
        "pages.projection.body_alignment" => "Page files whose text differs from the page",
        "pages.projection.identity" => "Pages and page files that don't match",
        "pages.projection.manifest_inventory" => "Wenlan's list of page files",
        "pages.projection.state_contract" => "Wenlan's record of which file belongs to which page",
        "pages.projection.version_alignment" => "Page files that are older or newer than the page",
        "pages.provenance.code_basis_drift" => "Pages about code that has changed or can't be read",
        "pages.provenance.source_evidence_coverage" => {
            "Page sources whose record is missing or wrong"
        }
        "pages.review_status_inventory" => "Pages with a broken review mark",
        "pages.semantic.evidence_links" => "Page sources that may be wrong or missing",
        "pages.semantic.faithfulness" => "Pages that say more than their sources",
        "pages.semantic.provenance_adequacy" => "Pages with no sources",
        "pages.source_page_integrity" => "Pages made from a source that no longer name it",
        "relations.integrity" => "Links to people and things that are gone or archived",
        "relations.vocabulary_integrity" => "Links of a kind Wenlan doesn't know",
        "runtime.ingest_worker_liveness" => "The part of Wenlan that takes in new memories",
        "runtime.provider_inventory" => "AI models you chose that aren't ready",
        "runtime.schema_contract" => "The library's own structure",
        "runtime.search_index_contract" => "The search index",
        "runtime.status_parity" => "Wenlan's own status",
        "serving.channel.episode" => "Memories that search can't reach as long memories",
        "serving.channel.fact" => "Memories that search can't reach through single facts",
        "serving.channel.graph" => "Memories that search can't reach through people and things",
        "serving.channel.page" => "Search has no pages to use",
        "serving.channel.summary" => "Memories that search can't reach through summaries",
        "serving.fact_scope_starvation" => "Facts of one Space that search leaves out",
        "serving.observability_inventory" => "Wenlan's record of its searches",
        "serving.reranker_fallback_inventory" => "The last sorting step of search",
        "serving.route_scope_contracts" => "Which Space each request may read",
        "serving.semantic.retrieval_quality" => "Searches that may miss what you asked for",
        _ => check_id,
    }
}
