// SPDX-License-Identifier: Apache-2.0
//! What changed in Wenlan since the person was last shown their changes:
//! made by an AI tool or by Wenlan itself, on no card yet (UX-ASK-6, UX-ASK-9).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::personal_rules::PersonalRuleLayer;
use crate::responses::{PageHistoryItem, PageHistoryKind};
use crate::rulesync::{AppliedChangeFrom, ToolChangeSentLine};
use crate::rulesync_skill::SkillUndo;
use crate::text_change::{text_changes, TextChanges};
use crate::undo::undo_code;

/// Later changes remembered as told one by one, the newest ones.
const MOST_CODES: usize = 5_000;

/// What the person has been shown. Every change up to `until` counts as told,
/// and so do the later ones named in `codes`: a chat's own card tells its
/// changes while another chat still has older ones to tell.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    /// Unix seconds.
    pub until: i64,
    /// Each with the Unix second it was told.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub codes: BTreeMap<String, i64>,
}

/// The answer to "what has the person not been told yet?".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntoldChanges {
    /// Newest first.
    pub pages: Vec<UntoldPage>,
    /// Skills whose newest text Wenlan gave to the person's tools, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<UntoldSkill>,
    /// Rules Wenlan or an AI tool changed by itself, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<UntoldRule>,
    /// Unix seconds: a card that shows this list tells everything up to here.
    /// Absent for a chat held to one Space, which tells only what it lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// More changed than fits on a card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// A card was drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToldRequest {
    /// [`UntoldChanges::until`] of the list it showed, if it showed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// The changes it showed: of its own chat, and from the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codes: Vec<String>,
}

/// One skill, however many saves its newest text took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntoldSkill {
    pub undo: SkillUndo,
    /// Names each change here, for [`Told::codes`].
    pub codes: Vec<String>,
    /// Changes before the one `line` has the words of.
    #[serde(default)]
    pub not_shown: usize,
    /// Its Undo also takes back a save this chat was already told of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shown_before: bool,
    /// The AI tool that saved it, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub line: ToolChangeSentLine,
}

/// One change to the person's rules that nobody asked them about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntoldRule {
    /// Names it for [`Told::codes`] and for the Undo of a card.
    pub code: String,
    pub kind: UntoldRuleKind,
    #[serde(default, skip_serializing_if = "AppliedChangeFrom::is_pages")]
    pub from: AppliedChangeFrom,
    /// The AI tool that made it, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The rules it changed, for [`UntoldRuleKind::Changed`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<PersonalRuleLayer>,
    /// The other tools that got it, for [`UntoldRuleKind::Shared`], and those
    /// that wait for the person's review first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    pub text: TextChanges,
    /// The rules read differently since, so Undo would take that back too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved_on: bool,
    /// Unix seconds.
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UntoldRuleKind {
    /// The person's own words on their pages became rules.
    Added,
    /// Wenlan stopped sending lines that were not the person's words.
    TakenOut,
    /// An AI tool's plain change.
    Changed,
    /// A line added in one tool's own file went to the others.
    Shared,
}

/// One page, however often it changed since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntoldPage {
    pub id: String,
    pub title: String,
    /// The AI tool that made the newest change, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Unix seconds of the newest change.
    pub at: i64,
    /// The page did not exist before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    /// An AI tool archived it. Undo puts it back from `version`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextChanges>,
    /// The version these changes left, and the one Undo puts back: 0 for an
    /// added page, which had none. Without one, taking the change back would
    /// take something else too.
    pub version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_to: Option<i64>,
    /// It holds words the person asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persons: bool,
    /// Names each change here, for [`Told::codes`].
    pub codes: Vec<String>,
}

impl Told {
    /// Whether a change made at `at`, named `code`, was told.
    pub fn covers(&self, at: i64, code: &str) -> bool {
        // The same edit made again after an undo has the same name.
        at <= self.until || self.codes.get(code).is_some_and(|told| at <= *told)
    }

