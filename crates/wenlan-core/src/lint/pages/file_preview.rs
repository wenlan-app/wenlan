// SPDX-License-Identifier: Apache-2.0
//! Plan file-only repairs against a read snapshot. No repair or write is authorized here.

use super::frontmatter::FrontmatterState;
use super::fs::{scan_page_root, EntryKind, ManifestProjection, PageScan, STATE_MAX_BYTES};
use super::state::{preview_page_members, RawStateKind, StateEntryStatus};
use super::state_checks::normalize_id;
use crate::db::MemoryDB;
use crate::export::knowledge::{
    collision_key, is_reserved_okf_filename, preview_state_bytes, preview_unmapped_import,
};
use anyhow::{ensure, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

/// Private: the bytes and paths can include the person's notes. The command
/// writes them only inside its output directory, never to the copied vault.
pub struct PageFilePreview {
    pub original_state: Vec<u8>,
    pub proposed_state: Vec<u8>,
    pub detached: Vec<(String, String)>,
    pub imports: Vec<(String, String, String)>,
    pub blocked: Vec<(String, String)>,
    /// The stub catalogue is a separate resource. Never remove its records or
    /// garbage-collect sources as a side effect of a page-file preview.
    pub retained_stub_records: BTreeSet<String>,
}

struct Ownership {
    existing: HashSet<String>,
    reserved: HashSet<String>,
    claims: HashSet<String>,
    other_state: HashSet<String>,
}

impl Ownership {
    fn read(scan: &PageScan, state: &Value) -> Result<Self> {
        ensure!(
            scan.raw_state.kind == RawStateKind::ExplicitV2 && scan.path_issues.is_empty(),
            "page state or paths are ambiguous"
        );
        let mut existing = HashSet::new();
        let mut claims = HashSet::new();
        let mut reserved = HashSet::new();
        for f in &scan.entries {
            ensure!(
                matches!(f.kind, EntryKind::Directory | EntryKind::File),
                "unsafe directory entry"
            );
            let key = collision_key(&f.path);
            ensure!(existing.insert(key), "ambiguous path spelling");
        }
        for f in scan.page_markdown() {
            ensure!(
                matches!(
                    f.frontmatter.state,
                    FrontmatterState::Parsed | FrontmatterState::Absent
                ) && f.frontmatter.issues.is_empty(),
                "cannot determine file owner"
            );
            if let Some(id) = &f.frontmatter.origin_id {
                claims.insert(normalize_id(id));
            }
        }
        let mut ids = HashSet::new();
        for edge in &scan.raw_state.edges {
            ensure!(
                edge.status == StateEntryStatus::Valid && ids.insert(normalize_id(&edge.state_id)),
                "ambiguous mapping"
            );
            let file = edge
                .target_path
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("invalid target"))?;
            ensure!(
                edge.raw_target_path.as_deref() == Some(file)
                    && reserved.insert(collision_key(file)),
                "ambiguous file"
            );
        }
        let mut other_state = HashSet::new();
        for (key, group) in state
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid state"))?
            .iter()
            .filter(|(k, _)| k.as_str() != "pages")
        {
            if let Some(rows) = group.as_object() {
                for (id, value) in rows {
                    other_state.insert(normalize_id(id));
                    if matches!(
                        key.as_str(),
                        "pending_archives"
                            | "pending_adoptions"
                            | "archived_from"
                            | "member_archived_files"
                    ) {
                        if let Some(file) = value.as_str() {
                            existing.insert(collision_key(file));
                        }
                    }
                }
            }
        }
        Ok(Self {
            existing,
            reserved,
            claims,
            other_state,
        })
    }

    fn conflict(&self, id: &str) -> bool {
        self.claims.contains(id) || self.other_state.contains(id)
    }

    fn missing(&self, path: &str) -> bool {
        // Callers verify the exact parent separately.
        !self.existing.contains(&collision_key(path))
    }
}

/// Only generated mappings with no page, file, claimant or secondary owner
/// can leave the proposed state. All other rows survive byte for byte.
fn detachment_hold(
    id: &str,
    path: &str,
    entry: &Value,
    owners: &Ownership,
    scan: &PageScan,
) -> Option<&'static str> {
    if id
        .strip_prefix("page_")
        .is_none_or(|suffix| uuid::Uuid::parse_str(suffix).is_err())
        || entry.get("person_frontmatter").is_some()
        || owners.conflict(id)
    {
        return Some("Another owner, an unfamiliar ID or a personal note needs review");
    }
    if path.split('/').any(|s| {
        s.starts_with('.')
            || [
                "_sources",
                "_attachments",
                "archive",
                "__wenlan_member_archive_v1__",
            ]
            .iter()
            .any(|v| s.eq_ignore_ascii_case(v))
    }) || is_reserved_okf_filename(path.rsplit('/').next().unwrap_or_default())
        || path.rsplit_once('/').is_some_and(|(dir, _)| {
            !scan
                .entry(dir)
                .is_some_and(|e| e.kind == EntryKind::Directory)
        })
        || !owners.missing(path)
    {
        return Some("The target is occupied, reserved or outside a known folder");
    }
    None
}

