// SPDX-License-Identifier: Apache-2.0
//! What the card says about each change: the old and the new words, read from
//! Wenlan before and after the call, and what its Undo takes back.

use rmcp::model::CallToolResult;
use rmcp::service::Peer;
use rmcp::{ErrorData as McpError, RoleServer};
use wenlan_types::pages::Page;
use wenlan_types::receipt::{OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::text_change::text_changes;
use wenlan_types::undo::{ChangedPage, UndoStep};

use super::{
    held_changes, message_card, url_encode_simple, TransportMode, WenlanMcpServer,
    OPTIONAL_LINE_DEADLINE,
};
use crate::client::WenlanError;
use crate::updated::{attach_card, CardNote, UpdatedCard};

/// How a call left one page, for the word on the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PageCall {
    Rename { links_waiting: u32 },
    Space,
    Folder,
    PutBack,
}

/// What a write kept back from the person's own sentences, as the card says it.
pub(super) fn left_out(waiting: usize, dropped: usize) -> Option<String> {
    let said = [
        (waiting, "waits for your OK", "wait for your OK"),
        (
            dropped,
            "to your own words not made",
            "to your own words not made",
        ),
    ]
    .into_iter()
    .filter(|(count, ..)| *count > 0)
    .map(|(count, one, many)| match count {
        1 => format!("1 change {one}"),
        _ => format!("{count} changes {many}"),
    })
    .collect::<Vec<_>>()
    .join(", ");
    (!said.is_empty()).then_some(said)
}

