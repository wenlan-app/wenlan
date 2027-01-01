// SPDX-License-Identifier: Apache-2.0

use super::{MemberPageTarget, MemoryDB};
use crate::error::WenlanError;
use crate::pages::{Page, PageDraftDeleteOutcome, PageDraftPublishOutcome, PageDraftUpdateOutcome};
use crate::read_scope::ReadScope;

const PAGE_COLUMNS: &str = "id, title, summary, content, entity_id, space,
    source_memory_ids, version, status, created_at, last_compiled, last_modified,
    COALESCE(sources_updated_count, 0), stale_reason, COALESCE(user_edited, 0),
    COALESCE(changelog, '[]'), COALESCE(creation_kind, 'distilled'),
    COALESCE(review_status, 'confirmed'), workspace, citations,
    COALESCE(kind, 'concept'), refresh_blocked_reason, COALESCE(review_required, 0)";

fn ensure_meaningful_snapshot(title: &str, content: &str) -> Result<(), WenlanError> {
    if title.trim().is_empty() && content.trim().is_empty() {
        return Err(WenlanError::Validation(
            "a Page draft needs a title or body".to_string(),
        ));
    }
    Ok(())
}

fn ensure_meaningful_draft_snapshot(title: &str, content: &str) -> Result<(), WenlanError> {
    let content = crate::export::provenance::validate_canonical_page_content(content)?;
    ensure_meaningful_snapshot(title, content)
}

// A body-first note gets a readable name without requiring a separate naming step.
fn initial_note_title(title: &str, content: &str) -> String {
    if !title.trim().is_empty() {
        return title.trim().to_string();
    }
    for line in content.lines() {
        let normalized = line
            .chars()
            .map(|character| {
                if character.is_control() {
                    ' '
                } else {
                    character
                }
            })
            .collect::<String>();
        let line = normalized.trim();
        let heading_prefix = line.bytes().take_while(|byte| *byte == b'#').count();
        let line = if (1..=6).contains(&heading_prefix)
            && line[heading_prefix..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        {
            &line[heading_prefix..]
        } else {
            line
        };
        let title = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            return title.chars().take(80).collect();
        }
    }
    "Untitled note".to_string()
}

fn ensure_client_page_draft_id(id: &str) -> Result<(), WenlanError> {
    let Some(uuid_text) = id.strip_prefix("page_") else {
        return Err(WenlanError::Validation(
            "Page draft id must use the page_<uuid-v4> format".to_string(),
        ));
    };
    let uuid = uuid::Uuid::parse_str(uuid_text).map_err(|_| {
        WenlanError::Validation("Page draft id must use the page_<uuid-v4> format".to_string())
    })?;
    if uuid.get_version_num() != 4
        || uuid.get_variant() != uuid::Variant::RFC4122
        || uuid.hyphenated().to_string() != uuid_text
    {
        return Err(WenlanError::Validation(
            "Page draft id must use the page_<uuid-v4> format".to_string(),
        ));
    }
    Ok(())
}

fn ensure_draft(page: &Page) -> Result<(), WenlanError> {
    if page.status != "draft" {
        return Err(WenlanError::Validation(format!(
            "Page {} is not a draft",
            page.id
        )));
    }
    Ok(())
}

impl MemoryDB {
    /// Record which history version is the result of a draft publication.
    pub(super) async fn migrate_166_page_draft_publication(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(166, prior_version).await?;
        let has_marker = self
            .get_table_columns("page_history")
            .await?
            .contains("draft_published_by");
        let conn = self.conn.lock().await;
        if !has_marker {
            conn.execute(
                "ALTER TABLE page_history ADD COLUMN draft_published_by TEXT",
                (),
            )
            .await
            .map_err(|e| WenlanError::VectorDb(format!("m166 draft publication: {e}")))?;
        }
        conn.execute("PRAGMA user_version = 166", ())
            .await
            .map_err(|e| WenlanError::VectorDb(format!("m166 bump: {e}")))?;
        Ok(())
    }

    /// Old drafts carry no proof of member ownership and remain local-only.
    pub(super) async fn migrate_167_page_draft_owner(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(167, prior_version).await?;
        let has_owner = self
            .get_table_columns("page_draft_create_requests")
            .await?
            .contains("owner_member_id");
        let conn = self.conn.lock().await;
        if !has_owner {
            conn.execute(
                "ALTER TABLE page_draft_create_requests ADD COLUMN owner_member_id TEXT",
                (),
            )
            .await
            .map_err(|e| WenlanError::VectorDb(format!("m167 draft owner: {e}")))?;
        }
        conn.execute("PRAGMA user_version = 167", ())
            .await
            .map_err(|e| WenlanError::VectorDb(format!("m167 bump: {e}")))?;
        Ok(())
    }

