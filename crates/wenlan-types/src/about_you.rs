// SPDX-License-Identifier: Apache-2.0
//! "About you": one short page of facts about the person, kept as `USER.md`
//! and given to their AI tools when a chat starts (UX-YOU-1).

use serde::{Deserialize, Serialize};

/// The page as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutYou {
    /// The whole page, as Markdown, without its title.
    pub text: String,
    /// The facts on it, one line each, top to bottom.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Changes whenever the page does.
    pub version: String,
    /// What an AI tool or Wenlan changed last, while it still stands and Undo
    /// can take it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_change: Option<AboutYouChange>,
    /// Changes Wenlan made by itself that nobody has told the person about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub untold: Vec<AboutYouChange>,
}

/// One change to the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutYouChange {
    pub id: String,
    /// Seconds since 1970.
    pub at: i64,
    /// The AI tool that made it, `wenlan` for one made in the night, and
    /// nothing for the person's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

/// `PUT /api/about-you`: the person's own edit of the whole page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AboutYouSaveRequest {
    pub text: String,
    /// The page as the person's editor last had it, so what an AI tool wrote
    /// since then is kept.
    pub base: String,
    /// The editor's own name for this save. Sent again after an answer that
    /// never came, the save is made once.
    #[serde(default)]
    pub id: String,
}

/// `POST /api/about-you/change`: what an AI tool changes when the person says
/// something about themself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AboutYouChangeRequest {
    #[serde(default)]
    pub add: Vec<AboutYouFact>,
    /// Lines to take off, as they stand on the page.
    #[serde(default)]
    pub remove: Vec<String>,
    /// From an app on the web, which never sends the person's exact words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub without_words: bool,
}

/// One fact to put on the page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AboutYouFact {
    /// One short sentence.
    pub fact: String,
    /// The person's own words it comes from. Blank only from a web app.
    #[serde(default)]
    pub said: String,
    /// The line on the page this takes the place of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// The last day it is true, `YYYY-MM-DD`, for a plan that ends. It goes
    /// under "Right now" and drops off after that day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// The person said it again after taking it off the page.
    #[serde(default)]
    pub said_again: bool,
}

/// `POST /api/about-you/undo`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AboutYouUndoRequest {
    /// The change to take back; the last one when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// What a change came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutYouChanged {
    pub page: AboutYou,
    /// Nothing when the page already said all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<AboutYouChange>,
    /// What to tell the person, in one sentence.
    pub told: String,
}

fn quoted(lines: &[String]) -> String {
    lines
        .iter()
        .map(|line| format!("“{line}”"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One change in one sentence, for the person.
pub fn told(change: &AboutYouChange) -> String {
    match (change.added.as_slice(), change.removed.as_slice()) {
        ([], []) => "Your About you page changed.".into(),
        ([], removed) => format!("Your About you page no longer says {}.", quoted(removed)),
        (added, []) => format!("Your About you page now says {}.", quoted(added)),
        (added, removed) => format!(
            "Your About you page now says {} instead of {}.",
            quoted(added),
            quoted(removed)
        ),
    }
}

/// Why a change was refused, in fixed words. They reach the AI tool as they
/// are, so none of them repeats a line of the page or a file's content.
pub mod refusal {
    pub const TOO_LONG_PAGE: &str = "That is too long for this page.";
    pub const RECORD_BROKEN: &str = "about-you.json in Wenlan's folder cannot be read. Move it away, then try again. Your page in USER.md stays as it is.";
    pub const NOTHING_GIVEN: &str = "Give a fact to add or a line to remove.";
    pub const NOT_ON_PAGE: &str =
        "That line is not on the page. Read the page and give the line as it stands there.";
    pub const NO_WORDS: &str = "Give the person's own words in `said`. Only what they said about themself goes on this page.";
    pub const TAKEN_OFF: &str = "That fact was taken off the page. Add it only if the person just said it again, with `said_again` true.";
    pub const NOTHING_TO_UNDO: &str = "There is nothing to undo on this page.";
    pub const CHANGED_AGAIN: &str = "That line changed again since. Change it on the page instead.";
    pub const NOT_A_PAGE: &str = "USER.md in Wenlan's folder is a link, a folder or too long to be this page. Move it away, then try again.";
    pub const NOT_TEXT: &str = "USER.md in Wenlan's folder is not plain text.";
    pub const EMPTY_FACT: &str = "Give one short sentence about the person.";
    pub const LONG_FACT: &str = "One fact is one short sentence on one line.";
    pub const HIDDEN_CHARACTERS: &str = "That line has hidden characters.";
    pub const HOLDS_A_KEY: &str = "That line looks like it holds a key or password.";
    pub const NOT_A_DAY: &str = "`until` is a day such as 2027-03-31.";
    pub const OVER: &str = "The day in `until` has passed, so that plan is over. Do not add it, unless the right last day is today or later.";
    pub const ONLY_HERE: &str =
        "About you is available only to this computer's person and their own AI tools.";

    pub fn is_fixed(reason: &str) -> bool {
        [
            TOO_LONG_PAGE,
            RECORD_BROKEN,
            NOTHING_GIVEN,
            NOT_ON_PAGE,
            NO_WORDS,
            TAKEN_OFF,
            NOTHING_TO_UNDO,
            CHANGED_AGAIN,
            NOT_A_PAGE,
            NOT_TEXT,
            EMPTY_FACT,
            LONG_FACT,
            HIDDEN_CHARACTERS,
            HOLDS_A_KEY,
            NOT_A_DAY,
            OVER,
            ONLY_HERE,
        ]
        .contains(&reason)
    }
}