/// Use with `MemoryDB::open_read_snapshot` on an offline real-data copy.
pub async fn preview(database: &MemoryDB, path: &Path) -> Result<PageFilePreview> {
    let scan = scan_page_root(path)?;
    let original_state = preview_state_bytes(path)?;
    ensure!(
        Some(<[u8; 32]>::from(Sha256::digest(&original_state))) == scan.raw_state.raw_digest,
        "state changed"
    );
    let state: Value = serde_json::from_slice(&original_state)?;
    let mut owners = Ownership::read(&scan, &state)?;
    let mut blocked = Vec::new();
    let mut detached = BTreeMap::new();
    let mut imports = Vec::new();
    let mut additions = BTreeMap::new();
    let db_ids = database.all_page_ids().await?;
    let ids: HashSet<_> = db_ids.iter().map(|id| normalize_id(id)).collect();
    ensure!(ids.len() == db_ids.len(), "ambiguous page aliases");
    let mapped = state["pages"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid page map"))?;
    // A mapped page can still be missing its file, or the file can have a
    // different owner. Report the hold without proposing a second path.
    let files: BTreeMap<_, _> = scan
        .page_markdown()
        .into_iter()
        .filter_map(|entry| {
            let owner = entry.frontmatter.origin_id.as_deref()?;
            Some((entry.path.as_str(), normalize_id(owner)))
        })
        .collect();
    let mut seen = HashSet::new();
    for (id, entry) in mapped {
        let key = normalize_id(id);
        seen.insert(key.clone());
        let file = entry["file"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("invalid file"))?;
        if ids.contains(&key) {
            if files.get(file) != Some(&key) {
                blocked.push((
                    id.clone(),
                    "The mapped file is missing or its owner is unclear".into(),
                ));
            }
            continue;
        }
        match detachment_hold(id, file, entry, &owners, &scan) {
            Some(reason) => blocked.push((id.clone(), reason.to_owned())),
            None => {
                detached.insert(id.clone(), file.to_owned());
            }
        }
    }
    // get_page excludes entity stubs. Their IDs above still protect mappings.
    let mut missing = database
        .list_active_page_titles_scoped(None, ids.len())
        .await?;
    missing.retain(|(id, _)| !seen.contains(&normalize_id(id)));
    missing.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, _) in missing {
        if normalize_id(&id) != id || owners.conflict(&id) {
            blocked.push((id, "File ownership needs review".into()));
            continue;
        }
        let page = database
            .get_page(&id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("page disappeared"))?;
        match preview_unmapped_import(database, path, &page, &owners.reserved).await {
            Ok(Some((target, body, entry)))
                if owners.missing(&target) && owners.reserved.insert(collision_key(&target)) =>
            {
                additions.insert(id.clone(), entry);
                imports.push((id, target, body));
            }
            Ok(None) => blocked.push((id, "Only eligible imports can receive a file".into())),
            _ => blocked.push((
                id,
                "Could not verify a safe destination for the import".into(),
            )),
        }
    }
    let retained_stub_records = match &scan.manifest {
        ManifestProjection::Parsed(items) => detached
            .keys()
            .filter(|id| items.contains_key(*id))
            .cloned()
            .collect(),
        ManifestProjection::Missing => BTreeSet::new(),
        ManifestProjection::Invalid => anyhow::bail!("cannot read source inventory"),
    };
    let proposed_state = preview_page_members(&original_state, &detached, &additions)
        .map_err(|()| anyhow::anyhow!("cannot prepare proposed state"))?;
    ensure!(
        proposed_state.len() <= STATE_MAX_BYTES as usize,
        "proposal exceeds state budget"
    );
    let proposed = super::state::parse_raw_state(Some(&proposed_state));
    ensure!(
        proposed.kind == RawStateKind::ExplicitV2
            && proposed.edges.len() == mapped.len() - detached.len() + additions.len()
            && proposed
                .edges
                .iter()
                .all(|e| e.status == StateEntryStatus::Valid),
        "proposed count mismatch"
    );
    ensure!(
        scan.verify_unchanged(path)?.is_consistent(),
        "folder changed while previewing"
    );
    Ok(PageFilePreview {
        original_state,
        proposed_state,
        detached: detached.into_iter().collect(),
        imports,
        blocked,
        retained_stub_records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[tokio::test]
    async fn file_preview_checks_owners_and_keeps_the_input_untouched() {
        let (db, _dbdir) = crate::db::tests::test_db().await;
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        fs::create_dir(path.join(".wenlan")).unwrap();
        let now = "2026-09-01T00:00:00Z";
        db.insert_page_with_kind(
            "src_a",
            "Paper",
            None,
            "Private body",
            None,
            None,
            &[],
            now,
            "source",
            "unconfirmed",
            None,
            None,
        )
        .await
        .unwrap();
        let ids: Vec<_> = (1..=5)
            .map(|n| format!("page_00000000-0000-4000-8000-{n:012}"))
            .collect();
        let mut state =
            json!({"schema_version":2,"pages":{},"archived_versions":{(ids[3].clone()):2}});
        for (i, id) in ids.iter().enumerate() {
            state["pages"][id] =
                json!({"file":format!("missing-{i}.md"), "version":1, "last_written":now});
        }
        state["pages"][&ids[4]]["person_frontmatter"] = json!("---\nwho: me\n---\n");
        let control = path.join(".wenlan/state.json");
        let raw = serde_json::to_vec_pretty(&state).unwrap();
        fs::write(&control, &raw).unwrap();
        fs::write(path.join("Paper.md"), "keep").unwrap();
        fs::write(path.join("MISSING-1.md"), "someone else's file").unwrap();
        let alias = ids[2].replace("page_", "concept_");
        fs::write(
            path.join("moved.md"),
            format!("---\norigin_id: {alias}\norigin_version: 1\n---\n"),
        )
        .unwrap();

        let plan = preview(&db, path).await.unwrap();
        assert_eq!(
            plan.detached,
            [(ids[0].clone(), "missing-0.md".to_string())]
        );
        assert_eq!(plan.blocked.len(), 4);
        assert_eq!(plan.imports.len(), 1);
        let (id, file, body) = &plan.imports[0];
        assert_eq!(id, "src_a");
        assert_ne!(collision_key(file), collision_key("Paper.md"));
        assert!(!path.join(file).exists());
        let page = db.get_page(id).await.unwrap().unwrap();
        assert_eq!(body, &crate::export::knowledge::render_markdown_for(&page));
        state["pages"].as_object_mut().unwrap().remove(&ids[0]);
        state["pages"][id] = crate::export::knowledge::page_file_state_value(&page, file);
        assert_eq!(
            serde_json::from_slice::<Value>(&plan.proposed_state).unwrap(),
            state
        );
        assert_eq!(plan.original_state, raw);
        assert_eq!(fs::read(&control).unwrap(), raw);
        assert_eq!(fs::read(path.join("Paper.md")).unwrap(), b"keep");

        // A mapping alone does not prove that the imported file exists.
        fs::write(&control, &plan.proposed_state).unwrap();
        let missing = preview(&db, path).await.unwrap();
        assert!(missing.blocked.iter().any(|(held, _)| held == id));
        assert!(missing.detached.is_empty() && missing.imports.is_empty());
        assert_eq!(missing.proposed_state, missing.original_state);
        fs::write(&control, &raw).unwrap();

        // A second import with the same title must see the first proposal,
        // just as it would see a file the writer had already saved.
        db.insert_page_with_kind(
            "src_b",
            "Paper",
            None,
            "Other body",
            None,
            None,
            &[],
            now,
            "source",
            "unconfirmed",
            None,
            None,
        )
        .await
        .unwrap();
        let pair = preview(&db, path).await.unwrap();
        assert_eq!(pair.imports.len(), 2);
        assert_eq!(pair.imports[0].1, *file);
        assert_ne!(collision_key(&pair.imports[1].1), collision_key(file));
        assert!(!path.join(&pair.imports[1].1).exists());

        // A member archive can be the only remaining claim on the page.
        let mut archived: Value = serde_json::from_slice(&raw).unwrap();
        archived["member_archived_files"] =
            json!({(ids[0].clone()):"Team/__wenlan_member_archive_v1__/old.md"});
        fs::write(&control, serde_json::to_vec(&archived).unwrap()).unwrap();
        let held = preview(&db, path).await.unwrap();
        assert!(held.detached.is_empty());
        assert_eq!(held.blocked.len(), 5);
        let next: Value = serde_json::from_slice(&held.proposed_state).unwrap();
        assert_eq!(
            next["member_archived_files"],
            archived["member_archived_files"]
        );

        // A duplicate collection cannot prove absence even when one map is empty.
        fs::write(control, br#"{"schema_version":2,"pages":{},"pages":{}}"#).unwrap();
        assert!(preview(&db, path).await.is_err());
    }
}
