// SPDX-License-Identifier: Apache-2.0
//! Stable short identifiers for undoable changes, and what the card's Undo
//! button takes back.

use crate::personal_rules::AiToolUndoRequest;

/// One change the Undo on a card takes back. Each names the version it undoes,
/// so an item that changed again since stays as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoStep {
    /// Put version `back_to` of a page back over version `version`.
    PageText {
        id: String,
        version: i64,
        back_to: i64,
        /// The version holds words the person asked for, so putting the
        /// earlier one back is done as their ask: the press is one.
        persons: bool,
    },
    /// A page this chat added, archived again at `version`.
    AddedPage {
        id: String,
        version: i64,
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
    /// Put the page's file, now at `storage_path`, back in `folder`.
    MovedPage {
        id: String,
        storage_path: String,
        folder: String,
    },
    /// `version` names that one forgetting, not a later one.
    ForgottenMemory {
        id: String,
        version: i64,
    },
    /// Forget a memory that still says `content`.
    SavedMemory {
        id: String,
        content: String,
    },
    /// Take a rule off the page Wenlan keeps saved rules on.
    SavedRule {
        id: String,
    },
    /// Save a removed rule again, as it was.
    RemovedRule {
        text: String,
        was: crate::RemovedRule,
    },
    CreatedFolder {
        path: String,
    },
    /// Give the folder now at `path` its old name back.
    RenamedFolder {
        path: String,
        name: String,
    },
    /// A change to the person's own rules.
    Rules(AiToolUndoRequest),
    /// The newest save of a skill. Wenlan takes several saves in a row back
    /// as one: `saves` of them, of which this card shows `shown`.
    Skill {
        code: String,
        saves: usize,
        shown: usize,
        /// The tool that keeps the words, since the change was made there.
        stays_in: Option<String>,
    },
}

impl UndoStep {
    /// The page this step changes and the version it takes back.
    pub fn page(&self) -> Option<(&str, i64)> {
        match self {
            Self::PageText { id, version, .. }
            | Self::AddedPage { id, version }
            | Self::PageTitle { id, version, .. }
            | Self::PageSpace { id, version, .. }
            | Self::ArchivedPage { id, version } => Some((id, *version)),
            _ => None,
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
            | Self::AddedPage { version, .. }
            | Self::PageTitle { version, .. }
            | Self::PageSpace { version, .. }
            | Self::ArchivedPage { version, .. } => *version = now,
            _ => {}
        }
        self
    }

    /// One step that takes back this change and `next`, made right after it to
    /// the same page or skill. `None` when nothing takes back exactly both.
    pub fn then(&self, next: &Self) -> Option<Self> {
        match (self, next) {
            (
                Self::PageText {
                    version,
                    back_to,
                    persons,
                    ..
                },
                Self::PageText {
                    id,
                    version: newest,
                    back_to: middle,
                    persons: also,
                },
            ) if middle == version => Some(Self::PageText {
                id: id.clone(),
                version: *newest,
                back_to: *back_to,
                persons: *persons || *also,
            }),
            // Words the person asked for since are theirs: the page stays.
            (
                Self::AddedPage { id, version },
                Self::PageText {
                    version: newest,
                    back_to,
                    persons: false,
                    ..
                },
            ) if back_to == version => Some(Self::AddedPage {
                id: id.clone(),
                version: *newest,
            }),
            // Its new title or Space goes with the page.
            (
                Self::AddedPage { id, version },
                Self::PageTitle {
                    version: newest, ..
                }
                | Self::PageSpace {
                    version: newest, ..
                },
            ) if version + 1 == *newest => Some(Self::AddedPage {
                id: id.clone(),
                version: *newest,
            }),
            (Self::AddedPage { .. }, Self::MovedPage { .. }) => Some(self.clone()),
            (
                Self::Skill { saves, shown, .. },
                Self::Skill {
                    code,
                    saves: all,
                    shown: more,
                    stays_in,
                },
            ) if saves + more == *all => Some(Self::Skill {
                code: code.clone(),
                saves: *all,
                shown: shown + more,
                stays_in: stays_in.clone(),
            }),
            _ => None,
        }
    }

    /// Whether it takes back what the card shows and nothing older.
    pub fn fits_the_card(&self) -> bool {
        !matches!(self, Self::Skill { saves, shown, .. } if saves != shown)
    }
}

/// The page or skill an item on the card is about, so that several changes to it in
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

/// The code of a rule line shared from one tool. The same line shared again
/// has the same id, so its code counts the time: an older card does not take
/// the newer share back.
pub fn shared_rule_code(id: &str, at: u64) -> String {
    undo_code("rules", id, i64::try_from(at).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::UndoStep;

    #[test]
    fn ux_chat_30_two_changes_undo_as_one_only_when_that_takes_back_exactly_both() {
        let text = |back_to, version, persons| UndoStep::PageText {
            id: "p".into(),
            version,
            back_to,
            persons,
        };
        assert_eq!(
            text(1, 2, true).then(&text(2, 3, false)),
            Some(text(1, 3, true))
        );
        assert_eq!(text(1, 2, false).then(&text(3, 4, false)), None);

        let added = |version| UndoStep::AddedPage {
            id: "p".into(),
            version,
        };
        assert_eq!(added(1).then(&text(1, 2, false)), Some(added(2)));
        assert_eq!(added(1).then(&text(1, 2, true)), None);
        assert_eq!(added(1).then(&text(2, 3, false)), None);
        let renamed = |version| UndoStep::PageTitle {
            id: "p".into(),
            version,
            title: "Plan".into(),
        };
        let moved = UndoStep::PageSpace {
            id: "p".into(),
            version: 3,
            space: None,
        };
        assert_eq!(added(1).then(&renamed(2)), Some(added(2)));
        assert_eq!(added(1).then(&renamed(3)), None);
        assert_eq!(added(2).then(&moved), Some(added(3)));

        let skill = |code: &str, saves, shown| UndoStep::Skill {
            code: code.into(),
            saves,
            shown,
            stays_in: None,
        };
        let both = skill("a", 1, 1).then(&skill("b", 2, 1)).unwrap();
        assert_eq!(both, skill("b", 2, 2));
        assert!(both.fits_the_card());
        // An older save, on another card, would go too.
        assert!(!skill("b", 2, 1).fits_the_card());
    }

    #[test]
    fn ux_cli_19_undo_code_is_stable_and_unambiguous() {
        assert_eq!(super::undo_code("page", "page_1", 2), "7w539s");
        assert_ne!(
            super::undo_code("page", "page_1", 2),
            super::undo_code("page", "page_1", 3)
        );
    }
}
