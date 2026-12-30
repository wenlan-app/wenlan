// SPDX-License-Identifier: Apache-2.0
//! What another chat, another AI tool or Wenlan itself changed since the
//! person last saw a card: one line under this chat's own changes (UX-ASK-6).

use wenlan_types::receipt::{EarlierChanges, OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::undo::{undo_code, UndoStep};
use wenlan_types::untold::{Told, ToldRequest, UntoldChanges, UntoldPage};

use super::change_card::CARD_READ_DEADLINE;
use super::WenlanMcpServer;
use crate::plan_answer::AI_TOOL_MARKER;

/// The page versions `item` is the card for, as the daemon names them.
fn codes(item: &UpdatedItem) -> Vec<String> {
    let taken_back = match &item.undo {
        Some(UndoStep::PageText {
            id,
            version,
            back_to,
            ..
        }) => Some((id, back_to + 1..=*version)),
        Some(UndoStep::AddedPage { id, version }) => Some((id, 1..=*version)),
        Some(UndoStep::ArchivedPage { id, version }) => Some((id, *version..=*version)),
        _ => None,
    };
    taken_back
        .into_iter()
        .flat_map(|(id, versions)| versions.map(move |version| (id, version)))
        .chain(item.wrote.iter().map(|(id, version)| (id, *version)))
        .map(|(id, version)| undo_code("page", id, version))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

impl WenlanMcpServer {
    /// Tell the daemon what this card shows, and get what no card showed yet.
    /// A daemon that is slow, or older than this, leaves the line out: it is
    /// told next time.
    pub(super) async fn earlier_changes(&self, own: &[UpdatedItem]) -> Option<EarlierChanges> {
        let untold = tokio::time::timeout(CARD_READ_DEADLINE, self.untold(own))
            .await
            .ok()??;
        let shown = ToldRequest {
            until: untold.until,
            codes: untold
                .pages
                .iter()
                .flat_map(|page| page.codes.clone())
                .collect(),
        };
        // Without a clear answer the line stays on the card: told twice is
        // better than never.
        let _ = tokio::time::timeout(CARD_READ_DEADLINE, self.tell(shown)).await;
        let items = untold.pages.into_iter().map(|page| self.earlier_page(page));
        EarlierChanges::new(items.collect(), untold.more)
    }

    pub(super) async fn tell(&self, shown: ToldRequest) -> Option<Told> {
        let (name, value) = AI_TOOL_MARKER;
        self.client
            .post_with_header("/api/changes/told", &shown, name, value)
            .await
            .ok()
    }

    async fn untold(&self, own: &[UpdatedItem]) -> Option<UntoldChanges> {
        let codes: Vec<_> = own.iter().flat_map(codes).collect();
        if !codes.is_empty() {
            self.tell(ToldRequest { until: None, codes }).await?;
        }
        let (name, value) = AI_TOOL_MARKER;
        self.client
            .get_with_header("/api/changes/untold", name, value)
            .await
            .ok()
    }

    fn earlier_page(&self, page: UntoldPage) -> UpdatedItem {
        let from = page.by.unwrap_or_else(|| "Wenlan".into());
        let mut item = UpdatedItem::new(UpdatedKind::Page, page.title, from);
        if page.archived {
            item.action = Some("archived".into());
            item.undo = Some(UndoStep::ArchivedPage {
                id: page.id,
                version: page.version,
            });
            return item;
        }
        item.action = Some(if page.added { "created" } else { "updated" }.into());
        (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Page(&page.id));
        item.text = page.text;
        item.undo = page.back_to.map(|back_to| match page.added {
            true => UndoStep::AddedPage {
                id: page.id,
                version: page.version,
            },
            false => UndoStep::PageText {
                id: page.id,
                version: page.version,
                back_to,
                persons: page.persons,
            },
        });
        item
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_ask_9_every_page_version_of_this_chat_is_named_once() {
        let mut item = UpdatedItem::new(UpdatedKind::Page, "Plan", "codex");
        item.undo = Some(UndoStep::PageText {
            id: "p".into(),
            version: 5,
            back_to: 3,
            persons: false,
        });
        // The same write, and one before somebody else's.
        item.wrote = vec![("p".into(), 2), ("p".into(), 5)];
        let mut named = [2, 4, 5].map(|version| undo_code("page", "p", version));
        named.sort();
        assert_eq!(codes(&item), named);

        // A deleted folder names the pages it archived.
        let mut folder = UpdatedItem::new(UpdatedKind::Folder, "Work", "codex");
        folder.wrote = vec![("q".into(), 7)];
        assert_eq!(codes(&folder), [undo_code("page", "q", 7)]);
    }
}