/// Why an AI tool may not archive `page`, as far as the page itself tells.
fn only_the_persons(page: &Page) -> &'static str {
    if page.review_required {
        "It is locked"
    } else if page.user_edited || page.human_edited_at.is_some() {
        "You edited it"
    } else if page.creation_kind == "original" {
        "You brought it in"
    } else {
        "Only you can"
    }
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
        if let Some(message) = &self.message_changes {
            message.add(items);
            result
                .content
                .push(rmcp::model::ContentBlock::text(message_card::NOT_SEEN_YET));
            return Ok(());
        }
        self.attach_changes(result, UpdatedCard::new(items))
    }

    /// The same, for a tool whose reply also carries the plain receipt.
    pub(super) fn show_receipt(
        &self,
        result: &mut CallToolResult,
        items: Vec<UpdatedItem>,
    ) -> Result<(), McpError> {
        if items.is_empty() {
            return Ok(());
        }
        let text = wenlan_types::receipt::format_updated_text(&UpdatedCard::new(items.clone()));
        result.content.push(rmcp::model::ContentBlock::text(text));
        self.show_on_card(result, items)
    }

    pub(super) fn attach_changes(
        &self,
        result: &mut CallToolResult,
        card: UpdatedCard,
    ) -> Result<(), McpError> {
        attach_card(result, &card)?;
        self.offer_undo(result, &card);
        Ok(())
    }

    /// Give the card's Undo its key, where a press can reach this server.
    fn offer_undo(&self, result: &mut CallToolResult, card: &UpdatedCard) {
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
        item.page = Some(ChangedPage {
            id: before.id.clone(),
            texts: Some((before.content, after.content)),
        });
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
                PageCall::Rename { .. } => "renamed",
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
        item.page = Some(ChangedPage {
            id: id.clone(),
            texts: None,
        });
        match call {
            PageCall::Rename { links_waiting } => {
                if after.title == before.title {
                    return Ok(());
                }
                item.action = Some("renamed".into());
                item.said = Some(format!("Renamed from {}", before.title));
                item.left_out = match links_waiting {
                    0 => None,
                    1 => Some("1 page that links here waits for your OK".into()),
                    n => Some(format!("{n} pages that link here wait for your OK")),
                };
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
                item.page = Some(ChangedPage {
                    id: id.clone(),
                    texts: Some((before.content, after.content.clone())),
                });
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
        item.page = Some(ChangedPage {
            id: page.id.clone(),
            texts: None,
        });
        item.action = Some(action.into());
        item.not_done = Some(why.into());
        (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Page(&page.id));
        item
    }

    pub(super) fn show_archive(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        page: Option<Page>,
        note: Option<CardNote>,
    ) -> Result<(), McpError> {
        let Some(page) = page else { return Ok(()) };
        let item = match note {
            Some(CardNote::Archived { version }) => {
                let mut item =
                    UpdatedItem::new(UpdatedKind::Page, page.title, self.updated_from(peer));
                item.action = Some("archived".into());
                item.page = Some(ChangedPage {
                    id: page.id.clone(),
                    texts: None,
                });
                item.undo = Some(UndoStep::ArchivedPage {
                    id: page.id,
                    version,
                });
                item
            }
            Some(CardNote::NotArchived) => {
                let why = only_the_persons(&page);
                self.page_not_done(peer, page, "archived", why)
            }
            _ => return Ok(()),
        };
        self.show_on_card(result, vec![item])
    }

    pub(super) fn show_forgotten(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        id: String,
        content: Option<String>,
        forgotten: Option<i64>,
    ) -> Result<(), McpError> {
        let title = content
            .as_deref()
            .map_or_else(|| "A memory".into(), wenlan_types::receipt::memory_title);
        let mut item = UpdatedItem::new(UpdatedKind::Memory, title, self.updated_from(peer));
        item.action = Some("forgotten".into());
        item.undo = forgotten.map(|version| UndoStep::ForgottenMemory { id, version });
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
        // Taking back a later change to a page gives it a new version, which
        // an earlier change of the same card then starts from.
        let mut moved = std::collections::HashMap::<String, (i64, i64)>::new();
        for (title, step) in steps.into_iter().rev() {
            let step = match step.page().and_then(|(id, version)| {
                let (was, now) = moved.get(id)?;
                (*was == version).then_some(*now)
            }) {
                Some(now) => step.at_version(now),
                None => step,
            };
            let before = step.version_before();
            match self.undo_step(&step).await {
                Ok(now) => {
                    if let (Some((id, _)), Some(before), Some(now)) = (step.page(), before, now) {
                        moved.insert(id.to_owned(), (before, now));
                    }
                }
                Err(why) => left.push(((title, step), why)),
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

    /// The page's version afterwards, where there is one.
    async fn undo_step(&self, step: &UndoStep) -> Result<Option<i64>, &'static str> {
        use wenlan_types::requests::{
            RenamePageRequest, RestorePageRequest, RestorePageVersionRequest, SetPageSpaceRequest,
        };
        use wenlan_types::responses::{
            RenamePageResponse, RestoreMemoryResponse, RestorePageResponse,
            RestorePageVersionResponse, SetPageSpaceResponse,
        };
        let client = self.session_client(None).await;
        let page = |id: &str, what: &str| format!("/api/pages/{}/{what}", url_encode_simple(id));
        let undone = match step {
            UndoStep::PageText {
                id,
                version,
                back_to,
            } => client
                .post(
                    &page(id, "restore-version"),
                    &RestorePageVersionRequest {
                        version: *back_to,
                        expected_version: *version,
                        person_asked: None,
                    },
                )
                .await
                // The daemon can hold a put back for the person instead.
                .map(|reply: RestorePageVersionResponse| {
                    (!reply.write.gated && held_changes(&reply.write) == (0, 0))
                        .then_some(reply.write.version)
                }),
            UndoStep::PageTitle { id, version, title } => client
                .post(
                    &page(id, "rename"),
                    &RenamePageRequest {
                        title: title.clone(),
                        expected_version: *version,
                    },
                )
                .await
                .map(|reply: RenamePageResponse| Some(Some(reply.version))),
            UndoStep::PageSpace { id, version, space } => client
                .post(
                    &page(id, "space"),
                    &SetPageSpaceRequest {
                        space: space.clone(),
                        expected_version: *version,
                    },
                )
                .await
                .map(|reply: SetPageSpaceResponse| Some(Some(reply.version))),
            UndoStep::ArchivedPage { id, version } => client
                .post(
                    &page(id, "restore"),
                    &RestorePageRequest {
                        expected_version: *version,
                        title: None,
                    },
                )
                .await
                .map(|reply: RestorePageResponse| Some(Some(reply.version))),
            UndoStep::ForgottenMemory { id, version } => client
                .post_empty(&format!(
                    "/api/memory/restore/{}?forgotten_version={version}",
                    url_encode_simple(id)
                ))
                .await
                .map(|reply: RestoreMemoryResponse| reply.restored.then_some(None)),
        };
        match undone {
            Ok(Some(version)) => Ok(version),
            Ok(None) => Err("could not be undone here. Undo it in Wenlan."),
            Err(WenlanError::Api {
                reason: Some(reason),
                ..
            }) if reason.contains("title_taken") => Err("stayed: its old name is taken now."),
            Err(WenlanError::Api { status: 409, .. }) => Err("changed again since, so it stayed."),
            Err(WenlanError::Api { status: 404, .. }) => Err("is not there any more."),
            Err(WenlanError::Api { .. }) => Err("could not be undone here. Undo it in Wenlan."),
            Err(_) => Err("may not be undone: Wenlan gave no clear answer."),
        }
    }
}
