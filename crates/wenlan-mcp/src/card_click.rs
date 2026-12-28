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
//! only that key opens the address Wenlan itself put on that card. So a call can open nothing but a
//! page of this Wenlan that a card already links, in any AI tool. A program running as the
//! person could read a key from an AI tool's own chat log; the same program
//! could open the address without us.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::Value;

use crate::updated::UPDATED_RESULT_META_KEY;

/// The tool only the card calls.
pub const CARD_CLICK_TOOL_NAME: &str = "card_click";
/// `{address: key}` for the links of the card in the same result.
pub const CARD_KEYS_META_KEY: &str = "wenlan/card-keys";

/// The card reads these words: nobody refused anything, so it may still ask
/// the app to open the link.
pub(crate) const KEY_NOT_KNOWN: &str =
    "This card is from an earlier connection. Nothing was opened.";

const KEPT_LINKS: usize = 200;

pub(crate) type OpenInBrowser = Arc<dyn Fn(&str) -> std::io::Result<()> + Send + Sync>;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CardClickParams {
    #[schemars(description = "The key on the card. Only the card has it.")]
    pub key: String,
}

/// The links this connection's cards carry, newest last.
#[derive(Clone)]
pub(crate) struct CardLinks {
    links: Arc<Mutex<VecDeque<(String, String)>>>,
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
            .and_then(|card| card["items"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|item| item["open_url"].as_str())
            .map(|url| (url.to_owned(), self.key_for(url)))
            .collect();
        if !keys.is_empty() {
            meta.0
                .insert(CARD_KEYS_META_KEY.into(), Value::from_iter(keys));
        }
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
