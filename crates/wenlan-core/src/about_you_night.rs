// SPDX-License-Identifier: Apache-2.0
//! What a night adds to the person's About you page (UX-YOU-3): one more
//! question in the reading a night already does of their conversations.

use crate::about_you::{same_fact, Store, WENLAN};
use crate::conversation_intake::{answer_index, dream_lines, json_object, FoundConversation};
use serde::Deserialize;
use wenlan_types::about_you::AboutYouFact;

/// Most facts one reading adds. A page that is still empty may start from
/// what the person said before, so its first reading may add more.
const MAX_FACTS: usize = 2;
const MAX_FIRST_FACTS: usize = 8;
/// Most earlier facts an empty page is started from.
pub const MAX_BEFORE: usize = 30;

/// The page as a night's reading sees it.
#[derive(Debug, Clone, Default)]
pub struct NightPage {
    lines: Vec<String>,
    /// When each of them was written.
    written_at: Vec<i64>,
    taken_off: Vec<String>,
    /// Lines a newer fact took the place of, and when.
    replaced: Vec<(String, i64)>,
    /// What the person said about themself before there was a page.
    before: Vec<String>,
}

impl NightPage {
    /// `before` is used only for a page nobody has written yet.
    pub fn of(store: &Store, before: Vec<String>) -> Self {
        let replaced = store.replaced();
        let mut taken_off = store.taken_off();
        taken_off.retain(|line| !replaced.iter().any(|(old, _)| same_fact(old, line)));
        Self {
            lines: store.page().lines,
            written_at: store.written_at(),
            taken_off,
            replaced,
            before: if store.is_new() { before } else { Vec::new() },
        }
    }

    fn most(&self) -> usize {
        if self.before.is_empty() {
            MAX_FACTS
        } else {
            MAX_FIRST_FACTS
        }
    }

