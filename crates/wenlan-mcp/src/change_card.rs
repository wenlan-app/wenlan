// SPDX-License-Identifier: Apache-2.0
//! What the card says about each change: the old and the new words, read from
//! Wenlan before and after the call, and what its Undo takes back.

use rmcp::model::CallToolResult;
use rmcp::service::Peer;
use rmcp::{ErrorData as McpError, RoleServer};
use wenlan_types::pages::Page;
use wenlan_types::receipt::{OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::text_change::text_changes;
use wenlan_types::undo::UndoStep;

use super::{url_encode_simple, TransportMode, WenlanMcpServer, OPTIONAL_LINE_DEADLINE};
use crate::client::WenlanError;
use crate::updated::{attach_card, UpdatedCard};

/// How a call left one page, for the word on the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PageCall {
    Rename,
    Space,
    Folder,
    PutBack,
}

impl WenlanMcpServer {
    /// Team connections write through their own paths and return no card.
    pub(super) fn draws_cards(&self) -> bool {
        self.team_library.is_none() && self.agent_identity.team_member().is_none()
    }

    /// A page as it stands, for the card alone: a slow or refused read leaves
    /// the card without its old and new words and never holds up the change.
    pub(super) async fn page_for_card(&self, id: &str, session: Option<&str>) -> Option<Page> {
        if !self.draws_cards() || id.trim().is_empty() {
            return None;
        }
        let client = self.session_client(session).await;
        let path = format!("/api/pages/{}", url_encode_simple(id));
        tokio::time::timeout(
            OPTIONAL_LINE_DEADLINE,
            client.get::<wenlan_types::responses::PageReadResponse>(&path),
        )
        .await
        .ok()?
        .ok()
        .map(|read| read.page.page)
    }

    /// The words of a memory, for the card that says it was replaced or forgotten.
    pub(super) async fn memory_for_card(&self, id: &str) -> Option<String> {
        if !self.draws_cards() || id.trim().is_empty() {
            return None;
        }
        let client = self.session_client(None).await;
        let path = format!("/api/memory/{}/whole", url_encode_simple(id));
        let read = tokio::time::timeout(
            OPTIONAL_LINE_DEADLINE,
            client.get::<wenlan_types::responses::MemoryWholeResponse>(&path),
        )
        .await
        .ok()?
        .ok()?;
        read.memory.map(|memory| memory.content)
    }

    /// The text of a skill, for the card that says what changed in it.
    pub(super) async fn skill_for_card(&self, name: &str) -> Option<String> {
        if !self.draws_cards() || self.transport != TransportMode::Stdio || name.is_empty() {
            return None;
        }
        let request = wenlan_types::held_skills::HeldSkillReadRequest {
            name: name.into(),
            file: None,
        };
        let read = self
            .client
            .post::<_, wenlan_types::held_skills::HeldSkillRead>(
                "/api/rules/personal/skills/read",
                &request,
            );
        let read = tokio::time::timeout(OPTIONAL_LINE_DEADLINE, read).await;
        Some(read.ok()?.ok()?.text)
    }

    /// Put `items` on the result's card. The reply's own text stays the only
    /// words the AI tool reads about it.
    pub(super) fn show_on_card(
        &self,
        result: &mut CallToolResult,
        items: Vec<UpdatedItem>,
    ) -> Result<(), McpError> {
        if !self.draws_cards() || items.is_empty() {
            return Ok(());
        }
        let card = UpdatedCard::new(items);
        attach_card(result, &card)?;
        self.offer_undo(result, &card);
        Ok(())
    }

    /// Give the card's Undo its key, where a press can reach this server.
    pub(super) fn offer_undo(&self, result: &mut CallToolResult, card: &UpdatedCard) {
        if self.transport != TransportMode::Stdio {
            return;
        }
        let steps: Vec<_> = card
            .items
            .iter()
            .filter_map(|item| Some((item.title.clone(), item.undo.clone()?)))
            .collect();
        self.card_links.add_undo(result, steps);
    }

