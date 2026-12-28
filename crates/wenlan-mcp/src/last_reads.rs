// SPDX-License-Identifier: Apache-2.0
//! What this connection's AI tool read of the shared rules and of each skill.
//! It sends the whole text back, so Wenlan needs to know which text it worked
//! from: without that, lines it never saw would leave with its edit.
//!
//! Several chats, or helpers of one chat, can share a connection. One of them
//! can send an edit made on an older text than the last one read here, so once
//! there is more than one, the edit has to name its own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Said when this connection read more than one text and the edit names none.
pub(super) const WHICH_READ: &str = "Nothing changed. This connection read more than one version of this text, and another chat may have changed it. Send the edit again with base_version: the `version` of the read you made it on. If you changed the text since that read, or don't have its version, read the text again first.";

/// Said when an edit names a version this connection never read.
pub(super) const BASE_NOT_READ: &str = "Nothing changed. base_version is not a version read here. Read the text again, put your edit on it, and send its `version`.";

/// Older reads than this are forgotten.
const KEPT: usize = 8;

/// The shared rules' name among the reads; no skill has an empty name.
pub(super) const SHARED_RULES: &str = "";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Read {
    /// Empty for a text the AI tool sent itself and never read back.
    pub(super) version: String,
    pub(super) text: String,
}

#[derive(Clone, Default)]
pub(super) struct LastReads(Arc<Mutex<BTreeMap<String, Vec<Read>>>>);

impl LastReads {
    fn all(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Vec<Read>>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn saw(&self, name: &str, version: &str, text: &str) {
        let mut all = self.all();
        let reads = all.entry(name.to_owned()).or_default();
        reads.retain(|read| read.version != version);
        reads.push(Read {
            version: version.to_owned(),
            text: text.to_owned(),
        });
        let extra = reads.len().saturating_sub(KEPT);
        reads.drain(..extra);
    }

    /// The text an edit was made on: the one it names, else the only one read
    /// here. `None` when nothing was read.
    pub(super) fn base(
        &self,
        name: &str,
        base_version: Option<&str>,
    ) -> Result<Option<Read>, &'static str> {
        let all = self.all();
        let reads = all.get(name).map_or(&[][..], Vec::as_slice);
        if let Some(version) = base_version.filter(|version| !version.is_empty()) {
            let named = reads.iter().find(|read| read.version == version);
            return named.cloned().map(Some).ok_or(BASE_NOT_READ);
        }
        match reads {
            [] => Ok(None),
            [only] => Ok(Some(only.clone())),
            _ => Err(WHICH_READ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_chat_19_an_edit_names_its_text_once_two_were_read() {
        let reads = LastReads::default();
        let base = |version| {
            reads
                .base(SHARED_RULES, version)
                .map(|read| read.map(|read| read.text))
        };
        assert_eq!(base(None), Ok(None));
        reads.saw(SHARED_RULES, "v1", "one");
        reads.saw(SHARED_RULES, "v1", "one");
        assert_eq!(base(None), Ok(Some("one".into())));
        reads.saw(SHARED_RULES, "v2", "two");
        assert_eq!(base(None), Err(WHICH_READ));
        assert_eq!(base(Some("")), Err(WHICH_READ));
        assert_eq!(base(Some("v1")), Ok(Some("one".into())));
        assert_eq!(base(Some("v2")), Ok(Some("two".into())));
        assert_eq!(base(Some("v 2")), Err(BASE_NOT_READ));
        // A daemon from before versions: the last read is the only one.
        let reads = LastReads::default();
        reads.saw(SHARED_RULES, "", "one");
        reads.saw(SHARED_RULES, "", "two");
        assert_eq!(reads.base(SHARED_RULES, None).unwrap().unwrap().text, "two");
    }
}
