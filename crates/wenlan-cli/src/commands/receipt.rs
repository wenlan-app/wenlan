// SPDX-License-Identifier: Apache-2.0
use wenlan_types::receipt::{format_updated_text, Opener, UpdatedCard, UpdatedItem};

pub(super) fn opener(base_url: &str) -> Opener<'_> {
    Opener {
        base_url,
        over_web: false,
        team_member: false,
        in_terminal: true,
    }
}

pub(super) fn text(mut items: Vec<UpdatedItem>) -> String {
    for item in &mut items {
        item.title = super::skills::one_line(&item.title);
        item.before = item.before.as_deref().map(super::skills::one_line);
        item.after = item.after.as_deref().map(super::skills::one_line);
        item.scope = item.scope.as_deref().map(super::skills::one_line);
        for target in &mut item.sent_to {
            target.tool = super::skills::one_line(&target.tool);
        }
    }
    format_updated_text(&UpdatedCard::new(items))
}