    /// Goes after the night's own prompt, whose answer gets one more field.
    /// `conversations` are the ones that prompt holds, in its order.
    pub fn question(&self, language: &str, conversations: &[FoundConversation]) -> String {
        let list = |lines: &[String], mark: &str| {
            if lines.is_empty() {
                return "(none)".to_owned();
            }
            lines
                .iter()
                .enumerate()
                .map(|(i, line)| match mark {
                    "" => format!("- {line}"),
                    _ => format!("{mark}{i}: {line}"),
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let lines: Vec<String> = self
            .lines
            .iter()
            .zip(&self.written_at)
            .map(|(line, at)| format!("{line} (written {})", day(*at)))
            .collect();
        let replaced: Vec<String> = self
            .replaced
            .iter()
            .map(|(line, at)| format!("{line} (until {})", day(*at)))
            .collect();
        let chats = conversations
            .iter()
            .enumerate()
            .map(|(i, chat)| match (day(chat.first_at), day(chat.last_at)) {
                (first, last) if first == last => format!("C{i} on {last}"),
                (first, last) => format!("C{i} from {first} to {last}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let (before, or_before) = if self.before.is_empty() {
            (String::new(), "")
        } else {
            (
                format!(
                    "\nWhat the person said about themself before; the page is still empty, so start it from these, the newest first; where two disagree, the newer one is true:\n{}\n",
                    list(&self.before, "B")
                ),
                " or \"B0\"",
            )
        };
        let most = self.most();
        format!(
            "\n\nThe same JSON object gets one more field, \"about\": facts for the person's own page \
about themself. Every AI tool of theirs reads that page at the start of every chat, whatever the \
chat is about.\nOn the page now:\n{}\nTaken off the page; never write these again, in any words:\n{}\n\
True once, until a newer fact took its place; write one again only when the person said later that \
it is true again:\n{}\n{before}\
When the conversations took place: {chats}. A conversation older than a line on the page does not \
change that line or add a fact that disagrees with it.\n\
Write a fact only when all of this holds: the person typed it about themself, in their own words (not \
a text they pasted, not something about someone else, never what an assistant typed for them); it \
will still be true in months, or it is a plan with an end that is on now; and it would help an AI \
tool in almost any chat, not only in this work. Such as: what they do, where they live, the \
languages they use, what they are good at or new to. Do not guess one from what they work on. \
Leave out: how AI tools should work for them (that is a preference), anything about one project, \
and anything about health, money, family, religion, politics or other people. Most conversations \
hold no such fact, and an empty list is the usual answer. One short sentence each, at most 12 \
words, without \"the user\" or a name, in {language}: what is true now, not how it came about or \
what it was before. Leave out what the page already says; when a line \
there is no longer true, name it in \"replaces\". Give a plan its last day in \"until\". Say in \"kind\" what each fact is \
about: \"work\", \"place\", \"language\", \"skill\", \"interest\", \"plan\" or \"other\". It is \
\"private\" whenever it tells anything of health, money, family, religion, politics or other \
people, whatever else it is about too; private facts are thrown away. At most {most}.\n\
\"about\": [{{\"fact\": string, \"kind\": string, \"line\": \"L0\"{or_before}, \"replaces\": \"A0\" or null, \"until\": \
\"YYYY-MM-DD\" or null}}]",
            list(&lines, "A"),
            list(&self.taken_off, ""),
            list(&replaced, ""),
        )
    }

    /// The facts in a night's answer. One that names no line the person
    /// typed themself is dropped, and so is one that is private or does not
    /// say what it is about: every AI tool would read it, unasked.
    pub fn facts(&self, answer: &str, conversations: &[FoundConversation]) -> Vec<AboutYouFact> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(default)]
            about: Vec<serde_json::Value>,
        }
        #[derive(Deserialize)]
        struct Fact {
            fact: String,
            #[serde(default)]
            kind: String,
            line: String,
            #[serde(default)]
            replaces: Option<String>,
            #[serde(default)]
            until: Option<String>,
        }
        let Some(answer) =
            json_object(answer).and_then(|text| serde_json::from_str::<Answer>(text).ok())
        else {
            return Vec::new();
        };
        let lines = dream_lines(conversations);
        let mut replaced = std::collections::HashSet::new();
        answer
            .about
            .into_iter()
            .filter_map(|fact| serde_json::from_value::<Fact>(fact).ok())
            .filter(|fact| MAY_BE_KEPT.contains(&fact.kind.as_str()))
            .filter_map(|fact| {
                let typed = answer_index(&fact.line, 'L', lines.len())
                    .map(|n| &lines[n])
                    .filter(|(owner, _)| !conversations[*owner].on_behalf)
                    .map(|(_, text)| text.clone());
                let said = typed.or_else(|| {
                    answer_index(&fact.line, 'B', self.before.len()).map(|n| self.before[n].clone())
                })?;
                let replaces = fact
                    .replaces
                    .and_then(|id| answer_index(&id, 'A', self.lines.len()));
                // What was said before a line was written does not make it out
                // of date. Lines carry no time, so the whole chat must be later.
                let said_at = answer_index(&fact.line, 'L', lines.len())
                    .map(|n| conversations[lines[n].0].first_at);
                if let (Some(n), Some(said_at)) = (replaces, said_at) {
                    if self.written_at.get(n).is_some_and(|at| *at > said_at) {
                        return None;
                    }
                }
                // Two facts for one line: the first one stands.
                if replaces.is_some_and(|n| !replaced.insert(n)) {
                    return None;
                }
                let true_again = said_at.is_some_and(|said_at| {
                    let again =
                        |(old, at): &(String, i64)| *at < said_at && same_fact(old, &fact.fact);
                    self.replaced.iter().any(again)
                });
                Some(AboutYouFact {
                    fact: fact.fact,
                    said,
                    replaces: replaces.map(|n| self.lines[n].clone()),
                    until: fact.until,
                    said_again: true_again,
                })
            })
            .take(self.most())
            .collect()
    }
}

/// What a night may write about. Anything else, "private" first, is dropped.
const MAY_BE_KEPT: [&str; 7] = [
    "work", "place", "language", "skill", "interest", "plan", "other",
];

fn day(at: i64) -> String {
    use chrono::{Local, TimeZone};
    let at = Local.timestamp_opt(at, 0).single().unwrap_or_default();
    at.format("%Y-%m-%d").to_string()
}

/// Put a night's facts on the page, as one change the person is told of once.
/// A fact the page refuses is left out; the others still go on.
pub fn keep(store: &mut Store, facts: Vec<AboutYouFact>) {
    let fits: Vec<AboutYouFact> = facts
        .into_iter()
        .filter(|fact| match store.accepts(fact) {
            Ok(()) => true,
            Err(error) => {
                log::info!("[about you] a fact was left out: {error}");
                false
            }
        })
        .collect();
    if fits.is_empty() {
        return;
    }
    if let Err(error) = store.change(&fits, &[], WENLAN) {
        log::warn!("[about you] the night's facts were not kept: {error}");
    }
}

#[cfg(test)]
#[path = "about_you_night_test.rs"]
mod tests;
