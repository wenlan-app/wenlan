// SPDX-License-Identifier: Apache-2.0
//! One card for everything a message changed.
//!
//! A tool either has a card or it has none, whatever a call did, so one card
//! per message needs one call that draws it: the tools that change something
//! note it here, and `show_changes` shows what was noted since the last card.
//! The card is made from what Wenlan did, never from what the AI says it did.
//!
//! Only where one connection is one chat and the app draws cards: Claude Code
//! inside the Claude app. Everywhere else each call keeps its own card, since
//! two chats on one connection would end up on each other's.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use wenlan_types::receipt::{UpdatedCard, UpdatedItem};
use wenlan_types::steep::CheckedPage;
use wenlan_types::text_change::text_changes;
use wenlan_types::undo::UndoStep;

use super::change_card::UNSURE;

pub const SHOW_CHANGES_TOOL_NAME: &str = "show_changes";

/// After each change. The wording was tried on 12 chats (2026-12-28): Claude
/// asked for the card once, after its last change, in all of them.
pub(super) const NOT_SEEN_YET: &str =
    "The person has not seen this yet. After your last change, call show_changes once.";
/// After a yes that the card has no line for.
pub(super) const TOLD_IN_THE_BOX: &str =
    "The person saw this in the question box. It needs no show_changes.";
/// After a change to About you, which the AI tool tells in its own line
/// (UX-YOU-2).
pub(super) const TOLD_IN_A_LINE: &str = "Say `told` in one line. This needs no show_changes.";
pub(super) const INSTRUCTION: &str = " After your last Wenlan change for a message, call show_changes once: it shows the person what changed.";

/// A line the card does not carry, such as the Space a first save made
/// (UX-CLI-5). The AI tool is always told to say it: without that, Codex saved
/// and never named the new Space (tried 2026-12-30).
pub(super) fn beside_the_card(line: String, one_card: bool) -> String {
    if one_card {
        format!("{line} The card does not show this, so say it in one line.")
    } else {
        format!("{line}\ntell_user: also say this in one line, with the way to take it back.")
    }
}

/// Does the app that started this server draw cards, with one server per
/// chat? Claude Code tells its MCP servers where it runs itself.
pub fn draws_one_card(entrypoint: Option<&str>) -> bool {
    entrypoint == Some("claude-desktop")
}

/// Claude Code in a terminal, or run by a script.
pub fn is_terminal(entrypoint: Option<&str>) -> bool {
    matches!(entrypoint, Some("cli" | "sdk-cli"))
}

/// What this chat changed since its last card.
#[derive(Clone, Default)]
pub(super) struct MessageChanges(
    Arc<Mutex<Vec<UpdatedItem>>>,
    /// The version Steep's check told last, by page and the version it started from.
    Arc<Mutex<HashMap<(String, i64), i64>>>,
    /// The pages this chat added.
    Arc<Mutex<HashSet<String>>>,
);

impl MessageChanges {
    pub(super) fn add(&self, items: Vec<UpdatedItem>) {
        let mut noted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Proposed again while it waits, it is one change that waits.
        noted.retain(|known| {
            known.waits_as.is_none() || items.iter().all(|item| item.waits_as != known.waits_as)
        });
        for item in items {
            if !self.added_before(&item) {
                fold(&mut noted, item);
            }
        }
    }

    /// A save sent again gets its first answer again. A page is added once.
    fn added_before(&self, item: &UpdatedItem) -> bool {
        let made =
            item.action.as_deref() == Some("created") && item.not_done.is_none() && !item.waiting;
        let Some(page) = item.page.as_ref().filter(|_| made) else {
            return false;
        };
        let mut added = self.2.lock().unwrap_or_else(PoisonError::into_inner);
        !added.insert(page.id.clone())
    }

    /// Every reply of Steep's check lists all it changed so far: the version
    /// to tell `page` from, or `None` when nothing is new.
    pub(super) fn checked_since(&self, page: &CheckedPage) -> Option<i64> {
        // A page somebody wrote on in between is listed again from there.
        let entry = (page.page_id.clone(), page.before);
        let mut told = self.1.lock().unwrap_or_else(PoisonError::into_inner);
        match told.insert(entry, page.version) {
            Some(last) => (last < page.version).then_some(last),
            None => Some(page.before),
        }
    }

