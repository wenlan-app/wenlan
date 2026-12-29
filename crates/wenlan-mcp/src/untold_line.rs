// SPDX-License-Identifier: Apache-2.0
//! What another chat, another AI tool or Wenlan itself changed since the
//! person last saw a card: one line under this chat's own changes (UX-ASK-6).

use wenlan_types::receipt::{EarlierChanges, OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::requests::{CALLER_HEADER, MCP_CALLER_VALUE};
use wenlan_types::undo::{undo_code, UndoStep};
use wenlan_types::untold::{Told, ToldRequest, UntoldChanges, UntoldPage};

use super::change_card::CARD_READ_DEADLINE;
use super::WenlanMcpServer;

/// The page versions `item` is the card for, as the daemon names them.
fn codes(item: &UpdatedItem) -> Vec<String> {
    let (id, first, last) = match &item.undo {
        Some(UndoStep::PageText {
            id,
            version,
            back_to,
            ..
        }) => (id, back_to + 1, *version),
        Some(UndoStep::AddedPage { id, version }) => (id, 1, *version),
        _ => return Vec::new(),
    };
    (first..=last)
        .map(|version| undo_code("page", id, version))
        .collect()
}

impl WenlanMcpServer {
    /// Tell the daemon what this card shows, and get what no card showed yet.
    /// A daemon that is slow, or older than this, leaves the line out: it is
    /// told next time.
    pub(super) async fn earlier_changes(&self, own: &[UpdatedItem]) -> Option<EarlierChanges> {
        tokio::time::timeout(CARD_READ_DEADLINE, self.untold(own))
            .await
            .ok()?
    }

    async fn untold(&self, own: &[UpdatedItem]) -> Option<EarlierChanges> {
        let told = |told: ToldRequest| async move {
            self.client
                .post_with_header::<_, Told>(
                    "/api/changes/told",
                    &told,
                    CALLER_HEADER,
                    MCP_CALLER_VALUE,
                )
                .await
                .ok()
        };
        let codes: Vec<_> = own.iter().flat_map(codes).collect();
        if !codes.is_empty() {
            told(ToldRequest { until: None, codes }).await?;
        }
        let untold: UntoldChanges = self
            .client
            .get_with_header("/api/changes/untold", CALLER_HEADER, MCP_CALLER_VALUE)
            .await
            .ok()?;
        let until = untold.until;
        // A change of this chat that has no Undo, such as one that needed a
        // yes, is on the card above without its version.
        let shown = |page: &UntoldPage| {
            own.iter().any(|item| {
                item.undo.is_none() && item.page.as_ref().is_some_and(|own| own.id == page.id)
            })
        };
        let codes = untold
            .pages
            .iter()
            .flat_map(|page| page.codes.clone())
            .collect();
        let items = untold
            .pages
            .into_iter()
            .filter(|page| !shown(page))
            .map(|page| self.earlier_page(page))
            .collect();
        told(ToldRequest { until, codes }).await?;
        EarlierChanges::new(items)
    }

    fn earlier_page(&self, page: UntoldPage) -> UpdatedItem {
        let from = page.by.unwrap_or_else(|| "Wenlan".into());
        let mut item = UpdatedItem::new(UpdatedKind::Page, page.title, from);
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