    /// A card showed `shown` at `now`.
    pub fn tell(&mut self, shown: ToldRequest, now: i64) {
        self.codes
            .extend(shown.codes.into_iter().map(|code| (code, now)));
        // Never back, and never past now: what is still to come is untold.
        self.until = self.until.max(shown.until.unwrap_or(0).min(now));
        // What was told by then had happened by then.
        self.codes.retain(|_, at| *at > self.until);
        // Only a chat held to one Space never moves `until`.
        if self.codes.len() > MOST_CODES {
            let mut times: Vec<_> = self.codes.values().copied().collect();
            times.sort_unstable_by(|a, b| b.cmp(a));
            let oldest = times[MOST_CODES];
            self.codes.retain(|_, at| *at > oldest);
        }
    }

    /// The same for a page that is archived at version `current`.
    pub fn archived_page(
        &self,
        id: &str,
        title: &str,
        current: i64,
        history: &[PageHistoryItem],
    ) -> Option<UntoldPage> {
        let archived = history
            .iter()
            .find(|item| item.kind == PageHistoryKind::Archived && item.version == Some(current))?;
        // Only what an AI tool did; an archive with no name on it can be the
        // person's own.
        let by = archived.edited_by.as_deref()?.strip_prefix("ai:")?;
        let code = undo_code("page", id, current);
        (!self.covers(archived.at, &code)).then(|| UntoldPage {
            id: id.to_owned(),
            title: title.to_owned(),
            by: Some(by.to_owned()),
            at: archived.at,
            added: false,
            archived: true,
            text: None,
            version: current,
            back_to: Some(current - 1),
            persons: false,
            codes: vec![code],
        })
    }

