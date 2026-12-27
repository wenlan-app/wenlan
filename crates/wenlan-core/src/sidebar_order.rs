// SPDX-License-Identifier: Apache-2.0
//! Keeps the person's own order for the app's list of Spaces and folders with
//! the library, so it does not belong to one window.

use crate::{db::MemoryDB, error::WenlanError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use tokio::sync::Mutex;
use wenlan_types::sidebar_order::SidebarOrder;

const KEY: &str = "sidebar_order_v1";
/// Far above a real library; keeps one bad caller from filling the row, and
/// lets the order go along with the library.
const MAX_BYTES: usize = 1 << 18;

/// One change at a time, so none is made on an order that is replaced.
static CHANGING: Mutex<()> = Mutex::const_new(());

/// An order, and when the person last moved something in it (milliseconds
/// since 1970, 0 for never). Following a renamed or deleted folder is no move.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Moved {
    #[serde(default)]
    pub(crate) at: i64,
    /// Tells two moves of the same time apart.
    #[serde(default)]
    pub(crate) id: String,
    #[serde(flatten)]
    pub(crate) order: SidebarOrder,
}

impl Moved {
    /// Of two moves, the later one has the greater mark; the same mark is the
    /// same move.
    pub(crate) fn mark(&self) -> (i64, &str) {
        (self.at, &self.id)
    }
}

/// The saved order; the default when none is saved, or when what is there is
/// no order at all, which no release writes.
pub async fn load(db: &MemoryDB) -> Result<SidebarOrder, WenlanError> {
    Ok(load_moved(db).await?.order)
}

pub(crate) async fn load_moved(db: &MemoryDB) -> Result<Moved, WenlanError> {
    let Some(raw) = db.get_app_metadata(KEY).await? else {
        return Ok(Moved::default());
    };
    Ok(serde_json::from_str(&raw).unwrap_or_else(|error| {
        log::warn!("[sidebar-order] the saved order cannot be read, starting over: {error}");
        Moved::default()
    }))
}

/// Saves the whole order the person made; the last write wins.
pub async fn save(db: &MemoryDB, order: &SidebarOrder) -> Result<(), WenlanError> {
    let _one = CHANGING.lock().await;
    let before = load_moved(db).await?;
    if before.at != 0 && before.order == *order {
        return Ok(());
    }
    // After the move it follows, also when another computer's clock is ahead.
    let at = chrono::Utc::now().timestamp_millis().max(before.at + 1);
    let moved = Moved {
        at,
        id: uuid::Uuid::new_v4().to_string(),
        order: order.clone(),
    };
    write(db, &moved).await
}

/// Saves the order another computer made, unless the one here is no longer
/// `seen`.
pub(crate) async fn take(db: &MemoryDB, seen: &Moved, order: &Moved) -> Result<(), WenlanError> {
    let _one = CHANGING.lock().await;
    if load_moved(db).await? != *seen {
        return Ok(());
    }
    write(db, order).await
}

async fn write(db: &MemoryDB, moved: &Moved) -> Result<(), WenlanError> {
    let mut seen = HashSet::new();
    for key in moved.order.shown.iter().flatten().chain(&moved.order.more) {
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
    let raw = serde_json::to_string(moved)?;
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
    let _one = CHANGING.lock().await;
    let before = load_moved(db).await?;
    let mut moved = before.clone();
    move_folder(&mut moved.order, from, to);
    if moved == before {
        return Ok(());
    }
    write(db, &moved).await
}

#[cfg(test)]
#[path = "sidebar_order_test.rs"]
mod tests;