    /// The old and new sentences of a page an AI tool wrote, and its undo. The
    /// person's own words, once asked for, are taken back on the page itself.
    pub(super) async fn describe_page_change(
        &self,
        item: &mut UpdatedItem,
        before: Option<Page>,
        session: Option<&str>,
        undoable: bool,
    ) {
        let Some(before) = before else { return };
        let Some(after) = self.page_for_card(&before.id, session).await else {
            return;
        };
        item.text = text_changes(&before.content, &after.content);
        if undoable && after.version > before.version {
            item.undo = Some(UndoStep::PageText {
                id: before.id,
                version: after.version,
                back_to: before.version,
            });
        }
    }

    /// The card for a call that moved, renamed or put back a page. Nothing
    /// that stayed the same is called a change.
    pub(super) async fn show_page_call(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        call: PageCall,
        before: Option<Page>,
        folder: Option<&str>,
    ) -> Result<(), McpError> {
        let Some(before) = before else { return Ok(()) };
        if result.is_error == Some(true) {
            let action = match call {
                PageCall::Rename => "renamed",
                PageCall::PutBack => "put back",
                PageCall::Space | PageCall::Folder => "moved",
            };
            let item = self.page_not_done(peer, before, action, "Nothing changed");
            return self.show_on_card(result, vec![item]);
        }
        let Some(after) = self.page_for_card(&before.id, None).await else {
            return Ok(());
        };
        let mut item = UpdatedItem::new(
            UpdatedKind::Page,
            after.title.clone(),
            self.updated_from(peer),
        );
        let id = before.id.clone();
        match call {
            PageCall::Rename => {
                if after.title == before.title {
                    return Ok(());
                }
                item.action = Some("renamed".into());
                item.said = Some(format!("Renamed from {}", before.title));
                item.undo = Some(UndoStep::PageTitle {
                    id,
                    version: after.version,
                    title: before.title,
                });
            }
            PageCall::Space => {
                if after.space == before.space {
                    return Ok(());
                }
                item.action = Some("moved".into());
                item.said = Some(match &after.space {
                    Some(space) => format!("Moved to {space}"),
                    None => "Moved out of its Space".into(),
                });
                item.undo = Some(UndoStep::PageSpace {
                    id,
                    version: after.version,
                    space: before.space,
                });
            }
            PageCall::Folder => {
                item.action = Some("moved".into());
                item.said = Some(match folder.map(str::trim).filter(|f| !f.is_empty()) {
                    Some(folder) => format!("Moved to {folder}"),
                    None => "Moved out of its folder".into(),
                });
            }
            PageCall::PutBack => {
                if after.version <= before.version {
                    return Ok(());
                }
                item.action = Some("put back".into());
                item.said = Some("Earlier version put back".into());
                item.text = text_changes(&before.content, &after.content);
                item.undo = Some(UndoStep::PageText {
                    id,
                    version: after.version,
                    back_to: before.version,
                });
            }
        }
        (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Page(&after.id));
        self.show_on_card(result, vec![item])
    }

    fn page_not_done(
        &self,
        peer: &Peer<RoleServer>,
        page: Page,
        action: &str,
        why: &str,
    ) -> UpdatedItem {
        let mut item = UpdatedItem::new(UpdatedKind::Page, page.title, self.updated_from(peer));
        item.action = Some(action.into());
        item.not_done = Some(why.into());
        (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Page(&page.id));
        item
    }

    /// `archived` is the version the archive wrote, when this call archived it.
    pub(super) fn show_archive(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        page: Option<Page>,
        archived: Option<i64>,
    ) -> Result<(), McpError> {
        let Some(page) = page else { return Ok(()) };
        let item = match archived {
            Some(version) => {
                let mut item =
                    UpdatedItem::new(UpdatedKind::Page, page.title, self.updated_from(peer));
                item.action = Some("archived".into());
                item.undo = Some(UndoStep::ArchivedPage {
                    id: page.id,
                    version,
                });
                item
            }
            None if result.is_error == Some(true) => {
                let why = if page.review_required {
                    "Locked"
                } else {
                    "May hold your writing"
                };
                self.page_not_done(peer, page, "archived", why)
            }
            None => return Ok(()),
        };
        self.show_on_card(result, vec![item])
    }