    /// What is still untold of a page at version `current`, from its history
    /// with texts.
    pub fn page(
        &self,
        id: &str,
        title: &str,
        current: i64,
        history: &[PageHistoryItem],
    ) -> Option<UntoldPage> {
        let mut writes: Vec<_> = history
            .iter()
            .filter(|item| {
                matches!(
                    item.kind,
                    PageHistoryKind::PersonEdit | PageHistoryKind::AiEdit
                )
            })
            .filter_map(|item| Some((item.version?, item)))
            .collect();
        // Wenlan looked for sources: it wrote source numbers, or when it found
        // none a second line for the version it looked at. Never news itself.
        let sources =
            |item: &PageHistoryItem| item.edited_by.as_deref() == Some("citation_backfill");
        writes.sort_by_key(|(version, item)| (*version, sources(item), item.at));
        writes.dedup_by_key(|(version, _)| *version);
        let code = |version| undo_code("page", id, version);
        // Taken back since by putting an earlier version back.
        let undone = |version: i64| {
            writes.iter().any(|(later, item)| {
                *later > version && item.restored_from.is_some_and(|old| old < version)
            })
        };
        let untold = |(version, item): &(i64, &PageHistoryItem)| {
            item.kind == PageHistoryKind::AiEdit
                && !sources(item)
                // An undo takes a change back; it is none of its own.
                && item.restored_from.is_none()
                && !undone(*version)
                // The person's yes, links that follow a new title, and a rule
                // they asked to keep. A new title or Space changes no words.
                && !matches!(
                    item.edited_by.as_deref(),
                    Some("revision_accept" | "link_rename" | "title_rename" | "space_move" | "rule_save")
                )
                && !self.covers(item.at, &code(*version))
        };
        // Untold changes in a row are one step, with the source numbers they
        // got. Somebody else's write, a told one or a version no longer on
        // record comes between two steps.
        let mut steps: Vec<std::ops::RangeInclusive<usize>> = Vec::new();
        for at in 0..writes.len() {
            let news = untold(&writes[at]);
            match steps.last_mut() {
                Some(step)
                    if (news || sources(writes[at].1))
                        && *step.end() + 1 == at
                        && writes[at - 1].0 + 1 == writes[at].0 =>
                {
                    *step = *step.start()..=at;
                }
                _ if news => steps.push(at..=at),
                _ => {}
            }
        }
        // The version right before a step, or nothing to compare it with.
        let before = |step: &std::ops::RangeInclusive<usize>| {
            let earlier = &writes[step.start().checked_sub(1)?];
            (earlier.0 + 1 == writes[*step.start()].0).then_some(earlier)
        };
        // Changed there and back.
        steps.retain(|step| {
            before(step).is_none_or(|(_, before)| {
                before.text.is_none() || before.text != writes[*step.end()].1.text
            })
        });
        let (first, last) = (steps.first()?, steps.last()?);
        let version = writes[*last.end()].0;
        let told_here = || {
            let all = steps.iter().cloned().flatten().map(|at| writes[at]);
            all.filter(|write| untold(write))
        };
        let (_, newest) = told_here().next_back()?;
        let added = *first.start() == 0 && writes[0].0 <= 1;
        let text = steps
            .iter()
            .filter_map(|step| {
                let (_, old) = before(step)?;
                text_changes(old.text.as_deref()?, writes[*step.end()].1.text.as_deref()?)
            })
            .reduce(TextChanges::and);
        Some(UntoldPage {
            id: id.to_owned(),
            title: title.to_owned(),
            by: newest.agent.clone().or_else(|| newest.edited_by.clone()),
            at: newest.at,
            added,
            archived: false,
            text: text.filter(|_| !added),
            version,
            // One Undo takes back all this tells, and nothing else.
            back_to: match before(last) {
                _ if steps.len() > 1 || version != current => None,
                Some((version, before)) => before.text.is_some().then_some(*version),
                None => added.then_some(0),
            },
            persons: told_here().any(|(_, item)| item.person_asked.is_some()),
            codes: told_here().map(|(version, _)| code(version)).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(kind: PageHistoryKind, version: i64, text: &str) -> PageHistoryItem {
        PageHistoryItem {
            kind,
            at: version * 10,
            version: Some(version),
            edited_by: None,
            agent: (kind == PageHistoryKind::AiEdit).then(|| "codex".into()),
            delta_summary: None,
            text: Some(text.into()),
            source: None,
            changed_sentences: None,
            person_asked: None,
            restored_from: None,
            first_version: None,
            decision: None,
            left_out: Vec::new(),
        }
    }

    impl Told {
        fn of(&self, history: &[PageHistoryItem]) -> Option<UntoldPage> {
            let current = history.iter().filter_map(|item| item.version).max();
            self.page("p", "Plan", current?, history)
        }
    }

    fn told(until: i64) -> Told {
        Told {
            until,
            ..Told::default()
        }
    }

    fn shown(version: i64) -> ToldRequest {
        ToldRequest {
            until: None,
            codes: vec![undo_code("page", "p", version)],
        }
    }

    #[test]
    fn ux_ask_9_the_mark_moves_only_forward_and_forgets_what_it_covers() {
        let mut told = told(10);
        told.tell(shown(2), 20);
        told.tell(shown(3), 30);
        let until = |until| ToldRequest {
            until: Some(until),
            codes: vec![],
        };
        told.tell(until(20), 40);
        assert_eq!((told.until, told.codes.len()), (20, 1));
        told.tell(until(5), 40);
        assert_eq!(told.until, 20);
        told.tell(until(99), 40);
        assert_eq!((told.until, told.codes.len()), (40, 0));
    }

    #[test]
    fn ux_ask_9_the_same_change_made_again_is_told_again() {
        let mut told = told(10);
        let codes = vec!["eli5".to_owned()];
        told.tell(ToldRequest { until: None, codes }, 20);
        assert!(told.covers(20, "eli5"));
        assert!(!told.covers(21, "eli5"));
    }

    use PageHistoryKind::{AiEdit, PersonEdit};

    #[test]
    fn ux_ask_6_several_updates_of_a_page_are_one_change_with_one_undo() {
        let history = [
            write(AiEdit, 3, "We launch on Friday."),
            write(AiEdit, 2, "We launch on Tuesday."),
            write(PersonEdit, 1, "We launch on Monday."),
        ];
        let page = told(15).of(&history).unwrap();
        assert_eq!((page.version, page.back_to), (3, Some(1)));
        assert_eq!(page.codes.len(), 2);
        let shown = &page.text.unwrap().shown[0];
        assert_eq!(shown.old.as_deref(), Some("We launch on Monday."));
        assert_eq!(shown.new.as_deref(), Some("We launch on Friday."));

        // The first one was told already.
        let page = told(20).of(&history).unwrap();
        assert_eq!((page.version, page.back_to), (3, Some(2)));
        assert_eq!(told(30).of(&history), None);
    }

    #[test]
    fn ux_ask_9_a_change_a_card_showed_is_not_told_again() {
        let history = [
            write(AiEdit, 3, "We launch on Friday."),
            write(AiEdit, 2, "We launch on Tuesday."),
            write(PersonEdit, 1, "We launch on Monday."),
        ];
        let mut told = told(15);
        told.tell(shown(3), 40);
        let page = told.of(&history).unwrap();
        // The change after it is somebody else's to take back.
        assert_eq!((page.version, page.back_to), (2, None));
        assert_eq!(
            page.text.unwrap().shown[0].new.as_deref(),
            Some("We launch on Tuesday.")
        );
        told.tell(shown(2), 40);
        assert_eq!(told.of(&history), None);
    }

    #[test]
    fn ux_ask_6_the_persons_own_edits_are_never_told_or_undone() {
        let history = [
            write(PersonEdit, 3, "We launch on Friday, I think."),
            write(AiEdit, 2, "We launch on Tuesday."),
            write(PersonEdit, 1, "We launch on Monday."),
        ];
        let page = told(5).of(&history).unwrap();
        assert_eq!((page.version, page.back_to), (2, None));
        assert_eq!(
            page.text.unwrap().shown[0].new.as_deref(),
            Some("We launch on Tuesday.")
        );
        assert_eq!(told(5).of(&history[2..]), None);
    }

    #[test]
    fn ux_ask_6_an_undone_change_and_a_yes_are_not_told() {
        let mut undone = write(AiEdit, 3, "We launch on Monday.");
        undone.restored_from = Some(1);
        let mut accepted = write(AiEdit, 2, "We launch on Tuesday.");
        accepted.edited_by = Some("revision_accept".into());
        let first = write(PersonEdit, 1, "We launch on Monday.");
        assert_eq!(told(5).of(&[accepted, first.clone()]), None);
        // Undone right after: the page reads as it did.
        let history = [undone, write(AiEdit, 2, "We launch on Tuesday."), first];
        assert_eq!(told(5).of(&history), None);
    }

    #[test]
    fn ux_ask_6_a_new_page_is_told_as_added() {
        let history = [
            write(AiEdit, 2, "We launch on Tuesday."),
            write(AiEdit, 1, "We launch on Monday."),
        ];
        let page = told(5).of(&history).unwrap();
        assert!(page.added && page.text.is_none());
        assert_eq!((page.version, page.back_to), (2, Some(0)));
        // The person wrote on it since: it stays.
        let mine = write(PersonEdit, 3, "We launch on Friday, I think.");
        let history = [mine, history[1].clone()];
        let page = told(5).of(&history).unwrap();
        assert!(page.added && page.back_to.is_none());
    }

    #[test]
    fn ux_ask_6_undo_never_reaches_past_a_version_no_longer_on_record() {
        // Wenlan keeps the page's first version and its newest twenty.
        let mut history: Vec<_> = (11..=30)
            .rev()
            .map(|version| write(AiEdit, version, &format!("We launch in week {version}.")))
            .collect();
        history.push(write(PersonEdit, 1, "We launch on Monday."));
        let page = told(15).of(&history).unwrap();
        assert_eq!((page.version, page.back_to), (30, None));
        assert!(page.text.is_none() && !page.added);
        assert_eq!(page.codes.len(), 20);
    }

    #[test]
    fn ux_ask_6_looking_for_sources_does_not_make_the_persons_edit_wenlans() {
        let mut looked = write(AiEdit, 2, "We launch on Friday, I think.");
        looked.edited_by = Some("citation_backfill".into());
        looked.at = 25;
        let mine = write(PersonEdit, 2, "We launch on Friday, I think.");
        let first = write(PersonEdit, 1, "We launch on Monday.");
        assert_eq!(told(5).of(&[looked, mine, first]), None);
    }

    #[test]
    fn ux_ask_9_changes_around_the_persons_own_are_all_shown_before_they_count_as_told() {
        let history = [
            write(AiEdit, 4, "We launch on Friday. Ana leads. Budget is 9."),
            write(
                PersonEdit,
                3,
                "We launch on Friday. Ana leads. Budget is 5.",
            ),
            write(AiEdit, 2, "We launch on Friday. Bo leads. Budget is 5."),
            write(PersonEdit, 1, "We launch on Monday. Bo leads. Budget is 5."),
        ];
        let page = told(15).of(&history).unwrap();
        assert_eq!((page.version, page.back_to), (4, None));
        assert_eq!(page.codes.len(), 2);
        let text = page.text.unwrap();
        assert_eq!((text.count, text.shown.len()), (2, 2));
        assert_eq!(text.shown[0].new.as_deref(), Some("We launch on Friday."));
        assert_eq!(text.shown[1].new.as_deref(), Some("Budget is 9."));
    }

    #[test]
    fn ux_ask_9_what_was_told_one_by_one_does_not_pile_up() {
        let mut told = told(0);
        for at in 1..=3 {
            let codes = (0..MOST_CODES / 2).map(|n| format!("{at}-{n}")).collect();
            told.tell(ToldRequest { until: None, codes }, at);
        }
        assert!(told.codes.len() <= MOST_CODES);
        assert!(told.codes.contains_key("3-0") && !told.codes.contains_key("1-0"));
    }

    #[test]
    fn ux_ask_6_source_numbers_added_after_a_change_are_part_of_it() {
        let mut numbered = write(AiEdit, 3, "We launch on Friday. [1]");
        numbered.edited_by = Some("citation_backfill".into());
        let changed = write(AiEdit, 2, "We launch on Friday.");
        let first = write(PersonEdit, 1, "We launch on Monday.");
        let history = [numbered.clone(), changed, first.clone()];
        let page = told(15).of(&history).unwrap();
        assert_eq!((page.version, page.back_to), (3, Some(1)));
        assert_eq!(page.by.as_deref(), Some("codex"));
        assert_eq!((page.codes.len(), page.text.unwrap().count), (1, 1));
        // After the person's own change they are no news.
        let mine = write(PersonEdit, 2, "We launch on Friday.");
        assert_eq!(told(15).of(&[numbered, mine, first]), None);
        // Anything newer, such as the page put back from the archive: no Undo.
        let page = told(15).page("p", "Plan", 5, &history).unwrap();
        assert_eq!(page.back_to, None);
    }

    #[test]
    fn ux_ask_6_a_page_an_ai_tool_archived_is_told_until_shown() {
        let mut archived = write(PageHistoryKind::Archived, 3, "");
        archived.edited_by = Some("ai:codex".into());
        let history = [
            archived.clone(),
            write(AiEdit, 2, "We launch on Friday."),
            write(AiEdit, 1, "We launch on Monday."),
        ];
        let told_of = |told: &Told, history: &[_]| told.archived_page("p", "Plan", 3, history);
        let page = told_of(&told(15), &history).unwrap();
        assert!(page.archived && page.text.is_none());
        assert_eq!((page.by.as_deref(), page.version), (Some("codex"), 3));
        assert_eq!(told_of(&told(30), &history), None);
        let mut told_once = told(15);
        told_once.tell(shown(3), 40);
        assert_eq!(told_of(&told_once, &history), None);
        // Made since as well: they may have seen it elsewhere.
        assert!(told_of(&told(5), &history).is_some());
        // The person's own, and one with no name on it.
        for by in [Some("manual_edit".to_owned()), None] {
            archived.edited_by = by;
            assert_eq!(told_of(&told(15), &[archived.clone()]), None);
        }
    }
}
