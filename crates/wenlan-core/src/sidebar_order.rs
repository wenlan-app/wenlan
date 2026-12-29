// SPDX-License-Identifier: Apache-2.0
//! Keeps the person's own order for the app's list of Spaces and folders with
//! the library, so it does not belong to one window.

use crate::{db::MemoryDB, error::WenlanError};
use std::collections::{BTreeMap, HashSet};
use wenlan_types::sidebar_order::SidebarOrder;

const KEY: &str = "sidebar_order_v1";
/// Far above a real library; keeps one bad caller from filling the row.
const MAX_BYTES: usize = 1 << 20;

/// The saved order; the default when none is saved, or when what is there is
/// no order at all, which no release writes.
pub async fn load(db: &MemoryDB) -> Result<SidebarOrder, WenlanError> {
    let Some(raw) = db.get_app_metadata(KEY).await? else {
        return Ok(SidebarOrder::default());
    };
    Ok(serde_json::from_str(&raw).unwrap_or_else(|error| {
        log::warn!("[sidebar-order] the saved order cannot be read, starting over: {error}");
        SidebarOrder::default()
    }))
}

/// Saves the whole order; the last write wins.
pub async fn save(db: &MemoryDB, order: &SidebarOrder) -> Result<(), WenlanError> {
    let mut seen = HashSet::new();
    for key in order.shown.iter().flatten().chain(&order.more) {
        let named = ["space:", "folder:"]
            .iter()
            .any(|kind| key.strip_prefix(kind).is_some_and(|rest| !rest.is_empty()));
        if !named {
            return Err(WenlanError::Validation(format!(
                "“{key}” is not a row. Use space:<id> or folder:<path>."
            )));
        }
        if !seen.insert(key) {
            return Err(WenlanError::Validation(format!(
                "“{key}” is in the order twice."
            )));
        }
    }
    let raw = serde_json::to_string(order)?;
    if raw.len() > MAX_BYTES {
        return Err(WenlanError::Validation("The order is too long.".into()));
    }
    db.set_app_metadata(KEY, &raw).await
}

/// `path` after the folder `from` became `to`, or was deleted (`None`).
fn moved(path: &str, from: &str, to: Option<&str>) -> Option<String> {
    match path.strip_prefix(from) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            to.map(|to| format!("{to}{rest}"))
        }
        _ => Some(path.to_string()),
    }
}

fn move_folder(order: &mut SidebarOrder, from: &str, to: Option<&str>) {
    if let Some(to) = to {
        // A place kept for an earlier folder of this name is not this one's.
        let left = format!("folder:{to}");
        order
            .shown
            .iter_mut()
            .for_each(|keys| keys.retain(|key| *key != left));
        order.more.retain(|key| *key != left);
        order.inside.remove(to);
    }
    let follow = |keys: &mut Vec<String>| {
        *keys = std::mem::take(keys)
            .into_iter()
            .filter_map(|key| match key.strip_prefix("folder:") {
                Some(path) => moved(path, from, to).map(|path| format!("folder:{path}")),
                None => Some(key),
            })
            .collect();
    };
    order.shown.iter_mut().for_each(follow);
    follow(&mut order.more);
    order.inside = std::mem::take(&mut order.inside)
        .into_iter()
        .filter_map(|(path, names)| Some((moved(&path, from, to)?, names)))
        .collect::<BTreeMap<_, _>>();
    let (parent, name) = from.rsplit_once('/').unwrap_or(("", from));
    if let Some(names) = order.inside.get_mut(parent) {
        *names = std::mem::take(names)
            .into_iter()
            .filter_map(|child| {
                if child != name {
                    return Some(child);
                }
                to.map(|to| to.rsplit('/').next().unwrap_or(to).to_string())
            })
            .collect();
    }
}

/// Follows a folder that was renamed, a Space's own too, or deleted (`to` is
/// `None`).
pub async fn follow_folder(db: &MemoryDB, from: &str, to: Option<&str>) -> Result<(), WenlanError> {
    // Only the capitals of a Space's name changed: its folder kept its own.
    if to == Some(from) {
        return Ok(());
    }
    let before = load(db).await?;
    let mut order = before.clone();
    move_folder(&mut order, from, to);
    if order == before {
        return Ok(());
    }
    save(db, &order).await
}

#[cfg(test)]
#[path = "sidebar_order_test.rs"]
mod tests;
