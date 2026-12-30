// SPDX-License-Identifier: Apache-2.0
//! A click on the card's link, opened by Wenlan itself.
//!
//! The Claude app's Code tab opens only `https:` links from a card, and a page
//! of this Wenlan lives at `http://127.0.0.1:…`. The card then calls the
//! card-only tool below in every app that lets it, and this server, which runs
//! on the person's own computer, hands the address to their browser.
//!
//! The call names no address. Each card carries one random key per link, in
//! result metadata, which Claude Code and Codex do not show the model, and
//! only that key opens the address Wenlan itself put on that card. So a call
//! can open nothing but a page of this Wenlan that a card already links, in
//! any AI tool. A program running as the person could read a key from an AI
//! tool's own chat log; the same program could open the address without us.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::Value;
use wenlan_types::undo::UndoStep;

use crate::updated::UPDATED_RESULT_META_KEY;

/// The tool only the card calls.
pub const CARD_CLICK_TOOL_NAME: &str = "card_click";
/// The tool only the card's Undo calls.
pub const CARD_UNDO_TOOL_NAME: &str = "card_undo";
/// `{address: key}` for the links of the card in the same result.
pub const CARD_KEYS_META_KEY: &str = "wenlan/card-keys";
/// `{key, count, stay, why}` for the Undo on the card in the same result.
pub const CARD_UNDO_KEY_META_KEY: &str = "wenlan/card-undo";
/// The same for what changed outside this chat: a press takes back only that.
pub const EARLIER_UNDO_KEY_META_KEY: &str = "wenlan/card-undo-earlier";
/// The same for each change of the card's `apart`, followed by its place.
pub const APART_UNDO_KEY_META_KEY: &str = "wenlan/card-undo-apart-";

/// The card reads these words: nobody refused anything, so it may still ask
/// the app to open the link.
pub(crate) const KEY_NOT_KNOWN: &str =
    "This card is from an earlier connection. Nothing was opened.";

const KEPT_LINKS: usize = 200;

/// Each change of one card that can be undone, with the name it goes by.
pub(crate) type UndoSteps = Vec<(String, UndoStep)>;

pub(crate) type OpenInBrowser = Arc<dyn Fn(&str) -> std::io::Result<()> + Send + Sync>;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CardClickParams {
    #[schemars(description = "The key on the card. Only the card has it.")]
    pub key: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CardUndoParams {
    #[schemars(description = "The key on the card. Only the card has it.")]
    pub key: String,
}

/// The links and undos this connection's cards carry, newest last.
#[derive(Clone)]
pub(crate) struct CardLinks {
    links: Arc<Mutex<VecDeque<(String, String)>>>,
    undos: Arc<Mutex<VecDeque<(String, UndoSteps)>>>,
    open: OpenInBrowser,
}

impl Default for CardLinks {
    fn default() -> Self {
        Self::opening_with(Arc::new(|url| open::that_detached(url)))
    }
}

impl CardLinks {
    pub(crate) fn opening_with(open: OpenInBrowser) -> Self {
        Self {
            links: Arc::default(),
            undos: Arc::default(),
            open,
        }
    }

    fn key_for(&self, url: &str) -> String {
        let key = format!("{:032x}", rand::random::<u128>());
        let mut links = self.links.lock().unwrap_or_else(PoisonError::into_inner);
        if links.len() >= KEPT_LINKS {
            links.pop_front();
        }
        links.push_back((key.clone(), url.to_owned()));
        key
    }

    /// Give each link on the result's card its key.
    pub(crate) fn add_keys(&self, result: &mut CallToolResult) {
        let Some(meta) = result.meta.as_mut() else {
            return;
        };
        let keys: HashMap<String, String> = meta
            .0
            .get(UPDATED_RESULT_META_KEY)
            .into_iter()
            .flat_map(|card| [&card["items"], &card["earlier"]["items"], &card["apart"]])
            .filter_map(|items| items.as_array())
            .flatten()
            .filter_map(|item| item["open_url"].as_str())
            .map(|url| (url.to_owned(), self.key_for(url)))
            .collect();
        if !keys.is_empty() {
            meta.0
                .insert(CARD_KEYS_META_KEY.into(), Value::from_iter(keys));
        }
    }

    /// Give the result's card a key that undoes `steps`, and the names of the
    /// changes on it that `stay` whatever the person presses, with `why`.
    pub(crate) fn add_undo(
        &self,
        result: &mut CallToolResult,
        meta_key: &str,
        steps: UndoSteps,
        stay: Vec<String>,
        why: Option<&str>,
    ) {
        if steps.is_empty() && stay.is_empty() {
            return;
        }
        let mut offer = serde_json::json!({ "count": steps.len(), "stay": stay });
        if let Some(why) = why {
            offer["why"] = why.into();
        }
        if !steps.is_empty() {
            let key = format!("{:032x}", rand::random::<u128>());
            offer["key"] = key.as_str().into();
            self.keep_undo(&key, steps);
        }
        result
            .meta
            .get_or_insert_with(Default::default)
            .insert(meta_key.into(), offer);
    }

    pub(crate) fn keep_undo(&self, key: &str, steps: UndoSteps) {
        let mut undos = self.undos.lock().unwrap_or_else(PoisonError::into_inner);
        if undos.len() >= KEPT_LINKS {
            undos.pop_front();
        }
        undos.push_back((key.to_owned(), steps));
    }

    /// What `key` undoes. Taken, so two presses never undo twice.
    pub(crate) fn take_undo(&self, key: &str) -> Option<UndoSteps> {
        let mut undos = self.undos.lock().unwrap_or_else(PoisonError::into_inner);
        let at = undos.iter().position(|(known, _)| known == key)?;
        undos.remove(at).map(|(_, steps)| steps)
    }

    /// Open the address behind `key`. A key from another connection, or one
    /// too old to be kept, opens nothing.
    pub(crate) fn click(&self, key: &str) -> CallToolResult {
        let url = self
            .links
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(known, _)| known == key)
            .map(|(_, url)| url.clone());
        match url {
            Some(url) if (self.open)(&url).is_ok() => {
                CallToolResult::success(vec![ContentBlock::text("Asked the browser to open it.")])
            }
            Some(_) => CallToolResult::error(vec![ContentBlock::text(
                "The browser did not open. Nothing changed.",
            )]),
            None => CallToolResult::error(vec![ContentBlock::text(KEY_NOT_KNOWN)]),
        }
    }
}
