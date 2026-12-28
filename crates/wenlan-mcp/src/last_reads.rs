// SPDX-License-Identifier: Apache-2.0
//! What this connection's AI tool read of the shared rules and of each skill.
//! It sends the whole text back, so Wenlan needs to know which text it worked
//! from: without that, lines it never saw would leave with its edit.
//!
//! Several chats, or helpers of one chat, can share a connection. One of them
//! can send an edit made on an older text than the last one read here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Said when an edit fits an older read better than the last one.
pub(super) const WHICH_READ: &str = "Nothing changed. This text fits an earlier read, and another chat may have changed it since. Read it again, put your edit on that text, and send its `version` as base_version.";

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
        reads.retain(|read| read.text != text);
        reads.push(Read {
            version: version.to_owned(),
            text: text.to_owned(),
        });
        let extra = reads.len().saturating_sub(KEPT);
        reads.drain(..extra);
    }

    pub(super) fn forget(&self, name: &str) {
        self.all().remove(name);
    }

    /// The text an edit was made on: the one it names, else the last one read,
    /// `None` when none is known. `Err` when an older one fits as well.
    pub(super) fn base(
        &self,
        name: &str,
        base_version: Option<&str>,
        sent: &str,
    ) -> Result<Option<Read>, &'static str> {
        let all = self.all();
        let reads = all.get(name).map_or(&[][..], Vec::as_slice);
        if let Some(version) = base_version.filter(|version| !version.is_empty()) {
            return Ok(reads.iter().find(|read| read.version == version).cloned());
        }
        let Some((last, older)) = reads.split_last() else {
            return Ok(None);
        };
        let holds = |text: &str, line: &str| text.lines().any(|other| other.trim() == line);
        let missing = |from: &str, in_text: &str| -> Vec<String> {
            from.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !holds(in_text, line))
                .map(str::to_owned)
                .collect()
        };
        // A line only the last read has that the edit leaves out, or one only
        // an older read has that the edit brings back.
        let left_out = missing(&last.text, sent);
        let brought = missing(sent, &last.text);
        let older_fits = older.iter().any(|read| {
            left_out.iter().any(|line| !holds(&read.text, line))
                || brought.iter().any(|line| holds(&read.text, line))
        });
        if older_fits {
            return Err(WHICH_READ);
        }
        Ok(Some(last.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "- Be brief.\n- Use tabs.\n";
    const SECOND: &str = "- Be brief.\n- Use tabs.\n- Run tests.\n";

    fn two_reads() -> LastReads {
        let reads = LastReads::default();
        reads.saw(SHARED_RULES, "v1", FIRST);
        reads.saw(SHARED_RULES, "v2", SECOND);
        reads
    }

    #[test]
    fn ux_chat_19_an_edit_on_an_older_read_asks_which_text_it_used() {
        let reads = two_reads();
        let base = |version, sent| {
            reads
                .base(SHARED_RULES, version, sent)
                .map(|read| read.map(|read| read.version))
        };
        // Made by a chat that never saw "Run tests", or taking it out.
        let sent = "- Be brief.\n- Use tabs.\n- Say why.\n";
        assert_eq!(base(None, sent), Err(WHICH_READ));
        assert_eq!(base(Some("v1"), sent), Ok(Some("v1".into())));
        assert_eq!(base(Some("v2"), sent), Ok(Some("v2".into())));
        // Never read here: the daemon is not told a wrong base.
        assert_eq!(base(Some("v9"), sent), Ok(None));
        // Holds the newer line, or leaves out one both texts had.
        assert_eq!(
            base(None, "- Be brief.\n- Run tests.\n"),
            Ok(Some("v2".into()))
        );
    }

    #[test]
    fn ux_chat_19_an_edit_that_brings_back_a_removed_line_asks_too() {
        let reads = LastReads::default();
        reads.saw(SHARED_RULES, "v1", SECOND);
        reads.saw(SHARED_RULES, "v2", FIRST);
        let sent = "- Be brief.\n- Use tabs.\n- Run tests.\n- Say why.\n";
        assert_eq!(reads.base(SHARED_RULES, None, sent), Err(WHICH_READ));
        let new = "- Be brief.\n- Use tabs.\n- Say why.\n";
        assert!(reads.base(SHARED_RULES, None, new).is_ok());
    }

    #[test]
    fn ux_chat_19_one_read_or_the_same_text_again_asks_nothing() {
        let reads = LastReads::default();
        assert_eq!(reads.base("cite", None, "x"), Ok(None));
        reads.saw("cite", "v1", FIRST);
        reads.saw("cite", "v1", FIRST);
        let base = reads.base("cite", None, "- Be brief.\n").unwrap();
        assert_eq!(base.unwrap().version, "v1");
        reads.forget("cite");
        assert_eq!(reads.base("cite", None, "x"), Ok(None));
    }
}
