// SPDX-License-Identifier: Apache-2.0
//! What the card says about each change: the old and the new words, read from
//! Wenlan before and after the call, and what its Undo takes back.

use rmcp::model::CallToolResult;
use rmcp::service::Peer;
use rmcp::{ErrorData as McpError, RoleServer};
use serde_json::Value;
use wenlan_types::pages::Page;
use wenlan_types::personal_rules::{AiToolUndoRequest, PersonalRuleLayer, PersonalRulePlanChange};
use wenlan_types::receipt::{page_saved, OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::rulesync_skill::{AiToolWaitingSkill, SkillUndo};
use wenlan_types::steep::CheckedPage;
use wenlan_types::text_change::text_changes;
use wenlan_types::undo::{undo_code, ChangedPage, UndoStep};
use wenlan_types::untold::ToldRequest;
use wenlan_types::SavedPageChange;

use super::sentence_check_tool::this_chat;
use super::{held_changes, message_card, url_encode_simple, TransportMode, WenlanMcpServer};
use crate::card_click::{
    APART_UNDO_KEY_META_KEY, CARD_UNDO_KEY_META_KEY, EARLIER_UNDO_KEY_META_KEY,
};
use crate::client::WenlanError;
use crate::updated::{attach_card, CardNote, UpdatedCard};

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

/// Why a change is on the card that Wenlan never answered for.
pub(super) const UNSURE: &str = "It may or may not have happened";

/// Mark `item` as not done, as sure as Wenlan's answer was.
fn not_done(item: &mut UpdatedItem, note: Option<&CardNote>) {
    if matches!(note, Some(CardNote::Unsure)) {
        item.said = Some("No clear answer".into());
        item.not_done = Some(UNSURE.into());
    } else if matches!(note, Some(CardNote::FolderHalfDeleted)) {
        item.said = None;
        item.not_done = Some("The folder is still there, some of its pages may be archived".into());
    } else {
        item.said = None;
        item.not_done = Some("Nothing changed. Your AI tool can say why".into());
    }
}

/// The person said yes to `item`, and Wenlan never said whether it went on.
pub(super) fn may_have_happened(item: &mut UpdatedItem) {
    item.waiting = false;
    not_done(item, Some(&CardNote::Unsure));
}

/// What a page's history says the person asked, where Undo needs their word.
const UNDO_PRESSED: &str = "Undo, pressed on Wenlan's card";
const CHANGED_SINCE: &str = "changed again since, so it stayed.";

/// A skill whose recent saves Wenlan only takes back together.
const OLDER_SAVE_TOO: &str =
    "No Undo here: it would take back your earlier save too. Wenlan’s Skills page can do that.";

/// The card's extra words are worth this much waiting before a save.
pub(super) const CARD_READ_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

impl WenlanMcpServer {
    /// Team connections write through their own paths and return no card, and
    /// a terminal draws none.
    pub(super) fn draws_cards(&self) -> bool {
        !self.in_terminal
            && self.team_library.is_none()
            && self.agent_identity.team_member().is_none()
    }

    /// A page as it stands, for the card alone: a slow or refused read leaves
    /// the card without its old and new words.
    pub(super) async fn page_for_card(&self, id: &str, session: Option<&str>) -> Option<Page> {
        if !self.draws_cards() || id.trim().is_empty() {
            return None;
        }
        let client = self.session_client(session).await;
        let path = format!("/api/pages/{}", url_encode_simple(id));
        tokio::time::timeout(
            CARD_READ_DEADLINE,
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
            CARD_READ_DEADLINE,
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
        let read = tokio::time::timeout(CARD_READ_DEADLINE, read).await;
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
            // Claude Code hands the model only this part where there is one.
            if let Some(Value::Object(told)) = &mut result.structured_content {
                told.insert("show_changes".into(), message_card::NOT_SEEN_YET.into());
            }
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
        // The reply already says what is not known to have happened.
        let mut told = items.clone();
        told.retain(|item| item.not_done.is_none());
        if !told.is_empty() {
            let text = wenlan_types::receipt::format_updated_text(&UpdatedCard::new(told));
            result.content.push(rmcp::model::ContentBlock::text(text));
        }
        self.show_on_card(result, items)
    }

    /// One line for each place a rule change reaches, made or waiting.
    pub(super) fn rule_items(
        &self,
        changes: Vec<PersonalRulePlanChange>,
        applied: bool,
        undo: Option<AiToolUndoRequest>,
        from: &str,
    ) -> Vec<UpdatedItem> {
        let line = |change: PersonalRulePlanChange| {
            let mut item = UpdatedItem::new(
                UpdatedKind::Rule,
                crate::updated::personal_rule_layer_title(&change.layer),
                from,
            );
            let action = if change.before.is_empty() {
                "created"
            } else if change.after.is_empty() {
                "removed"
            } else {
                "updated"
            };
            item.action = Some(action.into());
            if !applied {
                item.open_line = self.client.answer_rule_line();
            } else if action != "removed" {
                let key = match &change.layer {
                    PersonalRuleLayer::Tool { tool } => Some(format!("tool-{tool}")),
                    PersonalRuleLayer::ReadWhenNeeded { name } => Some(format!("read-{name}")),
                    PersonalRuleLayer::Shared => {
                        crate::updated::shared_changed_heading(&change.before, &change.after)
                            .map(|heading| format!("shared-h:{heading}"))
                    }
                };
                if let Some(key) = key {
                    (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Rule(&key));
                }
            }
            item.set_rule_change(change.before, change.after, &change.diff);
            item.waiting = !applied;
            if applied {
                item.undo = undo.clone().map(UndoStep::Rules);
            }
            item
        };
        changes.into_iter().map(line).collect()
    }

    /// A skill the person said yes to after it had waited.
    pub(super) fn accepted_skill_item(
        &self,
        skill: &AiToolWaitingSkill,
        undo: Option<SkillUndo>,
        from: &str,
    ) -> UpdatedItem {
        let action = if skill.new_skill {
            "created"
        } else {
            "updated"
        };
        let mut item = wenlan_types::receipt::skill_saved(
            skill.name.clone(),
            Some(action),
            false,
            from,
            &self.client.opener(),
        );
        if let Some(file) = skill.files.iter().find(|file| !file.before.is_empty()) {
            item.text = text_changes(&file.before, &file.after);
        }
        item.saved_as = undo.iter().map(|undo| undo.code.clone()).collect();
        item.undo = undo.map(|undo| UndoStep::Skill {
            code: undo.code,
            saves: undo.saves,
            shown: 1,
            stays_in: None,
        });
        item
    }

    pub(super) fn attach_changes(
        &self,
        result: &mut CallToolResult,
        card: UpdatedCard,
    ) -> Result<(), McpError> {
        attach_card(result, &card)?;
        self.offer_undo(result, CARD_UNDO_KEY_META_KEY, &card.items);
        if let Some(earlier) = &card.earlier {
            // The last one is undone first, and this list starts with the newest.
            let items: Vec<_> = earlier.items.iter().rev().cloned().collect();
            self.offer_undo(result, EARLIER_UNDO_KEY_META_KEY, &items);
        }
        for (place, item) in card.apart.iter().enumerate() {
            let key = format!("{APART_UNDO_KEY_META_KEY}{place}");
            self.offer_undo(result, &key, std::slice::from_ref(item));
        }
        Ok(())
    }

    /// Give the card's Undo its key, where a press can reach this server.
    fn offer_undo(&self, result: &mut CallToolResult, meta_key: &str, items: &[UpdatedItem]) {
        if self.transport != TransportMode::Stdio {
            return;
        }
        let mut steps = Vec::new();
        let mut stay = Vec::new();
        let mut why = None;
        for item in items {
            match &item.undo {
                Some(undo) if undo.fits_the_card() => {
                    steps.push((item.title.clone(), undo.clone()));
                }
                _ if item.waiting || item.not_done.is_some() => {}
                undo => {
                    stay.push(item.title.clone());
                    why = undo.as_ref().map(|_| OLDER_SAVE_TOO);
                }
            }
        }
        self.card_links.add_undo(result, meta_key, steps, stay, why);
    }

    /// The old and new sentences of the page change that wrote `version`, and
    /// its undo; `persons` when it wrote what the person asked for in their own
    /// words. Somebody else may write between our reads: what they changed
    /// is never shown, or undone, as this change.
    pub(super) async fn describe_page_change(
        &self,
        item: &mut UpdatedItem,
        before: Option<Page>,
        session: Option<&str>,
        version: Option<i64>,
        persons: bool,
    ) {
        let (Some(before), Some(version)) = (before, version) else {
            return;
        };
        if before.version + 1 != version {
            return;
        }
        item.undo = Some(UndoStep::PageText {
            id: before.id.clone(),
            version,
            back_to: before.version,
            persons,
        });
        let after = self.page_for_card(&before.id, session).await;
        let Some(after) = after.filter(|after| after.version == version) else {
            return;
        };
        item.text = text_changes(&before.content, &after.content);
        item.page = Some(ChangedPage {
            id: before.id,
            texts: Some((before.content, after.content)),
        });
    }

    /// A page that Steep wrote, or that was kept as it is, on the one card of
    /// a message. Where each call draws its own card these tools have none.
    pub(super) async fn show_written_page(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        note: Option<CardNote>,
        session: Option<&str>,
    ) -> Result<(), McpError> {
        let Some(message) = &self.message_changes else {
            return Ok(());
        };
        if let Some(CardNote::Checked(pages)) = note {
            let mut items = Vec::new();
            // One it could only leave as it is has no change to show, and what
            // another chat's answer changed is not this one's: the line for
            // changes from elsewhere tells it.
            let ours = |page: &&CheckedPage| {
                page.changed + page.suggested > 0 && page.by.as_deref() == Some(this_chat())
            };
            for page in pages.iter().filter(ours) {
                if let Some(since) = message.checked_since(page) {
                    items.push(self.checked_item(peer, page, since, session).await);
                }
            }
            return self.show_on_card(result, items);
        }
        let Some(CardNote::Page {
            page_id,
            title,
            change,
            version,
            held,
            ..
        }) = note
        else {
            return Ok(());
        };
        let now = self.page_for_card(&page_id, session).await;
        let title = title
            .or_else(|| now.as_ref().map(|page| page.title.clone()))
            .unwrap_or_else(|| "A page".into());
        let waiting = change == SavedPageChange::Proposal;
        let mut item = page_saved(
            &page_id,
            title,
            match change {
                SavedPageChange::New => Some("created"),
                SavedPageChange::Updated => Some("updated"),
                SavedPageChange::Proposal => None,
            },
            now.as_ref()
                .filter(|_| change == SavedPageChange::New)
                .and_then(|page| page.space.as_ref())
                .map(|space| format!("Space: {space}")),
            waiting,
            self.updated_from(peer),
            &self.client.opener(),
        );
        if let (Some(version), false) = (version, waiting) {
            item.wrote = vec![(page_id.clone(), version)];
            item.left_out = left_out(held.0, held.1);
            if change == SavedPageChange::Updated {
                // Steep names the page only once it wrote it, so the words
                // before come from the page's history.
                let before = match now {
                    Some(page) => self.page_at_version(page, version - 1, session).await,
                    None => None,
                };
                self.describe_page_change(&mut item, before, session, Some(version), false)
                    .await;
            } else if now
                .as_ref()
                .is_none_or(|page| page.creation_kind != "original")
            {
                // The daemon's undo of an added page takes no kept one.
                item.undo = Some(UndoStep::AddedPage {
                    id: page_id.clone(),
                    version,
                });
            }
        }
        item.page.get_or_insert(ChangedPage {
            id: page_id,
            texts: None,
        });
        self.show_on_card(result, vec![item])
    }

    /// A page whose sentences Steep's check corrected after version `since`, or
    /// left a suggestion on.
    async fn checked_item(
        &self,
        peer: &Peer<RoleServer>,
        page: &CheckedPage,
        since: i64,
        session: Option<&str>,
    ) -> UpdatedItem {
        let id = &page.page_id;
        let made = page.version > since;
        let mut item = page_saved(
            id,
            &page.title,
            made.then_some("updated"),
            None,
            !made,
            self.updated_from(peer),
            &self.client.opener(),
        );
        let mut texts = None;
        if made {
            item.left_out = left_out(page.suggested, 0);
            item.wrote = (since + 1..=page.version)
                .map(|version| (id.clone(), version))
                .collect();
            item.undo = Some(UndoStep::PageText {
                id: id.clone(),
                version: page.version,
                back_to: since,
                persons: !page.own.is_empty(),
            });
            if let Some(now) = self.page_for_card(id, session).await {
                let then = self.page_at_version(now.clone(), since, session).await;
                let left = self.page_at_version(now, page.version, session).await;
                texts = then
                    .zip(left)
                    .map(|(then, left)| (then.content, left.content));
            }
        }
        item.text = texts.as_ref().and_then(|(old, new)| text_changes(old, new));
        item.page = Some(ChangedPage {
            id: id.clone(),
            texts,
        });
        item
    }

    /// `page` as it stood at `version`, while its history has that text.
    async fn page_at_version(
        &self,
        mut page: Page,
        version: i64,
        session: Option<&str>,
    ) -> Option<Page> {
        #[derive(serde::Deserialize)]
        struct Then {
            version: i64,
            text: String,
        }
        let client = self.session_client(session).await;
        let path = format!(
            "/api/pages/{}/revisions?include=text&version={version}",
            url_encode_simple(&page.id)
        );
        let read = tokio::time::timeout(CARD_READ_DEADLINE, client.get::<Then>(&path)).await;
        let then = read.ok()?.ok()?;
        (page.version, page.content) = (then.version, then.text);
        Some(page)
    }

    /// The card for a call on page `id` that moved, renamed, archived or put
    /// it back, or tried to. `note` is what Wenlan answered; without one the
    /// call changed nothing. `before` only adds words.
    pub(super) async fn show_page_call(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        id: &str,
        action: &str,
        before: Option<Page>,
        note: Option<CardNote>,
    ) -> Result<(), McpError> {
        if matches!(note, Some(CardNote::SaidNo)) {
            return Ok(());
        }
        let title = before
            .as_ref()
            .map_or_else(|| "A page".into(), |page| page.title.clone());
        let mut item = UpdatedItem::new(UpdatedKind::Page, title, self.updated_from(peer));
        item.action = Some(action.into());
        item.page = Some(ChangedPage {
            id: id.to_owned(),
            texts: None,
        });
        (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Page(id));
        if result.is_error == Some(true) {
            not_done(&mut item, note.as_ref());
            if matches!(note, Some(CardNote::NotArchived)) {
                item.not_done = Some(
                    before
                        .as_ref()
                        .map_or("Only you can", only_the_persons)
                        .into(),
                );
            }
            return self.show_on_card(result, vec![item]);
        }
        // An undo goes back to what this very call found.
        let found = |version: i64| before.as_ref().filter(|page| page.version + 1 == version);
        let id = id.to_owned();
        match note {
            Some(CardNote::Renamed {
                title,
                version,
                links_waiting,
            }) => {
                if let Some(before) = &before {
                    if before.title == title {
                        return Ok(());
                    }
                    item.said = Some(format!("Renamed from {}", before.title));
                }
                item.undo = found(version).map(|page| UndoStep::PageTitle {
                    id,
                    version,
                    title: page.title.clone(),
                });
                item.title = title;
                item.left_out = match links_waiting {
                    0 => None,
                    1 => Some("1 page that links here waits for your OK".into()),
                    n => Some(format!("{n} pages that link here wait for your OK")),
                };
            }
            Some(CardNote::MovedToSpace { space, version }) => {
                if before.as_ref().is_some_and(|page| page.space == space) {
                    return Ok(());
                }
                item.said = Some(match &space {
                    Some(space) => format!("Moved to {space}"),
                    None => "Moved out of its Space".into(),
                });
                item.undo = found(version).map(|page| UndoStep::PageSpace {
                    id,
                    version,
                    space: page.space.clone(),
                });
            }
            Some(CardNote::MovedToFolder {
                folder,
                storage_path,
                back_to,
            }) => {
                item.undo = Some(UndoStep::MovedPage {
                    id,
                    storage_path,
                    folder: back_to,
                });
                item.said = Some(match folder.trim() {
                    "" => "Moved out of its folder".into(),
                    folder => format!("Moved to {folder}"),
                });
            }
            Some(CardNote::PutBack {
                version,
                waits,
                persons,
                held,
            }) => {
                if waits {
                    item.waiting = true;
                } else {
                    item.said = Some("Earlier version put back".into());
                    item.left_out = left_out(held.0, held.1);
                    self.describe_page_change(&mut item, before, None, version, persons)
                        .await;
                }
            }
            Some(CardNote::Archived { version }) => {
                (item.open_url, item.open_line) = (None, None);
                item.undo = Some(UndoStep::ArchivedPage { id, version });
            }
            _ => return Ok(()),
        }
        self.show_on_card(result, vec![item])
    }

    /// A new page whose save Wenlan never answered for: it may exist.
    pub(super) fn show_unsure_page(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        title: &str,
    ) -> Result<(), McpError> {
        let mut item = UpdatedItem::new(UpdatedKind::Page, title, self.updated_from(peer));
        item.action = Some("created".into());
        not_done(&mut item, Some(&CardNote::Unsure));
        self.show_on_card(result, vec![item])
    }

    pub(super) fn show_forgotten(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        id: String,
        content: Option<String>,
        note: Option<CardNote>,
    ) -> Result<(), McpError> {
        let title = content
            .as_deref()
            .map_or_else(|| "A memory".into(), wenlan_types::receipt::memory_title);
        let mut item = UpdatedItem::new(UpdatedKind::Memory, title, self.updated_from(peer));
        item.action = Some("forgotten".into());
        match note {
            Some(CardNote::Forgotten { version }) => {
                item.undo = version.map(|version| UndoStep::ForgottenMemory { id, version });
            }
            note if result.is_error == Some(true) => not_done(&mut item, note.as_ref()),
            _ => return Ok(()),
        }
        self.show_on_card(result, vec![item])
    }

    pub(super) fn show_folder(
        &self,
        peer: &Peer<RoleServer>,
        result: &mut CallToolResult,
        name: &str,
        action: &str,
        was: Option<&str>,
        note: Option<CardNote>,
    ) -> Result<(), McpError> {
        if matches!(note, Some(CardNote::SaidNo)) {
            return Ok(());
        }
        let mut item = UpdatedItem::new(UpdatedKind::Folder, name, self.updated_from(peer));
        item.action = Some(action.into());
        item.said = was.map(|was| format!("Renamed from {was}"));
        if result.is_error == Some(true) {
            not_done(&mut item, note.as_ref());
            return self.show_on_card(result, vec![item]);
        }
        match note {
            Some(CardNote::FolderDeleted { archived, pages }) => {
                item.wrote = pages;
                item.said = match archived {
                    0 => None,
                    1 => Some("Folder removed, 1 page archived".into()),
                    n => Some(format!("Folder removed, {n} pages archived")),
                };
            }
            Some(CardNote::FolderCreated { path }) => {
                item.undo = Some(UndoStep::CreatedFolder { path });
            }
            Some(CardNote::FolderRenamed { path }) => {
                item.undo = was.map(|was| UndoStep::RenamedFolder {
                    path,
                    name: was.to_owned(),
                });
            }
            _ => {}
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
        let mut taken_back = Vec::new();
        // Taking back a later change to a page gives it a new version, which
        // an earlier change of the same card then starts from.
        let mut moved = std::collections::HashMap::<String, (i64, i64)>::new();
        // One rule change that reached two places is two lines and one undo.
        // Other equal steps are changes made twice, such as a page moved back
        // and forth, and each is undone.
        let mut tried = Vec::<(UndoStep, Result<(), &'static str>)>::new();
        for (title, step) in steps.into_iter().rev() {
            if let Some((_, went)) = tried
                .iter()
                .find(|(known, _)| matches!(step, UndoStep::Rules(_)) && *known == step)
            {
                if let Err(why) = went {
                    left.push((title, *why));
                }
                continue;
            }
            let asked = step.clone();
            let before = step.version_before();
            let step = match step.page().and_then(|(id, version)| {
                let (was, now) = moved.get(id)?;
                (*was == version).then_some(*now)
            }) {
                Some(now) => step.at_version(now),
                None => step,
            };
            let went = self.undo_step(&step).await;
            tried.push((asked, went.map(|_| ())));
            match went {
                Ok(now) => {
                    if let (UndoStep::AddedPage { id, .. }, Some(now)) = (&step, now) {
                        taken_back.push(undo_code("page", id, now));
                    }
                    if let (Some((id, _)), Some(before), Some(now)) = (step.page(), before, now) {
                        moved.insert(id.to_owned(), (before, now));
                    }
                }
                Err(why) => left.push((title, why)),
            }
        }
        // Archiving a page the person just took back is their doing, not news.
        if !taken_back.is_empty() {
            let told = ToldRequest {
                until: None,
                codes: taken_back,
            };
            let _ = tokio::time::timeout(CARD_READ_DEADLINE, self.tell(told)).await;
        }
        if left.is_empty() {
            let said = match &tried[..] {
                [(
                    UndoStep::Skill {
                        stays_in: Some(tool),
                        ..
                    },
                    _,
                )] => format!("Undone. {tool} keeps its own edit."),
                _ => "Undone.".to_owned(),
            };
            return CallToolResult::success(vec![ContentBlock::text(said)]);
        }
        let (title, why) = &left[0];
        let title = wenlan_types::receipt::short_first_line(title, 40);
        let mut said = format!("“{title}” {why}");
        if left.len() > 1 {
            said = format!("{} were not undone. {said}", left.len());
        }
        if left.len() < all {
            said = format!("Undid {} of {all}. {said}", all - left.len());
        }
        CallToolResult::error(vec![ContentBlock::text(said)])
    }

    /// The page's version afterwards, where there is one.
    async fn undo_step(&self, step: &UndoStep) -> Result<Option<i64>, &'static str> {
        use wenlan_types::requests::{
            DeleteKnowledgeFolderRequest, MovePageRequest, RenameKnowledgeFolderRequest,
            RenamePageRequest, RestorePageRequest, RestorePageVersionRequest, SetPageSpaceRequest,
        };
        use wenlan_types::responses::{
            DeleteKnowledgeFolderResponse, ForgetMemoryResponse, MemoryWholeResponse,
            MovePageResponse, PageRemovalResponse, RenameKnowledgeFolderResponse,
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
                persons,
            } => client
                .post(
                    &page(id, "restore-version"),
                    &RestorePageVersionRequest {
                        version: *back_to,
                        expected_version: *version,
                        person_asked: persons.then(|| UNDO_PRESSED.into()),
                    },
                )
                .await
                // The daemon can hold a put back for the person instead.
                .map(|reply: RestorePageVersionResponse| {
                    use wenlan_types::responses::PageWriteOutcome as Outcome;
                    let refused = matches!(
                        reply.write.write_outcome,
                        Some(Outcome::Refused | Outcome::Contended)
                    );
                    (!refused && !reply.write.gated && held_changes(&reply.write) == (0, 0))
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
            UndoStep::AddedPage { id, version } => client
                .delete(&format!(
                    "/api/pages/{}?added_version={version}",
                    url_encode_simple(id)
                ))
                .await
                .map(|reply: PageRemovalResponse| Some(reply.version)),
            UndoStep::MovedPage {
                id,
                storage_path,
                folder,
            } => client
                .post(
                    &page(id, "move"),
                    &MovePageRequest {
                        expected_storage_path: storage_path.clone(),
                        folder_path: folder.clone(),
                        operation_id: format!("undo-{:032x}", rand::random::<u128>()),
                    },
                )
                .await
                .map(|_: MovePageResponse| Some(None)),
            UndoStep::SavedMemory { id, content } => {
                let id = url_encode_simple(id);
                let now = client
                    .get::<MemoryWholeResponse>(&format!("/api/memory/{id}/whole"))
                    .await
                    .map(|read| read.memory);
                match now {
                    // Confirmed since, it may be a rule by now, which
                    // forgetting the memory would leave behind.
                    Ok(Some(now)) if !now.confirmed && now.content.trim() == content.trim() => {
                        client
                            .delete(&format!("/api/memory/delete/{id}"))
                            .await
                            .map(|reply: ForgetMemoryResponse| {
                                (reply.deleted && reply.restorable).then_some(None)
                            })
                    }
                    Ok(_) => return Err(CHANGED_SINCE),
                    Err(error) => Err(error),
                }
            }
            UndoStep::SavedRule { id, .. } => client
                .post(
                    &format!("/api/skills/rules/{id}/remove"),
                    &wenlan_types::RemoveRuleRequest {
                        person_asked: UNDO_PRESSED.into(),
                    },
                )
                .await
                .map(|reply: wenlan_types::RemoveRuleResponse| {
                    (reply.status == wenlan_types::SavedRuleStatus::Removed).then_some(None)
                }),
            UndoStep::RemovedRule { text, was } => client
                .post(
                    "/api/skills/rules",
                    &wenlan_types::SaveRuleRequest {
                        text: text.clone(),
                        kind: Some(was.kind),
                        space: (!was.space_name.is_empty()).then(|| was.space_name.clone()),
                        every_space: was.space_name.is_empty(),
                        // A rule is saved only with its words in the ask.
                        person_asked: format!("{UNDO_PRESSED}. {text}"),
                    },
                )
                .await
                .map(|reply: wenlan_types::SaveRuleResponse| {
                    (reply.status == wenlan_types::SavedRuleStatus::Saved).then_some(None)
                }),
            UndoStep::CreatedFolder { path } => {
                let request = DeleteKnowledgeFolderRequest {
                    path: path.clone(),
                    archive_pages: false,
                    yes: None,
                };
                match client.post("/api/knowledge/folders/delete", &request).await {
                    Err(WenlanError::Api { status: 409, .. }) => {
                        return Err("has pages in it now, so it stayed.")
                    }
                    done => done.map(|_: DeleteKnowledgeFolderResponse| Some(None)),
                }
            }
            UndoStep::RenamedFolder { path, name } => client
                .post(
                    "/api/knowledge/folders/rename",
                    &RenameKnowledgeFolderRequest {
                        path: path.clone(),
                        name: name.clone(),
                    },
                )
                .await
                .map(|_: RenameKnowledgeFolderResponse| Some(None)),
            UndoStep::Rules(request) => self
                .relay_undo(request)
                .await
                .map(|undone| undone.then_some(None)),
            UndoStep::Skill { code, .. } => self
                .relay_undo(&AiToolUndoRequest::Skill { code: code.clone() })
                .await
                .map(|undone| undone.then_some(None)),
        };
        match undone {
            Ok(Some(version)) => Ok(version),
            Ok(None) => Err("could not be undone here. Undo it in Wenlan."),
            Err(WenlanError::Api {
                reason: Some(reason),
                ..
            }) if reason.contains("title_taken") => Err("stayed: its old name is taken now."),
            Err(WenlanError::Api {
                reason: Some(reason),
                ..
            }) if reason.contains("needs_person_asked") => {
                Err("holds your own words, so it stayed. Put the earlier version back on the page.")
            }
            Err(WenlanError::Api { status: 409, .. }) => Err(CHANGED_SINCE),
            Err(WenlanError::Api { status: 404, .. }) => Err("is not there any more."),
            Err(WenlanError::Api {
                status: 400..=407 | 410..=499,
                ..
            }) => Err("could not be undone here. Undo it in Wenlan."),
            Err(_) => Err("may not be undone: Wenlan gave no clear answer."),
        }
    }
}