    async fn registered_page_draft_space_on_conn(
        conn: &libsql::Connection,
        requested: Option<&str>,
    ) -> Result<Option<String>, WenlanError> {
        let Some(space) = requested.map(str::trim).filter(|space| !space.is_empty()) else {
            return Ok(None);
        };
        let mut rows = conn
            .query(
                "SELECT 1 FROM spaces WHERE name=?1 LIMIT 1",
                libsql::params![space],
            )
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("validate Page draft Space: {error}"))
            })?;
        if rows
            .next()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("validate Page draft Space: {error}")))?
            .is_some()
        {
            Ok(Some(space.to_string()))
        } else {
            Err(WenlanError::Validation(format!(
                "Space {space:?} is not registered"
            )))
        }
    }

    async fn page_draft_on_conn(
        conn: &libsql::Connection,
        id: &str,
    ) -> Result<Option<Page>, WenlanError> {
        let mut rows = conn
            .query(
                &format!("SELECT {PAGE_COLUMNS} FROM pages WHERE id=?1"),
                libsql::params![id],
            )
            .await
            .map_err(|error| WenlanError::VectorDb(format!("load Page draft: {error}")))?;
        match rows
            .next()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("load Page draft row: {error}")))?
        {
            Some(row) => Ok(Some(Self::row_to_page(&row)?)),
            None => Ok(None),
        }
    }

    async fn required_page_draft_on_conn(
        conn: &libsql::Connection,
        id: &str,
    ) -> Result<Page, WenlanError> {
        Self::page_draft_on_conn(conn, id)
            .await?
            .ok_or_else(|| WenlanError::NotFound(format!("Page draft {id}")))
    }

    /// The browser gate uses an owned draft's Space to route its mutation.
    pub async fn get_member_page_draft(
        &self,
        id: &str,
        member_id: &str,
    ) -> Result<Option<Page>, WenlanError> {
        let conn = self.conn.lock().await;
        if !Self::member_page_access_on(
            &conn,
            id,
            &ReadScope::Global,
            MemberPageTarget::OwnedDraft(member_id),
        )
        .await?
        {
            return Ok(None);
        }
        Ok(Self::page_draft_on_conn(&conn, id)
            .await?
            .filter(|page| page.status == "draft"))
    }

    async fn check_publish_access_on_conn(
        conn: &libsql::Connection,
        page: &Page,
        scope: &ReadScope,
        member_id: Option<&str>,
    ) -> Result<(), WenlanError> {
        let not_found = || WenlanError::NotFound(format!("Page draft {}", page.id));
        if !scope.matches(page.workspace.as_deref()) {
            return Err(not_found());
        }
        if let Some(member_id) = member_id {
            if !Self::member_page_access_on(
                conn,
                &page.id,
                scope,
                MemberPageTarget::PublishedOrOwnedDraft(member_id),
            )
            .await?
            {
                return Err(not_found());
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn page_draft_create_request_matches_on_conn(
        conn: &libsql::Connection,
        id: &str,
        title: &str,
        content: &str,
        space: Option<&str>,
        workspace: Option<&str>,
        folder_path: &str,
        member_id: Option<&str>,
    ) -> Result<bool, WenlanError> {
        let mut rows = conn
            .query(
                "SELECT 1
                   FROM page_draft_create_requests
                  WHERE page_id=?1
                    AND title=?2
                    AND content=?3
                    AND space IS ?4
                    AND workspace IS ?5
                    AND folder_path=?6
                    AND owner_member_id IS ?7
                  LIMIT 1",
                libsql::params![id, title, content, space, workspace, folder_path, member_id],
            )
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("load Page draft create request: {error}"))
            })?;
        Ok(rows
            .next()
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("load Page draft create request row: {error}"))
            })?
            .is_some())
    }

    async fn page_draft_create_request_exists_on_conn(
        conn: &libsql::Connection,
        id: &str,
    ) -> Result<bool, WenlanError> {
        let mut rows = conn
            .query(
                "SELECT 1 FROM page_draft_create_requests WHERE page_id=?1 LIMIT 1",
                libsql::params![id],
            )
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("check Page draft create request: {error}"))
            })?;
        Ok(rows
            .next()
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("check Page draft create request row: {error}"))
            })?
            .is_some())
    }

    /// Create the first durable, meaningful Page draft snapshot.
    pub async fn create_page_draft(
        &self,
        title: &str,
        content: &str,
        space: Option<&str>,
        workspace: Option<&str>,
    ) -> Result<Page, WenlanError> {
        let id = crate::pages::new_page_id();
        self.create_page_draft_with_id(&id, title, content, space, workspace)
            .await
    }

    /// Create a Page draft under a stable client-generated id.
    ///
    /// Replaying the immutable first request is idempotent even when mutable
    /// Page scope has since changed on the server. Reusing the id for any other
    /// request, or for an active Page, is a conflict.
    pub async fn create_page_draft_with_id(
        &self,
        id: &str,
        title: &str,
        content: &str,
        space: Option<&str>,
        workspace: Option<&str>,
    ) -> Result<Page, WenlanError> {
        self.create_page_draft_with_id_impl(id, title, content, space, workspace, false, "", None)
            .await
    }

    /// Validate and insert the requested Space in one `Immediate` transaction.
    pub async fn create_page_draft_with_id_in_registered_space(
        &self,
        id: &str,
        title: &str,
        content: &str,
        space: Option<&str>,
    ) -> Result<Page, WenlanError> {
        self.create_page_draft_with_id_impl(id, title, content, space, space, true, "", None)
            .await
    }

    /// Persist first placement with the same atomic request ledger as the draft.
    pub async fn create_page_draft_with_id_in_registered_space_and_folder(
        &self,
        id: &str,
        title: &str,
        content: &str,
        space: Option<&str>,
        folder_path: &str,
    ) -> Result<Page, WenlanError> {
        self.create_registered_page_draft(id, title, content, space, folder_path, None)
            .await
    }

    /// When a browser member creates the draft, bind its first request to them.
    pub async fn create_registered_page_draft(
        &self,
        id: &str,
        title: &str,
        content: &str,
        space: Option<&str>,
        folder_path: &str,
        member_id: Option<&str>,
    ) -> Result<Page, WenlanError> {
        self.create_page_draft_with_id_impl(
            id,
            title,
            content,
            space,
            space,
            true,
            folder_path,
            member_id,
        )
        .await
    }

    /// The ledger survives publish/discard so delayed projection retries retain intent.
    pub async fn page_initial_folder_path(&self, id: &str) -> Result<String, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT folder_path FROM page_draft_create_requests WHERE page_id=?1",
                libsql::params![id],
            )
            .await
            .map_err(|e| WenlanError::VectorDb(format!("load draft folder: {e}")))?;
        match rows
            .next()
            .await
            .map_err(|e| WenlanError::VectorDb(format!("load draft folder row: {e}")))?
        {
            Some(row) => row
                .get(0)
                .map_err(|e| WenlanError::VectorDb(format!("load draft folder value: {e}"))),
            None => Ok(String::new()),
        }
    }

    /// The pages still being written in a folder or one inside it. They have no
    /// file yet, so reading the folder on disk does not find them.
    pub async fn draft_ids_in_folder(&self, folder: &str) -> Result<Vec<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let failed = |e: libsql::Error| WenlanError::VectorDb(format!("drafts in folder: {e}"));
        let mut rows = conn
            .query(
                "SELECT p.id FROM pages p JOIN page_draft_create_requests r ON r.page_id = p.id
                 WHERE p.status = 'draft'
                   AND (r.folder_path = ?1 OR substr(r.folder_path, 1, length(?1) + 1) = ?1 || '/')
                 ORDER BY p.id",
                libsql::params![folder],
            )
            .await
            .map_err(failed)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next().await.map_err(failed)? {
            ids.push(row.get(0).map_err(failed)?);
        }
        Ok(ids)
    }

    /// Each page with the folder it was asked to go to when it was started.
    pub async fn initial_folder_paths(&self) -> Result<Vec<(String, String)>, WenlanError> {
        let conn = self.conn.lock().await;
        let failed = |e: libsql::Error| WenlanError::VectorDb(format!("draft folders: {e}"));
        let mut rows = conn
            .query(
                "SELECT page_id, folder_path FROM page_draft_create_requests WHERE folder_path <> ''",
                (),
            )
            .await
            .map_err(failed)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(failed)? {
            out.push((row.get(0).map_err(failed)?, row.get(1).map_err(failed)?));
        }
        Ok(out)
    }

    /// Pages not in a file yet, meant for a folder that is gone, go to the
    /// top level.
    pub async fn clear_initial_folder_paths(&self, folder: &str) -> Result<u64, WenlanError> {
        self.change_initial_folder_paths(folder, |_| String::new())
            .await
    }

    /// Pages not in a file yet follow a renamed folder: where they were asked
    /// to go is kept here until they are published.
    pub async fn rename_initial_folder_paths(
        &self,
        from: &str,
        to: &str,
    ) -> Result<u64, WenlanError> {
        self.change_initial_folder_paths(from, |rest| format!("{to}{rest}"))
            .await
    }

    /// `new` gets what follows `folder` in each path. One in a folder named
    /// Rules is noted first, and one saved there meanwhile keeps its path.
    async fn change_initial_folder_paths(
        &self,
        folder: &str,
        new: impl Fn(&str) -> String,
    ) -> Result<u64, WenlanError> {
        let mut paths = self.initial_folder_paths().await?;
        paths.retain(|(_, path)| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        let held = paths
            .iter()
            .filter(|(_, path)| crate::skill_grow::may_be_in_rules_folder(&format!("{path}/")));
        self.remember_rules_pages(held.map(|(id, _)| id.as_str()))
            .await?;
        let conn = self.conn.lock().await;
        let mut changed = 0;
        for (id, path) in &paths {
            changed += conn
                .execute(
                    "UPDATE page_draft_create_requests SET folder_path = ?3
                     WHERE page_id = ?1 AND folder_path = ?2",
                    libsql::params![id.as_str(), path.as_str(), new(&path[folder.len()..])],
                )
                .await
                .map_err(|e| WenlanError::VectorDb(format!("change draft folder: {e}")))?;
        }
        Ok(changed)
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_page_draft_with_id_impl(
        &self,
        id: &str,
        title: &str,
        content: &str,
        space: Option<&str>,
        workspace: Option<&str>,
        validate_space: bool,
        folder_path: &str,
        member_id: Option<&str>,
    ) -> Result<Page, WenlanError> {
        let folder_path = crate::export::knowledge::validate_knowledge_folder_path(folder_path)?;
        ensure_client_page_draft_id(id)?;
        ensure_meaningful_draft_snapshot(title, content)?;
        let requested_space = if validate_space {
            space
                .map(str::trim)
                .filter(|space| !space.is_empty())
                .map(str::to_string)
        } else {
            space.map(str::to_string)
        };
        let requested_workspace = if validate_space {
            requested_space.clone()
        } else {
            workspace.map(str::to_string)
        };
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().await;
        let tx = conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(|error| WenlanError::VectorDb(format!("create Page draft begin: {error}")))?;
        if let Some(existing) = Self::page_draft_on_conn(&tx, id).await? {
            if existing.status == "draft"
                && Self::page_draft_create_request_matches_on_conn(
                    &tx,
                    id,
                    title,
                    content,
                    requested_space.as_deref(),
                    requested_workspace.as_deref(),
                    &folder_path,
                    member_id,
                )
                .await?
            {
                return Ok(existing);
            }
            return Err(WenlanError::PageDraftIdConflict(id.to_string()));
        }
        if Self::page_draft_create_request_exists_on_conn(&tx, id).await? {
            return Err(WenlanError::PageDraftIdConflict(id.to_string()));
        }
        let normalized_space = if validate_space {
            Self::registered_page_draft_space_on_conn(&tx, requested_space.as_deref()).await?
        } else {
            requested_space
        };
        let normalized_workspace = if validate_space {
            normalized_space.clone()
        } else {
            requested_workspace
        };
        #[cfg(test)]
        if validate_space {
            super::page_drafts_test::transaction_test_hooks::after_space_validation(id).await;
        }

        // M1: the pages scope columns are NOT NULL. Resolve the draft's scope via
        // the Option A ladder (workspace wins, else space, else the reserved
        // sentinel id) and mirror it onto BOTH columns so the read-collapse reads
        // a single honest scope. The create-request ledger below keeps the raw
        // (possibly-None) values so replaying the original request still matches.
        let page_scope = normalized_workspace
            .as_deref()
            .or(normalized_space.as_deref())
            .unwrap_or(super::UNFILED_SPACE_ID);
        super::page_reuse::clear_on(&tx, id)
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("create Page draft earlier rows: {error}"))
            })?;
        tx.execute(
            "INSERT INTO pages (
                    id, title, summary, content, entity_id, space, source_memory_ids,
                    version, status, embedding, created_at, last_compiled,
                    last_modified, sources_updated_count, stale_reason, user_edited,
                    changelog, creation_kind, review_status, workspace, citations, kind,
                    incarnation
                 ) VALUES (
                    ?1, ?2, NULL, ?3, NULL, ?4, '[]',
                    1, 'draft', NULL, ?5, ?5,
                    ?5, 0, NULL, 1,
                    '[]', 'authored', 'unconfirmed', ?4, '[]', ?6,
                    lower(hex(randomblob(16)))
                 )",
            libsql::params![
                id,
                title,
                content,
                page_scope,
                now,
                crate::pages::page_kind_for(title, "authored", "draft")
            ],
        )
        .await
        .map_err(|error| WenlanError::VectorDb(format!("create Page draft: {error}")))?;
        tx.execute(
            "INSERT INTO page_draft_create_requests (
                page_id, title, content, space, workspace, folder_path, owner_member_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            libsql::params![
                id,
                title,
                content,
                normalized_space.as_deref(),
                normalized_workspace.as_deref(),
                folder_path,
                member_id
            ],
        )
        .await
        .map_err(|error| {
            WenlanError::VectorDb(format!("create Page draft request fingerprint: {error}"))
        })?;
        #[cfg(test)]
        super::page_drafts_test::transaction_test_hooks::after_create_insert(id).await;
        let page = Self::required_page_draft_on_conn(&tx, id).await?;
        tx.commit()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("create Page draft commit: {error}")))?;
        Ok(page)
    }

    /// Replace one complete draft snapshot if the caller still holds its version.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_page_draft(
        &self,
        id: &str,
        expected_version: i64,
        title: &str,
        content: &str,
        space: Option<&str>,
        workspace: Option<&str>,
    ) -> Result<PageDraftUpdateOutcome, WenlanError> {
        self.update_page_draft_impl(
            id,
            expected_version,
            title,
            content,
            space,
            workspace,
            false,
            None,
        )
        .await
    }

    /// Recognize an exact ambiguous retry, otherwise preserve version-conflict
    /// precedence, then validate and write the requested Space atomically.
    pub async fn update_page_draft_in_registered_space(
        &self,
        id: &str,
        expected_version: i64,
        title: &str,
        content: &str,
        space: Option<&str>,
    ) -> Result<PageDraftUpdateOutcome, WenlanError> {
        self.update_registered_page_draft(id, expected_version, title, content, space, None)
            .await
    }

    /// A member's save must target their own draft in the granted Space.
    pub async fn update_registered_page_draft(
        &self,
        id: &str,
        expected_version: i64,
        title: &str,
        content: &str,
        space: Option<&str>,
        member_id: Option<&str>,
    ) -> Result<PageDraftUpdateOutcome, WenlanError> {
        self.update_page_draft_impl(
            id,
            expected_version,
            title,
            content,
            space,
            space,
            true,
            member_id,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn update_page_draft_impl(
        &self,
        id: &str,
        expected_version: i64,
        title: &str,
        content: &str,
        space: Option<&str>,
        workspace: Option<&str>,
        validate_space: bool,
        member_id: Option<&str>,
    ) -> Result<PageDraftUpdateOutcome, WenlanError> {
        ensure_meaningful_draft_snapshot(title, content)?;
        let requested_space = if validate_space {
            space
                .map(str::trim)
                .filter(|space| !space.is_empty())
                .map(str::to_string)
        } else {
            space.map(str::to_string)
        };
        let requested_workspace = if validate_space {
            requested_space.clone()
        } else {
            workspace.map(str::to_string)
        };
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().await;
        let tx = conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(|error| WenlanError::VectorDb(format!("update Page draft begin: {error}")))?;

        let current = Self::required_page_draft_on_conn(&tx, id).await?;
        if current.status != "draft" {
            // Wire contract: only draft rows are findable as drafts. A queued
            // update racing after publish gets the structured 404, not a 422 —
            // the editor treats "draft not found" as the terminal answer.
            return Err(WenlanError::NotFound(format!("Page draft {id}")));
        }
        if let Some(member_id) = member_id {
            let scope = requested_space
                .clone()
                .map(ReadScope::Space)
                .ok_or_else(|| WenlanError::NotFound(format!("Page draft {id}")))?;
            if !Self::member_page_access_on(
                &tx,
                id,
                &scope,
                MemberPageTarget::OwnedDraft(member_id),
            )
            .await?
            {
                return Err(WenlanError::NotFound(format!("Page draft {id}")));
            }
        }
        // M1 read-collapse: the write below mirrors ONE resolved scope onto both
        // NOT NULL columns via the Option A ladder (workspace wins, else space,
        // else the reserved sentinel id), and `row_to_page` translates that
        // sentinel back to None. An exact retry must therefore compare against
        // that SAME resolved wire scope, not the raw (possibly-divergent)
        // requested columns -- otherwise a divergent-but-idempotent replay
        // (e.g. Some("work"), None, which stores space=workspace="work") misses
        // the fast-path and falls through to a spurious VersionConflict. Both
        // callers agree here: on the registered path requested_space ==
        // requested_workspace, so the ladder is a no-op. The filter drops the
        // sentinel id (not the word "unfiled", which is a legal user scope) so a
        // caller passing it aligns with the wire-hidden `current.space` (None).
        let requested_scope = requested_workspace
            .as_deref()
            .or(requested_space.as_deref())
            .filter(|s| *s != super::UNFILED_SPACE_ID);
        if expected_version.checked_add(1) == Some(current.version)
            && current.title == title
            && current.content == content
            && current.space.as_deref() == requested_scope
        {
            return Ok(PageDraftUpdateOutcome::Updated(current));
        }
        if current.version != expected_version {
            return Ok(PageDraftUpdateOutcome::VersionConflict {
                current_version: current.version,
            });
        }
        let normalized_space = if validate_space {
            Self::registered_page_draft_space_on_conn(&tx, requested_space.as_deref()).await?
        } else {
            requested_space
        };
        let normalized_workspace = if validate_space {
            normalized_space.clone()
        } else {
            requested_workspace
        };
        #[cfg(test)]
        if validate_space {
            super::page_drafts_test::transaction_test_hooks::after_space_validation(id).await;
        }
        // M1: mirror the resolved scope onto both NOT NULL columns via the Option A
        // ladder (workspace wins, else space, else the reserved sentinel id), so
        // an uncategorized draft update writes the sentinel instead of a NULL that
        // the NOT NULL constraint rejects. The idempotency/replay comparison above
        // reads translated (sentinel-hidden) values, so it is unaffected.
        let page_scope = normalized_workspace
            .as_deref()
            .or(normalized_space.as_deref())
            .unwrap_or(super::UNFILED_SPACE_ID);
        let affected = tx
            .execute(
                "UPDATE pages
                     SET title=?1, content=?2, space=?3, workspace=?3,
                         version=version+1, last_modified=?4
                     WHERE id=?5 AND status='draft' AND version=?6",
                libsql::params![title, content, page_scope, now, id, expected_version],
            )
            .await
            .map_err(|error| WenlanError::VectorDb(format!("update Page draft row: {error}")))?;
        if affected != 1 {
            return Err(WenlanError::Conflict(format!(
                "Page draft {id} changed during update"
            )));
        }
        let outcome =
            PageDraftUpdateOutcome::Updated(Self::required_page_draft_on_conn(&tx, id).await?);
        tx.commit()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("update Page draft commit: {error}")))?;
        Ok(outcome)
    }

    /// Delete a draft only when the version supplied by the client is current.
    pub async fn delete_page_draft(
        &self,
        id: &str,
        expected_version: i64,
    ) -> Result<PageDraftDeleteOutcome, WenlanError> {
        let conn = self.conn.lock().await;
        let tx = conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(|error| WenlanError::VectorDb(format!("delete Page draft begin: {error}")))?;
        let current = Self::required_page_draft_on_conn(&tx, id).await?;
        if current.status != "draft" {
            // Same wire contract as update: a discard racing after publish gets
            // the structured 404, which the editor treats as completed cleanup.
            return Err(WenlanError::NotFound(format!("Page draft {id}")));
        }
        if current.version != expected_version {
            return Ok(PageDraftDeleteOutcome::VersionConflict {
                current_version: current.version,
            });
        }
        let affected = tx
            .execute(
                "DELETE FROM pages WHERE id=?1 AND status='draft' AND version=?2",
                libsql::params![id, expected_version],
            )
            .await
            .map_err(|error| WenlanError::VectorDb(format!("delete Page draft row: {error}")))?;
        if affected != 1 {
            return Err(WenlanError::Conflict(format!(
                "Page draft {id} changed during delete"
            )));
        }
        tx.execute(
            "INSERT INTO page_draft_create_requests (page_id)
             VALUES (?1)
             ON CONFLICT(page_id) DO UPDATE SET
                title=NULL,
                content=NULL,
                space=NULL,
                workspace=NULL,
                owner_member_id=NULL",
            libsql::params![id],
        )
        .await
        .map_err(|error| {
            WenlanError::VectorDb(format!("scrub Page draft create request: {error}"))
        })?;
        tx.commit()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("delete Page draft commit: {error}")))?;
        Ok(PageDraftDeleteOutcome::Deleted)
    }

    /// Publish a draft as an active Page if the caller still holds its version.
    ///
    /// Editor contract (mirrored by `app/e2e/tauriMock/runtime.ts`): an exact retry
    /// of a publish that already landed replays the published Page while its
    /// publication version is current. Other version mismatches are a
    /// `VersionConflict`. An active Page in the same scope whose
    /// trimmed title matches case-insensitively blocks with `TitleConflict`.
    /// Finalizing accepts a title or body. Body-first notes derive a unique name
    /// from their first line; explicit title conflicts still block. It stamps
    /// the resolved title, flips `status` to active, re-derives `kind` from the
    /// one shared rule, bumps the version, and stamps `last_compiled` /
    /// `last_modified`. The page embedding is computed best-effort like every
    /// other page insert; the FTS reindex is the `pages_fts_update` trigger's
    /// job.
    pub async fn publish_page_draft(
        &self,
        id: &str,
        expected_version: i64,
    ) -> Result<PageDraftPublishOutcome, WenlanError> {
        self.publish_page_draft_by(id, expected_version, "publish")
            .await
    }

    /// [`Self::publish_page_draft`], with the history row naming who
    /// published: `"publish"` for the person here, or a team member's shared
    /// writer (`shared_person:<member>`) when a member publishes through the
    /// team server, so the page is shared as theirs.
    pub async fn publish_page_draft_by(
        &self,
        id: &str,
        expected_version: i64,
        edited_by: &str,
    ) -> Result<PageDraftPublishOutcome, WenlanError> {
        self.publish_page_draft_scoped(id, expected_version, edited_by, &ReadScope::Global, None)
            .await
    }

    /// Publish in the Space granted to a hosted writer. Scope, version, and
    /// the receipt for an exact retry are checked in the write transaction.
    pub async fn publish_page_draft_scoped(
        &self,
        id: &str,
        expected_version: i64,
        edited_by: &str,
        scope: &ReadScope,
        member_id: Option<&str>,
    ) -> Result<PageDraftPublishOutcome, WenlanError> {
        self.publish_page_draft_in(
            id,
            expected_version,
            edited_by,
            scope,
            member_id,
            member_id.is_some(),
        )
        .await
    }

    /// Publish a draft imported from a team share. Like a member's publish,
    /// its title is compared only with pages the share's members may see,
    /// and the library-wide link sweep is skipped. The version is stored as
    /// `edited_by`'s (the member who wrote it), never as the person's publish.
    pub(crate) async fn publish_shared_page_draft(
        &self,
        id: &str,
        expected_version: i64,
        edited_by: &str,
        scope: &ReadScope,
    ) -> Result<PageDraftPublishOutcome, WenlanError> {
        self.publish_page_draft_in(id, expected_version, edited_by, scope, None, true)
            .await
    }

    async fn publish_page_draft_in(
        &self,
        id: &str,
        expected_version: i64,
        edited_by: &str,
        scope: &ReadScope,
        member_id: Option<&str>,
        member_view: bool,
    ) -> Result<PageDraftPublishOutcome, WenlanError> {
        let member_scope = scope;
        // Snapshot outside the write transaction so the embedding compute
        // (slow on first call while the model loads) never holds it. Any
        // concurrent draft write bumps the version, so if the in-transaction
        // recheck still sees `expected_version` the snapshot's title and
        // content are exactly what gets published.
        let snapshot = {
            let conn = self.conn.lock().await;
            let page = Self::required_page_draft_on_conn(&conn, id).await?;
            Self::check_publish_access_on_conn(&conn, &page, scope, member_id).await?;
            page
        };
        let embedding_sql = if snapshot.status == "draft" && snapshot.version == expected_version {
            let embed_text = crate::pages::page_embedding_text(
                &initial_note_title(&snapshot.title, &snapshot.content),
                snapshot.summary.as_deref(),
                &snapshot.content,
            );
            match self.generate_embeddings(&[embed_text]) {
                Ok(vecs) if !vecs.is_empty() => Some(Self::vec_to_sql(&vecs[0])),
                Ok(_) => {
                    log::warn!("publish_page_draft: empty embedding result for {id}");
                    None
                }
                Err(e) => {
                    log::warn!("publish_page_draft: embedding failed for {id}: {e}");
                    None
                }
            }
        } else {
            None
        };

        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().await;
        let tx = conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(|error| WenlanError::VectorDb(format!("publish Page draft begin: {error}")))?;
        let current = Self::required_page_draft_on_conn(&tx, id).await?;
        Self::check_publish_access_on_conn(&tx, &current, scope, member_id).await?;
        if current.status == "active" && expected_version.checked_add(1) == Some(current.version) {
            // Older local publications used a dedicated history writer.
            // Older shared-person writes did not distinguish publish from edit.
            let mut receipts = tx
                .query(
                    "SELECT 1 FROM page_history WHERE page_id=?1 AND version=?2
                       AND (draft_published_by=?3 OR
                            (draft_published_by IS NULL AND edited_by='publish' AND ?3='publish'))",
                    libsql::params![id, current.version, edited_by],
                )
                .await
                .map_err(|e| WenlanError::VectorDb(format!("read draft publication: {e}")))?;
            if receipts
                .next()
                .await
                .map_err(|e| WenlanError::VectorDb(format!("draft publication receipt: {e}")))?
                .is_some()
            {
                return Ok(PageDraftPublishOutcome::Published(current));
            }
        }
        if current.version != expected_version {
            return Ok(PageDraftPublishOutcome::VersionConflict {
                current_version: current.version,
            });
        }
        ensure_draft(&current)?;
        ensure_meaningful_snapshot(&current.title, &current.content)?;
        let generated_title = current.title.trim().is_empty();
        let mut title = initial_note_title(&current.title, &current.content);
        // Same-scope title uniqueness among active Pages, compared on the
        // stored (sentinel-mirrored) scope column so unfiled matches unfiled.
        // `page_title_key` folds in Rust: the bundled SQLite lower() is
        // ASCII-only (no ICU), while the editor contract folds Unicode titles
        // too — the same reason migration 31 re-ran canonicalization in Rust.
        // The wikilink resolver folds through the same seam, so "conflicts
        // with" and "links to" agree on what counts as the same title.
        let scope = current
            .space
            .clone()
            .unwrap_or_else(|| super::UNFILED_SPACE_ID.to_string());
        let wanted = Self::page_title_key(&title);
        let mut rows = tx
            .query(
                "SELECT id, title FROM pages
                 WHERE id<>?1 AND status='active' AND space=?2",
                libsql::params![id, scope.as_str()],
            )
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("publish Page draft title check: {error}"))
            })?;
        let mut active = Vec::new();
        while let Some(row) = rows.next().await.map_err(|error| {
            WenlanError::VectorDb(format!("publish Page draft title row: {error}"))
        })? {
            let existing_page_id: String = row
                .get(0)
                .map_err(|error| WenlanError::VectorDb(format!("title conflict id: {error}")))?;
            let existing_page_title: String = row
                .get(1)
                .map_err(|error| WenlanError::VectorDb(format!("title conflict title: {error}")))?;
            active.push((existing_page_id, existing_page_title));
        }
        drop(rows);
        let mut conflict: Option<(String, String)> = None;
        let mut occupied_titles = std::collections::HashSet::new();
        for (existing_page_id, existing_page_title) in active {
            if member_view
                && !Self::member_page_access_on(
                    &tx,
                    &existing_page_id,
                    member_scope,
                    MemberPageTarget::Published,
                )
                .await?
            {
                // A member is never told this title is in use.
                continue;
            }
            let key = Self::page_title_key(&existing_page_title);
            occupied_titles.insert(key.clone());
            if key == wanted && !generated_title {
                conflict = Some((existing_page_id, existing_page_title));
                break;
            }
        }
        if generated_title {
            let base = title.clone();
            let mut suffix = 2;
            while occupied_titles.contains(&Self::page_title_key(&title)) {
                title = format!("{base} ({suffix})");
                suffix += 1;
            }
        }
        if let Some((existing_page_id, existing_page_title)) = conflict {
            return Ok(PageDraftPublishOutcome::TitleConflict {
                existing_page_id,
                existing_page_title,
                scope,
            });
        }

        let kind = crate::pages::page_kind_for(&title, &current.creation_kind, "active");
        // A person who publishes (a team member, `shared_person:<member>`) is
        // named in the changelog too, so the page reads as their edit, not
        // the AI's. The person here keeps the plain "publish" history row.
        let changelog = current
            .changelog
            .clone()
            .unwrap_or_else(|| "[]".to_string());
        let changelog = if crate::page_history::kind_of_edit(edited_by)
            == wenlan_types::responses::PageHistoryKind::PersonEdit
        {
            super::append_changelog_entry(
                &changelog,
                serde_json::json!({
                    "version": current.version + 1,
                    "at": chrono::Utc::now().timestamp(),
                    "edited_by": edited_by,
                }),
                20,
            )?
        } else {
            changelog
        };
        let publish = match &embedding_sql {
            Some(emb) => {
                tx.execute(
                    "UPDATE pages
                     SET title=?1, status='active', kind=?2, version=version+1,
                         last_compiled=?3, last_modified=?3, embedding=vector32(?4),
                         changelog=?7
                     WHERE id=?5 AND status='draft' AND version=?6",
                    libsql::params![
                        title.as_str(),
                        kind,
                        now.as_str(),
                        emb.as_str(),
                        id,
                        expected_version,
                        changelog.as_str()
                    ],
                )
                .await
            }
            None => {
                tx.execute(
                    "UPDATE pages
                     SET title=?1, status='active', kind=?2, version=version+1,
                         last_compiled=?3, last_modified=?3, changelog=?6
                     WHERE id=?4 AND status='draft' AND version=?5",
                    libsql::params![
                        title.as_str(),
                        kind,
                        now.as_str(),
                        id,
                        expected_version,
                        changelog.as_str()
                    ],
                )
                .await
            }
        };
        let affected = publish
            .map_err(|error| WenlanError::VectorDb(format!("publish Page draft row: {error}")))?;
        if affected != 1 {
            return Err(WenlanError::Conflict(format!(
                "Page draft {id} changed during publish"
            )));
        }
        // Every path that bumps `pages.version` appends its immutable history
        // row in the same transaction (`append_page_history` is the ONE site).
        Self::append_page_history(&tx, id, edited_by, chrono::Utc::now().timestamp())
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("publish Page draft history: {error}"))
            })?;
        tx.execute(
            "UPDATE page_history SET draft_published_by=?3 WHERE page_id=?1 AND version=?2",
            libsql::params![id, expected_version + 1, edited_by],
        )
        .await
        .map_err(|e| WenlanError::VectorDb(format!("record draft publication: {e}")))?;
        let outcome =
            PageDraftPublishOutcome::Published(Self::required_page_draft_on_conn(&tx, id).await?);
        tx.commit().await.map_err(|error| {
            WenlanError::VectorDb(format!("publish Page draft commit: {error}"))
        })?;
        drop(conn);
        if let PageDraftPublishOutcome::Published(page) = &outcome {
            // Wikilink upkeep, the same best-effort post-write as insert_page /
            // update_page_content: a stale link index is recoverable on the
            // next save and must not fail a durable publish.
            if let Err(e) = self.refresh_page_wikilinks(&page.id, &page.content).await {
                log::warn!(
                    "[publish_page_draft] wikilink refresh failed for {}: {e}",
                    page.id
                );
            }
            if !member_view {
                if let Err(e) = self.resolve_orphan_page_links().await {
                    log::warn!("[publish_page_draft] orphan link resolve failed: {e}");
                }
            }
        }
        Ok(outcome)
    }
}
