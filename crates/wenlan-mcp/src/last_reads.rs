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
use wenlan_types::personal_rules::{tool_name_key, PersonalRuleLayer};

/// Said when this connection read more than one text and the edit names none.
pub(super) const WHICH_READ: &str = "Nothing changed. This connection read more than one version of this text, and another chat may have changed it. Send the edit again with base_version: the `version` of the read you made it on. If you changed the text since that read, or don't have its version, read the text again first.";

/// Said when an edit names a version this connection never read.
pub(super) const BASE_NOT_READ: &str = "Nothing changed. base_version is not a version read here. Read the text again, put your edit on it, and send its `version`.";

/// Said when an edit names a read from before a change sent from here.
pub(super) const OWN_CHANGE_SINCE: &str = "Nothing changed. A change sent from here went on since that read. Read the text again, put your edit on it, and send its `version`.";

/// Said when edits of several texts can't each name the read they were made on.
pub(super) const ONE_AT_A_TIME: &str = "Nothing changed. This connection read more than one version of one of these texts, and another chat may have changed it. Send the edit of each text on its own with base_version: the `version` of the read you made it on.";

/// Older reads than this are forgotten.
const KEPT: usize = 8;

/// The shared rules' name among the reads; no skill has an empty name.
pub(super) const SHARED_RULES: &str = "";

/// The name of the AI tool's own rules text that waits; no skill has it.
pub(super) const WAITING_RULES: &str = "\n";

/// The name of one tool's rules or a read-when-needed rule among the reads. No
/// skill's name has a line break. The shared rules are [`SHARED_RULES`].
pub(super) fn rule_name(layer: &PersonalRuleLayer) -> String {
    match layer {
        PersonalRuleLayer::Shared => SHARED_RULES.to_owned(),
        PersonalRuleLayer::Tool { tool } => format!("\ntool\n{}", tool_name_key(tool)),
        PersonalRuleLayer::ReadWhenNeeded { name } => format!("\nrule\n{name}"),
    }
}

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

    pub(super) fn forget(&self, name: &str) {
        self.all().remove(name);
    }

    /// Wenlan does not show `name` here any more, so an edit of it can name no
    /// version that would count.
    pub(super) fn not_shown(&self, name: &str) {
        self.all().insert(name.to_owned(), Vec::new());
    }

    /// The AI tool's own shared rules text, sent and waiting for the person.
    pub(super) fn waits(&self, text: &str) {
        let read = Read {
            version: String::new(),
            text: text.to_owned(),
        };
        self.all().insert(WAITING_RULES.to_owned(), vec![read]);
    }

    pub(super) fn waiting(&self) -> Option<String> {
        let all = self.all();
        all.get(WAITING_RULES)?.last().map(|read| read.text.clone())
    }

    /// `today` holds what the waiting text added and none of what it took out:
    /// the person said yes since, here or in Wenlan, so the AI tool knows it.
    /// Without this, its next edit would keep both its old and its new wording.
    pub(super) fn waiting_went_on(&self, today: &str) {
        let Some(sent) = self.waiting() else { return };
        let read = {
            let all = self.all();
            let last = all.get(SHARED_RULES).and_then(|reads| reads.last());
            last.map(|read| read.text.clone()).unwrap_or_default()
        };
        let has = |text: &str, line: &str| text.lines().any(|other| other.trim() == line);
        let only = |own: &str, other: &str| -> Vec<String> {
            let lines = own.lines().map(str::trim).filter(|line| !line.is_empty());
            let lines = lines.filter(|line| !has(other, line));
            lines.map(str::to_owned).collect()
        };
        let added = only(&sent, &read);
        if added.is_empty() && sent.lines().any(|line| !line.trim().is_empty()) {
            // Read again since, and the last read already holds it.
            self.forget(WAITING_RULES);
            return;
        }
        if added.iter().all(|line| has(today, line))
            && !only(&read, &sent).iter().any(|line| has(today, line))
        {
            self.forget(WAITING_RULES);
            self.saw(SHARED_RULES, "", &sent);
        }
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
            if all.contains_key(name) && reads.is_empty() {
                return Ok(None);
            }
            let at = reads.iter().position(|read| read.version == version);
            let at = at.ok_or(BASE_NOT_READ)?;
            // Merged onto the older text, a line it reworded since would stay
            // beside its new words.
            if reads[at..].iter().any(|read| read.version.is_empty()) {
                return Err(OWN_CHANGE_SINCE);
            }
            return Ok(Some(reads[at].clone()));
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

    /// UX-CHAT-19: after a change sent from here an older version is no base,
    /// until the text is read again. A text Wenlan no longer shows asks for none.
    #[test]
    fn ux_chat_19_an_older_version_is_no_base_after_an_own_change() {
        let reads = LastReads::default();
        let base = |version| reads.base(SHARED_RULES, Some(version));
        reads.saw(SHARED_RULES, "v1", "- a\n");
        reads.saw(SHARED_RULES, "", "- a\n- tabs\n");
        assert_eq!(base("v1"), Err(OWN_CHANGE_SINCE));
        reads.saw(SHARED_RULES, "v2", "- a\n- tabs\n");
        assert!(base("v2").is_ok());
        assert_eq!(base("v1"), Err(OWN_CHANGE_SINCE));
        reads.not_shown(SHARED_RULES);
        assert_eq!(base("v2"), Ok(None));
        assert_eq!(reads.base(SHARED_RULES, None), Ok(None));
    }

    /// UX-CHAT-19: a waiting change the person said yes to later counts as a
    /// text this AI tool knows; one still waiting does not.
    #[test]
    fn ux_chat_19_a_change_that_went_on_later_is_known() {
        let reads = LastReads::default();
        reads.saw(SHARED_RULES, "v1", "- a\n- old\n");
        reads.waits("- a\n- tabs\n");
        for still in ["- a\n- old\n", "- a\n- old\n- tabs\n", "- a\n"] {
            reads.waiting_went_on(still);
            assert!(reads.base(SHARED_RULES, None).is_ok(), "{still}");
        }
        reads.waiting_went_on("- a\n- tabs\n- another tool's\n");
        assert_eq!(reads.base(SHARED_RULES, None), Err(WHICH_READ));
        assert_eq!(reads.waiting(), None);
        // Read again after the yes: that version is a good base.
        reads.waits("- a\n- tabs\n");
        reads.saw(SHARED_RULES, "v2", "- a\n- tabs\n");
        reads.waiting_went_on("- a\n- tabs\n");
        assert!(reads.base(SHARED_RULES, Some("v2")).is_ok());
    }
}