    pub(super) fn show_forgotten(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        id: String,
        content: Option<String>,
        restorable: bool,
    ) -> Result<(), McpError> {
        let title = content.as_deref().map_or_else(
            || "A memory".into(),
            wenlan_types::receipt::memory_title,
        );
        let mut item = UpdatedItem::new(UpdatedKind::Memory, title, self.updated_from(peer));
        item.action = Some("forgotten".into());
        item.undo = restorable.then_some(UndoStep::ForgottenMemory { id });
        self.show_on_card(result, vec![item])
    }

    pub(super) fn show_folder(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        name: &str,
        action: &str,
        said: Option<String>,
    ) -> Result<(), McpError> {
        let mut item = UpdatedItem::new(UpdatedKind::Folder, name, self.updated_from(peer));
        item.action = Some(action.into());
        item.said = said;
        if result.is_error == Some(true) {
            item.not_done = Some("Nothing changed".into());
        }
        self.show_on_card(result, vec![item])
    }

    /// Take back what one card's Undo names, last change first. The person's
    /// press is the only way here: the key is on the card alone.
    pub(super) async fn card_undo_impl(&self, key: &str) -> CallToolResult {
        use rmcp::model::ContentBlock;
        let Some(steps) = self.card_links.take_undo(key) else {
            return CallToolResult::error(vec![ContentBlock::text(
                "This card can't undo any more. Ask your AI tool to undo it.",
            )]);
        };
        let all = steps.len();
        let mut left = Vec::new();
        for (title, step) in steps.into_iter().rev() {
            if let Err(why) = self.undo_step(&step).await {
                left.push(((title, step), why));
            }
        }
        if left.is_empty() {
            return CallToolResult::success(vec![ContentBlock::text("Undone.")]);
        }
        let ((title, _), why) = &left[0];
        let title = wenlan_types::receipt::short_first_line(title, 40);
        let mut said = format!("“{title}” {why}");
        if left.len() > 1 {
            said = format!("{} were not undone. {said}", left.len());
        }
        if left.len() < all {
            said = format!("Undid {} of {all}. {said}", all - left.len());
        }
        // A press again tries only what is left.
        left.reverse();
        self.card_links
            .keep_undo(key, left.into_iter().map(|(step, _)| step).collect());
        CallToolResult::error(vec![ContentBlock::text(said)])
    }

    async fn undo_step(&self, step: &UndoStep) -> Result<(), &'static str> {
        use serde_json::json;
        let client = self.session_client(None).await;
        let page = |id: &str, what: &str| format!("/api/pages/{}/{what}", url_encode_simple(id));
        let (path, body) = match step {
            UndoStep::PageText {
                id,
                version,
                back_to,
            } => (
                page(id, "restore-version"),
                json!({ "version": back_to, "expected_version": version }),
            ),
            UndoStep::PageTitle { id, version, title } => (
                page(id, "rename"),
                json!({ "title": title, "expected_version": version }),
            ),
            UndoStep::PageSpace { id, version, space } => (
                page(id, "space"),
                json!({ "space": space, "expected_version": version }),
            ),
            UndoStep::ArchivedPage { id, version } => {
                (page(id, "restore"), json!({ "expected_version": version }))
            }
            UndoStep::ForgottenMemory { id } => (
                format!("/api/memory/restore/{}", url_encode_simple(id)),
                json!({}),
            ),
        };
        let reply: serde_json::Value = client.post(&path, &body).await.map_err(|error| {
            match error {
                WenlanError::Api {
                    reason: Some(reason),
                    ..
                } if reason.contains("title_taken") => "stayed: its old name is taken now.",
                WenlanError::Api { status: 409, .. } => "changed again since, so it stayed.",
                WenlanError::Api { status: 404, .. } => "is not there any more.",
                WenlanError::Api { .. } => "could not be undone here. Undo it in Wenlan.",
                _ => "was not undone: Wenlan did not answer.",
            }
        })?;
        let done = match step {
            UndoStep::ForgottenMemory { .. } => reply["restored"] == true,
            // The daemon can hold a put back for the person instead.
            UndoStep::PageText { .. } => {
                reply["write"]["gated"] != true
                    && reply["write"]["sentence_proposals"]
                        .as_array()
                        .is_none_or(Vec::is_empty)
            }
            _ => true,
        };
        done.then_some(())
            .ok_or("could not be undone here. Undo it in Wenlan.")
    }
}
