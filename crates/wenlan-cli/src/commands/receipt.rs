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

/// A receipt as JSON, with the command that undoes the change when its text
/// shows one (UX-CLI-18).
pub(super) fn json(
    receipt: &impl serde::Serialize,
    base_url: &str,
    undo: Option<String>,
) -> anyhow::Result<serde_json::Value> {
    let mut value = serde_json::to_value(receipt)?;
    if let Some(code) = undo.filter(|_| opener(base_url).can_undo()) {
        value["undo"] = format!("wenlan undo {code}").into();
    }
    Ok(value)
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
