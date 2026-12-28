// SPDX-License-Identifier: Apache-2.0
//! Stable short identifiers for undoable changes, and what the card's Undo
//! button takes back.

/// One change the Undo on a card takes back. Each names the version it undoes,
/// so an item that changed again since stays as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoStep {
    /// Put version `back_to` of a page back over version `version`.
    PageText {
        id: String,
        version: i64,
        back_to: i64,
    },
    PageTitle {
        id: String,
        version: i64,
        title: String,
    },
    PageSpace {
        id: String,
        version: i64,
        space: Option<String>,
    },
    ArchivedPage {
        id: String,
        version: i64,
    },
    /// `version` names that one forgetting, not a later one.
    ForgottenMemory {
        id: String,
        version: i64,
    },
}

impl UndoStep {
    /// The page this step changes and the version it takes back.
    pub fn page(&self) -> Option<(&str, i64)> {
        match self {
            Self::PageText { id, version, .. }
            | Self::PageTitle { id, version, .. }
            | Self::PageSpace { id, version, .. }
            | Self::ArchivedPage { id, version } => Some((id, *version)),
            Self::ForgottenMemory { .. } => None,
        }
    }

    /// The version its page has once this step is undone, as it was then.
    pub fn version_before(&self) -> Option<i64> {
        match self {
            Self::PageText { back_to, .. } => Some(*back_to),
            _ => self.page().map(|(_, version)| version - 1),
        }
    }

    /// The same step, on a page that later undos of the same card moved to
    /// version `now`.
    pub fn at_version(mut self, now: i64) -> Self {
        match &mut self {
            Self::PageText { version, .. }
            | Self::PageTitle { version, .. }
            | Self::PageSpace { version, .. }
            | Self::ArchivedPage { version, .. } => *version = now,
            Self::ForgottenMemory { .. } => {}
        }
        self
    }
}

/// The page an item on the card is about, so that several changes to it in
/// one message read as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedPage {
    pub id: String,
    /// Its text before and after, when the change rewrote it.
    pub texts: Option<(String, String)>,
}

/// A short code for a change. Callers must refuse collisions.
pub fn undo_code(kind: &str, id: &str, version: i64) -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstvwxyz23456789";
    let mut hash = 0xcbf29ce484222325_u64;
    for part in [kind.as_bytes(), id.as_bytes(), &version.to_le_bytes()] {
        for byte in (part.len() as u64).to_le_bytes().iter().chain(part) {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
    let mut result = [0_u8; 6];
    for byte in result.iter_mut().rev() {
        *byte = ALPHABET[(hash % ALPHABET.len() as u64) as usize];
        hash /= ALPHABET.len() as u64;
    }
    String::from_utf8(result.to_vec()).expect("alphabet is ASCII")
}

#[cfg(test)]
mod tests {
    #[test]
    fn ux_cli_19_undo_code_is_stable_and_unambiguous() {
        assert_eq!(super::undo_code("page", "page_1", 2), "7w539s");
        assert_ne!(
            super::undo_code("page", "page_1", 2),
            super::undo_code("page", "page_1", 3)
        );
    }
}