    /// The waiting change `id` was answered: it waits no more, and what a yes
    /// made is told in its place.
    pub(super) fn answered(&self, id: &str, made: Vec<UpdatedItem>) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|item| item.waits_as.as_deref() != Some(id));
        self.add(made);
    }

    /// The person said yes to the memory `id`: forgetting it would leave the
    /// rule their yes made, so its line has no Undo (UX-CHAT-29).
    pub(super) fn memory_confirmed(&self, id: &str) {
        for item in &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            if matches!(&item.undo, Some(UndoStep::SavedMemory { id: saved, .. }) if saved == id) {
                item.undo = None;
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    pub(super) fn take(&self) -> Vec<UpdatedItem> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn both(first: &UpdatedItem, next: &UpdatedItem) -> Option<UndoStep> {
    first.undo.as_ref()?.then(next.undo.as_ref()?)
}

/// Add `next`, so that a page changed twice in one message reads as one change.
fn fold(noted: &mut Vec<UpdatedItem>, mut next: UpdatedItem) {
    let same_page = next.page.as_ref().and_then(|page| {
        noted
            .iter()
            .rposition(|item| item.page.as_ref().is_some_and(|known| known.id == page.id))
    });
    let Some(at) = same_page else {
        noted.push(next);
        return;
    };
    let last = &noted[at];
    next.wrote.splice(0..0, last.wrote.iter().cloned());
    next.saved_as.splice(0..0, last.saved_as.iter().cloned());
    // What still waits from the earlier change waits no less now.
    let still_out = last.left_out.clone();
    let carry = |item: &mut UpdatedItem| match (&mut item.left_out, still_out) {
        (Some(now), Some(then)) if *now != then => *now = format!("{now}, {then}"),
        (now @ None, then) => *now = then,
        _ => {}
    };
    // Tried again after a refusal, or proposed again: the newer one counts.
    // What Wenlan never answered for may have happened, so it stays told.
    let unsure = |item: &UpdatedItem| item.not_done.as_deref() == Some(UNSURE);
    let retried =
        last.not_done.is_some() && last.action == next.action && (!unsure(last) || unsure(&next));
    if retried || (last.waiting && next.waiting) {
        noted.remove(at);
        noted.push(next);
        return;
    }
    if next.not_done.is_some() || last.not_done.is_some() || next.waiting || last.waiting {
        noted.push(next);
        return;
    }
    if last.action.as_deref() == Some("created") {
        if next.action.as_deref() != Some("archived") {
            next.action.clone_from(&last.action);
            next.said = None;
            next.text = None;
            next.undo = both(last, &next);
            carry(&mut next);
        }
        noted[at] = next;
        return;
    }
    let texts = |item: &UpdatedItem| item.page.as_ref()?.texts.clone();
    let (Some((before, left)), Some((found, after))) = (texts(last), texts(&next)) else {
        noted.push(next);
        return;
    };
    // Somebody else changed the text in between: that is not this chat's doing.
    if left != found {
        noted.push(next);
        return;
    }
    carry(&mut next);
    if before == after && next.left_out.is_none() {
        noted.remove(at);
        return;
    }
    next.text = text_changes(&before, &after);
    next.undo = both(last, &next);
    if let Some(page) = &mut next.page {
        page.texts = Some((before, after));
    }
    noted[at] = next;
}

/// What the AI reads: enough to talk about what is left, not the list again.
pub(super) fn told(card: &UpdatedCard) -> String {
    let mut said = own_told(card);
    if card.tells_of_others() {
        said.push_str(
            " The card also has a line for changes made outside this chat. Do not repeat it.",
        );
    }
    said
}

fn own_told(card: &UpdatedCard) -> String {
    let waiting = card.items.iter().filter(|item| item.waiting).count();
    let refused = card
        .items
        .iter()
        .filter(|item| item.not_done.is_some())
        .count();
    let made = card.items.len() - waiting - refused;
    if card.items.is_empty() {
        let says_so = match card.tells_of_others() {
            true => "",
            false => ", and the card says so",
        };
        return format!(
            "There is no change to show since the last card{says_so}. A yes in a question box still counts."
        );
    }
    let mut parts = vec![format!("{made} made")];
    if waiting > 0 {
        parts.push(format!("{waiting} waiting for their OK"));
    }
    if refused > 0 {
        parts.push(format!("{refused} not made"));
    }
    let mut said = format!(
        "The person sees a card with the changes ({}). Do not list them again.",
        parts.join(", ")
    );
    if waiting + refused > 0 {
        said.push_str(" Say only what they can do about the ones waiting or not made.");
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use wenlan_types::receipt::UpdatedKind;
    use wenlan_types::undo::ChangedPage;

    fn page(action: &str, versions: (i64, i64), before: &str, after: &str) -> UpdatedItem {
        let mut item = UpdatedItem::new(UpdatedKind::Page, "Plan", "Claude Code chat");
        item.action = Some(action.into());
        item.text = text_changes(before, after);
        item.undo = Some(UndoStep::PageText {
            id: "p".into(),
            version: versions.1,
            back_to: versions.0,
            persons: false,
        });
        item.page = Some(ChangedPage {
            id: "p".into(),
            texts: Some((before.into(), after.into())),
        });
        item
    }

    #[test]
    fn ux_chat_30_a_page_changed_twice_reads_and_undoes_as_one_change() {
        let changes = MessageChanges::default();
        changes.add(vec![page(
            "updated",
            (1, 2),
            "We launch on Monday.",
            "We launch on Tuesday.",
        )]);
        changes.add(vec![page(
            "updated",
            (2, 3),
            "We launch on Tuesday.",
            "We launch on Friday.",
        )]);
        let items = changes.take();
        assert_eq!(items.len(), 1);
        let shown = &items[0].text.as_ref().unwrap().shown[0];
        assert_eq!(shown.old.as_deref(), Some("We launch on Monday."));
        assert_eq!(shown.new.as_deref(), Some("We launch on Friday."));
        assert_eq!(
            items[0].undo,
            Some(UndoStep::PageText {
                id: "p".into(),
                version: 3,
                back_to: 1,
                persons: false,
            })
        );
        assert!(changes.take().is_empty(), "each change is shown once");

        // Somebody else changed it in between: undoing would take that too.
        changes.add(vec![page(
            "updated",
            (1, 2),
            "We launch on Monday.",
            "We launch on Tuesday.",
        )]);
        changes.add(vec![page(
            "updated",
            (3, 4),
            "We launch on Tuesday!",
            "We launch on Friday.",
        )]);
        let apart = changes.take();
        assert_eq!(apart.len(), 2, "their edit is on neither line");
        assert_eq!(
            apart[1].text.as_ref().unwrap().shown[0].old.as_deref(),
            Some("We launch on Tuesday!")
        );

        // What waits from the first write is still told after the second.
        let mut half = page("updated", (1, 2), "Monday.", "Tuesday.");
        half.left_out = Some("1 change waits for your OK".into());
        changes.add(vec![half]);
        changes.add(vec![page("updated", (2, 3), "Tuesday.", "Friday.")]);
        assert_eq!(
            changes.take()[0].left_out.as_deref(),
            Some("1 change waits for your OK")
        );

        // Changed there and back is no change.
        changes.add(vec![page(
            "updated",
            (1, 2),
            "We launch on Monday.",
            "We launch on Tuesday.",
        )]);
        changes.add(vec![page(
            "updated",
            (2, 3),
            "We launch on Tuesday.",
            "We launch on Monday.",
        )]);
        assert!(changes.take().is_empty());
    }

    #[test]
    fn ux_chat_30_a_check_that_lists_a_page_twice_is_still_told_once() {
        let changes = MessageChanges::default();
        let reply = |entries: &[(i64, i64)]| -> Vec<_> {
            let told = entries.iter().map(|(before, version)| {
                changes.checked_since(&CheckedPage {
                    page_id: "p".into(),
                    title: "Plan".into(),
                    changed: 1,
                    suggested: 0,
                    left: 0,
                    before: *before,
                    version: *version,
                    own: Vec::new(),
                    by: None,
                })
            });
            told.collect()
        };
        assert_eq!(reply(&[(1, 2)]), [Some(1)]);
        assert_eq!(reply(&[(1, 3)]), [Some(2)]);
        // The person wrote version 4.
        assert_eq!(reply(&[(1, 3), (4, 5)]), [None, Some(4)]);
        assert_eq!(reply(&[(1, 3), (4, 5)]), [None, None]);
    }

    #[test]
    fn ux_chat_30_a_new_page_written_on_stays_added_and_a_retry_replaces_its_refusal() {
        let changes = MessageChanges::default();
        let mut added = page("created", (0, 1), "", "One.");
        added.undo = Some(UndoStep::AddedPage {
            id: "p".into(),
            version: 1,
        });
        changes.add(vec![added]);
        changes.add(vec![page("updated", (1, 2), "One.", "Two.")]);
        let items = changes.take();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].action.as_deref(), Some("created"));
        assert_eq!(
            items[0].undo,
            Some(UndoStep::AddedPage {
                id: "p".into(),
                version: 2
            })
        );

        // Renamed right after it was added: still one new page, by its new name.
        let changes = MessageChanges::default();
        let mut added = page("created", (0, 1), "", "One.");
        added.undo = Some(UndoStep::AddedPage {
            id: "p".into(),
            version: 1,
        });
        let mut renamed = page("renamed", (1, 2), "One.", "One.");
        renamed.title = "New name".into();
        renamed.undo = Some(UndoStep::PageTitle {
            id: "p".into(),
            version: 2,
            title: "Old name".into(),
        });
        changes.add(vec![added]);
        changes.add(vec![renamed]);
        let items = changes.take();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].action.as_deref(), Some("created"));
        assert_eq!(items[0].title, "New name");
        assert!(matches!(
            items[0].undo,
            Some(UndoStep::AddedPage { version: 2, .. })
        ));

        let mut refused = page("archived", (1, 1), "One.", "One.");
        refused.not_done = Some("You edited it".into());
        changes.add(vec![refused.clone()]);
        changes.add(vec![refused]);
        changes.add(vec![page("archived", (1, 2), "One.", "One.")]);
        let items = changes.take();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].not_done, None);

        // The first try got no answer and may have landed, whatever came next.
        let mut unsure = page("updated", (1, 1), "One.", "One.");
        unsure.not_done = Some(UNSURE.into());
        let mut refused = unsure.clone();
        refused.not_done = Some("Nothing changed".into());
        changes.add(vec![unsure.clone()]);
        changes.add(vec![unsure]);
        changes.add(vec![refused]);
        let told: Vec<_> = changes
            .take()
            .into_iter()
            .map(|item| item.not_done)
            .collect();
        assert_eq!(told, [Some(UNSURE.into()), Some("Nothing changed".into())]);
    }

    #[test]
    fn ux_chat_29_a_memory_the_person_said_yes_to_has_no_undo() {
        let changes = MessageChanges::default();
        for id in ["mem_1", "mem_2"] {
            let mut item = UpdatedItem::new(UpdatedKind::Memory, id, "Claude Code");
            item.undo = Some(UndoStep::SavedMemory {
                id: id.into(),
                content: "Answer in short lines".into(),
            });
            changes.add(vec![item]);
        }
        changes.memory_confirmed("mem_1");
        let undo: Vec<_> = changes
            .take()
            .iter()
            .map(|item| item.undo.is_some())
            .collect();
        assert_eq!(undo, [false, true]);
    }

    #[test]
    fn ux_chat_30_a_change_proposed_again_waits_once() {
        let changes = MessageChanges::default();
        let layer = |title: &str, id: &str| {
            let mut item = UpdatedItem::new(UpdatedKind::Rule, title, "Claude Code chat");
            item.waiting = true;
            item.waits_as = Some(id.into());
            item
        };
        // One proposal for two places is two lines, also when it is retried.
        changes.add(vec![layer("Shared rules", "a"), layer("Codex rules", "a")]);
        changes.add(vec![layer("Shared rules", "a"), layer("Codex rules", "a")]);
        changes.add(vec![layer("Shared rules", "b")]);
        assert_eq!(changes.take().len(), 3);
    }

    #[test]
    fn ux_chat_30_only_the_claude_app_gets_one_card_for_a_message() {
        assert!(draws_one_card(Some("claude-desktop")));
        for other in [None, Some("cli"), Some("sdk-cli"), Some("claude-vscode")] {
            assert!(!draws_one_card(other));
        }
    }

    #[test]
    fn ux_cli_5_the_ai_tool_is_asked_to_say_the_new_space() {
        let said = "First save from acme-api.".to_owned();
        assert_eq!(
            super::beside_the_card(said.clone(), false),
            "First save from acme-api.\ntell_user: also say this in one line, with the way to take it back."
        );
        assert_eq!(
            super::beside_the_card(said, true),
            "First save from acme-api. The card does not show this, so say it in one line."
        );
    }
}
