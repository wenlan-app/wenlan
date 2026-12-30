// SPDX-License-Identifier: Apache-2.0
//! Shared plain-text receipts.
use crate::text_change::{signed_line_changes, TextChanges};
use crate::undo::{ChangedPage, UndoStep};
use serde::{Deserialize, Serialize};

pub const UPDATED_RESULT_META_KEY: &str = "wenlan/updated";

const MEMORY_TITLE_MAX_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatedKind {
    Rule,
    Skill,
    Page,
    Memory,
    Folder,
    Source,
}

impl UpdatedKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rule => "Rule",
            Self::Skill => "Skill",
            Self::Page => "Page",
            Self::Memory => "Memory",
            Self::Folder => "Folder",
            Self::Source => "Source",
        }
    }

    fn plural(self) -> &'static str {
        match self {
            Self::Rule => "rules",
            Self::Skill => "skills",
            Self::Page => "pages",
            Self::Memory => "memories",
            Self::Folder => "folders",
            Self::Source => "sources",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatedToolState {
    UpToDate,
    NeedsReview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedToolTarget {
    pub tool: String,
    pub state: UpdatedToolState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedItem {
    pub kind: UpdatedKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<String>>,
    /// What happened: "created", "updated" or "removed", where the save says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Where it applies, as shown: "Space: Clinic" or "every Space".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_code: Option<String>,
    #[serde(skip)]
    pub undo_context: Option<String>,
    pub from: String,
    pub sent_to: Vec<UpdatedToolTarget>,
    /// Nothing changed yet: the change waits for the person's OK in Wenlan
    /// (a locked page, a skill or rules proposal, a gated memory or page edit).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
    /// Saved, but on a page marked not for AI tools: no tool is told it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_for_ai_tools: bool,
    /// What happened, as the card says it: "Page updated", "Renamed from Budget".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// Which of its sentences changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextChanges>,
    /// The rest of the change, which waits for the person or stayed out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<String>,
    /// What the change means for the person, in a sentence or two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Why it did not happen. `action` then names what was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_done: Option<String>,
    /// What the card's Undo takes back.
    #[serde(skip)]
    pub undo: Option<UndoStep>,
    #[serde(skip)]
    pub page: Option<ChangedPage>,
    /// Each page version this change left behind, by page.
    #[serde(skip)]
    pub wrote: Vec<(String, i64)>,
    /// The code of each skill save this is.
    #[serde(skip)]
    pub saved_as: Vec<String>,
    /// The waiting change this is, so that its answer is told in its place.
    #[serde(skip)]
    pub waits_as: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedCard {
    pub count: usize,
    /// The card's title when it has more than one item, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    pub items: Vec<UpdatedItem>,
    /// A rule change waiting for the person's answer, which the card asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_plan: Option<WaitingPlanQuestion>,
    /// What changed outside this chat and was on no card yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<EarlierChanges>,
    /// Of what changed outside this chat, what is never only counted: each
    /// with its old and new words and an Undo of its own (UX-ASK-5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apart: Vec<UpdatedItem>,
}

/// One line for all of it, and each change for a person who asks (UX-ASK-6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierChanges {
    /// "Meanwhile: 6 pages updated".
    pub line: String,
    pub items: Vec<UpdatedItem>,
}

impl EarlierChanges {
    /// `more`: not all that changed is in `items`.
    pub fn new(items: Vec<UpdatedItem>, more: bool) -> Option<Self> {
        if items.is_empty() {
            return None;
        }
        // "3 pages updated, 1 added, 1 rule changed": a bare count of changes
        // would not say what Wenlan did.
        let mut counts: Vec<(&UpdatedItem, usize)> = Vec::new();
        for item in &items {
            let alike = |known: &&mut (&UpdatedItem, usize)| {
                known.0.kind == item.kind && known.0.verb() == item.verb()
            };
            match counts.iter_mut().find(alike) {
                Some((_, count)) => *count += 1,
                None => counts.push((item, 1)),
            }
        }
        counts.sort_by_key(|(item, count)| (item.kind.label(), std::cmp::Reverse(*count)));
        let mut last = None;
        let what: Vec<_> = counts
            .into_iter()
            .map(|(item, count)| {
                let said_already = last.replace(item.kind) == Some(item.kind);
                match (said_already, count) {
                    (true, _) => format!("{count} {}", item.verb()),
                    (_, 1) => format!("1 {} {}", item.kind.label().to_lowercase(), item.verb()),
                    _ => format!("{count} {} {}", item.kind.plural(), item.verb()),
                }
            })
            .collect();
        Some(Self {
            line: format!(
                "Meanwhile: {}{}",
                what.join(", "),
                if more { ", and more" } else { "" }
            ),
            items: UpdatedCard::of_message(items).items,
        })
    }
}

/// What the card needs to ask about a waiting rule change. Only `question`
/// is shown; the id and fingerprint go back unchanged with the button's call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingPlanQuestion {
    pub question: String,
    pub plan_id: String,
    pub fingerprint: String,
    /// The card-only tool the "Turn on" button calls.
    pub answer_tool: String,
}

impl UpdatedItem {
    pub fn new(kind: UpdatedKind, title: impl Into<String>, from: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            before: None,
            after: None,
            changes: None,
            action: None,
            scope: None,
            open_url: None,
            open_line: None,
            undo_code: None,
            undo_context: None,
            from: from.into(),
            sent_to: Vec::new(),
            waiting: false,
            not_for_ai_tools: false,
            said: None,
            text: None,
            left_out: None,
            note: None,
            not_done: None,
            undo: None,
            page: None,
            wrote: Vec::new(),
            saved_as: Vec::new(),
            waits_as: None,
        }
    }

    /// "updated", "archived": the word for what happened, or was asked for.
    fn verb(&self) -> &str {
        match (self.kind, self.action.as_deref()) {
            (UpdatedKind::Memory | UpdatedKind::Source, Some("created") | None) => "saved",
            (UpdatedKind::Memory, Some("updated")) => "replaced",
            (_, Some("created")) => "added",
            (_, Some(action)) => action,
            (_, None) => "saved",
        }
    }

    pub fn set_undo(&mut self, opener: &Opener<'_>, code: String) {
        if opener.can_undo() && !self.waiting {
            self.undo_code = Some(code);
            self.undo_context = opener.command_context();
        }
    }

    /// Keep the original text for details and summarize the already-sanitized preview.
    pub fn set_rule_change(&mut self, before: String, after: String, diff: &str) {
        // One-line proposals can contain hidden characters too. Only the
        // daemon's preview makes these visible to the person deciding.
        let ending_changed = !before.is_empty()
            && !after.is_empty()
            && before.ends_with('\n') != after.ends_with('\n');
        let changes = rule_changes(diff, ending_changed);
        self.text = signed_line_changes(&changes);
        self.changes = Some(changes);
        self.before = (!before.is_empty()).then_some(before);
        self.after = (!after.is_empty()).then_some(after);
    }
}

impl UpdatedCard {
    /// It also shows what changed outside this chat.
    pub fn tells_of_others(&self) -> bool {
        self.earlier.is_some() || !self.apart.is_empty()
    }

    /// The card for one call. A call whose changes wait is drawn whole, with
    /// every line the person decides on, and so has no headline.
    pub fn new(items: Vec<UpdatedItem>) -> Self {
        let mut card = Self::of_message(items);
        if card.items.iter().any(|item| item.waiting) {
            card.headline = None;
        }
        card
    }

    /// The card for everything one message changed. What did not happen comes
    /// first, then what waits.
    pub fn of_message(mut items: Vec<UpdatedItem>) -> Self {
        items.sort_by_key(|item| (item.not_done.is_none(), !item.waiting));
        for item in &mut items {
            if item.waiting {
                item.said = Some("Waits for your OK".into());
            } else if item.said.is_some() {
                continue;
            } else if item.not_done.is_some() {
                item.said = Some(format!("Not {}", item.verb()));
            } else {
                item.said = Some(format!("{} {}", item.kind.label(), item.verb()));
            }
        }
        Self {
            count: items.len(),
            headline: headline(&items),
            items,
            waiting_plan: None,
            earlier: None,
            apart: Vec::new(),
        }
    }

    /// A card for a call that changed nothing it can show, so that its place
    /// in the chat is never an empty box.
    pub fn nothing() -> Self {
        Self {
            count: 0,
            headline: Some("No change to show".into()),
            items: Vec::new(),
            waiting_plan: None,
            earlier: None,
            apart: Vec::new(),
        }
    }
}

/// "6 pages updated", "2 of 3 pages archived" or "4 changes".
fn headline(items: &[UpdatedItem]) -> Option<String> {
    let (first, rest) = items.split_first()?;
    if rest.is_empty() {
        return None;
    }
    let all = items.len();
    if items.iter().all(|item| item.waiting) {
        return Some(format!("{all} changes wait for your OK"));
    }
    let done = items
        .iter()
        .filter(|item| item.not_done.is_none() && !item.waiting)
        .count();
    let alike = rest
        .iter()
        .all(|item| item.kind == first.kind && item.verb() == first.verb());
    let count = if done == all {
        all.to_string()
    } else {
        format!("{done} of {all}")
    };
    Some(match (alike, done == all) {
        (true, _) => format!("{count} {} {}", first.kind.plural(), first.verb()),
        (false, true) => format!("{count} changes"),
        (false, false) => format!("{count} changes made"),
    })
}

pub fn short_first_line(content: &str, max_chars: usize) -> String {
    let first = content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return "Memory".to_string();
    }
    let count = first.chars().count();
    if count <= max_chars {
        return first.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut clipped: String = first.chars().take(keep).collect();
    clipped.push('…');
    clipped
}

pub fn memory_title(content: &str) -> String {
    short_first_line(content, MEMORY_TITLE_MAX_CHARS)
}

/// "Wenlan · 1 thing updated", or "… waits for your OK" when nothing in the
/// card has changed yet. One tool call never mixes the two.
pub fn card_header(card: &UpdatedCard) -> String {
    let waiting = !card.items.is_empty() && card.items.iter().all(|item| item.waiting);
    let noun = if card.count == 1 { "thing" } else { "things" };
    let verb = match (waiting, card.count == 1) {
        (false, _) => "updated",
        (true, true) => "waits for your OK",
        (true, false) => "wait for your OK",
    };
    format!("Wenlan · {} {noun} {verb}", card.count)
}

// The daemon already redacts secrets and marks invisible characters in the
// plan diff. Keep its signed lines in order, including moves and repeated rules.
// Empty means the host must offer the full text instead of guessing a change.
#[doc(hidden)]
pub fn rule_changes(diff: &str, ending_changed: bool) -> Vec<String> {
    let mut changes: Vec<String> = Vec::new();
    for line in diff.lines().skip_while(|line| !line.starts_with("@@ ")) {
        if line.starts_with("@@ ") {
            continue;
        }
        if line == "\\ No newline at end of file" {
            if let Some(last) = changes.last_mut().filter(|_| ending_changed) {
                last.push_str(" [no final newline]");
            }
            continue;
        }
        if !line.starts_with(['-', '+']) {
            return Vec::new();
        }
        let (sign, text) = line.split_at(1);
        changes.push(if text.trim().is_empty() {
            format!("{sign}[whitespace: {text:?}]")
        } else {
            line.to_owned()
        });
    }
    changes
}

pub fn format_updated_text(card: &UpdatedCard) -> String {
    let single = card.items.len() == 1;
    let mut lines = Vec::new();
    if !single {
        lines.push(card_header(card));
    }
    for item in &card.items {
        let removed = item.action.as_deref() == Some("removed");
        let action = match (item.waiting, removed) {
            (true, true) => "removal waits for your OK",
            (true, false) => "waits for your OK",
            (false, _) => item.action.as_deref().unwrap_or("saved"),
        };
        if single {
            lines.push(format!(
                "Wenlan · {} {action}",
                item.kind.label().to_lowercase()
            ));
            let scope = item
                .scope
                .as_ref()
                .map(|s| format!(" · {s}"))
                .unwrap_or_default();
            // Older servers identify a removed rule only by its page.
            let quote = if removed && item.kind == UpdatedKind::Rule && item.scope.is_none() {
                ""
            } else {
                "\""
            };
            lines.push(format!("{quote}{}{quote}{scope}", item.title));
        } else {
            lines.push(format!(
                "{} {action}: \"{}\"",
                item.kind.label(),
                item.title
            ));
            if let Some(scope) = &item.scope {
                lines.push(format!("  {scope}"));
            }
        }
        if let Some(changes) = &item.changes {
            if changes.is_empty() {
                lines.push("  See the full change in Wenlan.".into());
            } else {
                lines.extend(changes.iter().map(|line| format!("  {line}")));
            }
        } else {
            if let Some(before) = &item.before {
                lines.push(format!("  before: {before}"));
            }
            if let Some(after) = &item.after {
                if after != &item.title {
                    lines.push(format!(
                        "  {}: {after}",
                        if item.waiting { "proposed" } else { "now" }
                    ));
                }
            }
        }
        if !item.waiting && item.not_for_ai_tools {
            lines.push("  not sent to AI tools: its page is marked not for AI tools".into());
        } else if !item.waiting && !item.sent_to.is_empty() {
            let chips: Vec<_> = item
                .sent_to
                .iter()
                .map(|target| match target.state {
                    UpdatedToolState::UpToDate => format!("✓ {}", target.tool),
                    UpdatedToolState::NeedsReview => format!("! {} needs review", target.tool),
                })
                .collect();
            lines.push(format!("  sent to: {}", chips.join(", ")));
        }
        if !removed || item.waiting {
            lines.extend(item.open_line.iter().map(|line| format!("  {line}")));
        }
        if !item.waiting {
            if let Some(code) = &item.undo_code {
                lines.push(format!(
                    "  Undo wenlan undo {code}{}",
                    item.undo_context.as_deref().unwrap_or("")
                ));
            }
        }
    }
    lines.join("\n")
}

/// One thing a receipt can open, by the addresses `wenlan open --target` takes.
#[derive(Debug, Clone)]
pub enum OpenItem<'a> {
    Page(&'a str),
    Memory(&'a str),
    Skill(&'a str),
    Rule(&'a str),
    /// One waiting rule change, by its plan id. The link only opens it.
    RuleChange(&'a str),
    Skills,
    /// Where changes that wait for the person's OK are answered.
    Review,
}

impl OpenItem<'_> {
    /// `kind/value` as the terminal takes it, or none where
    /// `wenlan_core::browser_open::OpenTarget` would refuse it.
    pub fn target(&self) -> Option<String> {
        let (kind, value, id) = match self {
            Self::Page(v) => ("page", *v, true),
            Self::Memory(v) => ("memory", *v, true),
            Self::Skill(v) => ("skill", *v, false),
            Self::Rule(v) => ("rule", *v, false),
            Self::RuleChange(v) => ("rule-change", *v, true),
            Self::Skills => return Some("skills".into()),
            Self::Review => return Some("review".into()),
        };
        let valid = if id {
            (1..=128).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        } else {
            (1..=512).contains(&value.encode_utf16().count())
                && !value.chars().any(char::is_control)
        };
        valid.then(|| format!("{kind}/{value}"))
    }
}

pub struct Opener<'a> {
    pub base_url: &'a str,
    pub over_web: bool,
    pub team_member: bool,
    pub in_terminal: bool,
}

impl Opener<'_> {
    /// Whether the address is this computer's own.
    fn is_loopback(&self) -> bool {
        let Some(rest) = self.base_url.strip_prefix("http://") else {
            return false;
        };
        let host = rest.split('/').next().unwrap_or_default();
        // `[::1]` has colons and no port.
        let name = match host.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
                name
            }
            _ => host,
        };
        matches!(name, "127.0.0.1" | "localhost" | "[::1]")
    }

    /// The item's web address on this computer, where one can work.
    pub fn web_address(&self, item: &OpenItem<'_>) -> Option<String> {
        if !self.is_loopback() {
            return None;
        }
        Self::address(self.base_url, item)
    }

    fn address(base_url: &str, item: &OpenItem<'_>) -> Option<String> {
        use std::fmt::Write;
        let target = item.target()?;
        let base = base_url.trim_end_matches('/');
        let (prefix, value) = target.split_once('/').unwrap_or((&target, ""));
        let mut fragment = prefix.to_string();
        if !value.is_empty() {
            fragment.push('/');
            for byte in value.bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                    fragment.push(char::from(byte));
                } else {
                    write!(fragment, "%{byte:02X}").expect("string write");
                }
            }
        }
        Some(format!("{base}/#/{fragment}"))
    }

    /// A command as any shell takes it, where a plain one reaches this
    /// connection's Wenlan. An AI tool cannot tell the person's terminal about
    /// another address, so it names none there.
    fn terminal(&self, command: &str) -> Option<String> {
        let base = self.base_url.trim_end_matches('/');
        let is_loopback = self.is_loopback();
        let default = matches!(base, "http://127.0.0.1:7878" | "http://localhost:7878");
        if is_loopback && (self.in_terminal || default) {
            Some(command.to_string())
        } else {
            None
        }
    }

    /// Whether `wenlan undo` can reach this Wenlan from the person's terminal.
    pub fn can_undo(&self) -> bool {
        !self.team_member && self.terminal("wenlan undo CODE").is_some()
    }

    /// The address a card or chat may link, and the receipt's Open line. A
    /// team member's connection has neither: both would open this computer's
    /// own library. Over the web the person may be on another device, so the
    /// line names the computer and nothing is linked.
    pub fn open_parts(&self, item: &OpenItem<'_>) -> (Option<String>, Option<String>) {
        if self.team_member {
            return (None, None);
        }
        let url = self.web_address(item);
        let address = Self::address(self.base_url, item);
        if self.over_web {
            let line =
                address.map(|address| format!("Open on the computer running Wenlan: {address}"));
            return (None, line);
        }
        if url.is_some() {
            (url.clone(), url.map(|address| format!("Open {address}")))
        } else {
            (
                None,
                address.map(|address| format!("Open on the computer running Wenlan: {address}")),
            )
        }
    }

    /// Which Wenlan a printed command is for, when it is not the default one.
    /// In words, so the command itself stays the same in every shell.
    pub fn command_context(&self) -> Option<String> {
        let base = self.base_url.trim_end_matches('/');
        (self.in_terminal
            && self.is_loopback()
            && !matches!(base, "http://127.0.0.1:7878" | "http://localhost:7878"))
        .then(|| format!(" (with WENLAN_HOST set to {base})"))
    }

    /// The line a plain tool reply ends with when the change has an undo. A
    /// team member has none: the code works on the owner's computer.
    pub fn undo_line(&self, code: &str) -> Option<String> {
        self.can_undo().then(|| {
            format!(
                "Undo wenlan undo {code}{}",
                self.command_context().unwrap_or_default()
            )
        })
    }

    /// The terminal command that answers what waits. The CLI takes it only for
    /// a Wenlan on its own computer, so a remote one has none.
    pub fn review_command(&self) -> Option<String> {
        self.web_address(&OpenItem::Skills)?;
        self.terminal(crate::rulesync_skill::PENDING_SKILLS_COMMAND)
    }

    /// Where a waiting rule change is answered, when it has no link of its own.
    pub fn answer_rule_line(&self) -> Option<String> {
        if self.team_member {
            return None;
        }
        let page = "Answer it on Wenlan's Rules page";
        Some(match self.review_command() {
            Some(command) => format!(
                "{page}, or run: {command}{}",
                self.command_context().unwrap_or_default()
            ),
            None => page.to_string(),
        })
    }
}

/// A rule on a locked page waits for the person; a saved or removed one
/// lists the tools the daemon's own reply says it reached.
fn finish_rule_item(
    item: &mut UpdatedItem,
    status: crate::SavedRuleStatus,
    reached: &[crate::RuleToolReached],
) {
    if status == crate::SavedRuleStatus::Waiting {
        item.waiting = true;
        return;
    }
    item.sent_to = reached
        .iter()
        .map(|reached| UpdatedToolTarget {
            tool: reached.tool.clone(),
            state: if reached.needs_review {
                UpdatedToolState::NeedsReview
            } else {
                UpdatedToolState::UpToDate
            },
        })
        .collect();
}

pub fn page_saved(
    id: &str,
    title: impl Into<String>,
    action: Option<&str>,
    scope: Option<String>,
    waiting: bool,
    from: impl Into<String>,
    opener: &Opener<'_>,
) -> UpdatedItem {
    let mut item = UpdatedItem::new(UpdatedKind::Page, title, from);
    item.action = action.map(str::to_owned);
    item.scope = scope;
    item.waiting = waiting;
    if action != Some("removed") {
        (item.open_url, item.open_line) = opener.open_parts(&OpenItem::Page(id));
    }
    item
}

pub fn skill_saved(
    name: impl Into<String>,
    action: Option<&str>,
    waiting: bool,
    from: impl Into<String>,
    opener: &Opener<'_>,
) -> UpdatedItem {
    let mut item = UpdatedItem::new(UpdatedKind::Skill, name, from);
    item.action = action.map(str::to_owned);
    item.waiting = waiting;
    if action != Some("removed") {
        let destination = if waiting {
            OpenItem::Skills
        } else {
            OpenItem::Skill(&item.title)
        };
        (item.open_url, item.open_line) = opener.open_parts(&destination);
    }
    item
}

pub fn rule_saved(
    text: &str,
    response: &crate::SaveRuleResponse,
    from: impl Into<String>,
    opener: &Opener<'_>,
) -> UpdatedItem {
    let mut item = UpdatedItem::new(UpdatedKind::Rule, text.to_string(), from);
    item.after = Some(text.to_string());
    item.action = Some("created".into());
    item.scope = Some(if response.space_name.is_empty() {
        "every Space".into()
    } else {
        format!("Space: {}", response.space_name)
    });
    // A rule waiting in a rule plan is not on its page yet.
    if response.status != crate::SavedRuleStatus::Waiting || response.revision_card_id.is_some() {
        (item.open_url, item.open_line) = opener.open_parts(&OpenItem::Page(&response.page_id));
    } else {
        item.open_line = opener.answer_rule_line();
    }
    item.waits_as.clone_from(&response.waiting_plan);
    if response.not_for_ai_tools && response.status != crate::SavedRuleStatus::Waiting {
        item.not_for_ai_tools = true;
    } else {
        finish_rule_item(&mut item, response.status, &response.sent_to);
    }
    item
}

pub fn rule_removed(
    response: &crate::RemoveRuleResponse,
    from: impl Into<String>,
    opener: &Opener<'_>,
) -> UpdatedItem {
    // Older daemons return only the page, not the removed sentence.
    let text = response
        .text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut item = UpdatedItem::new(
        UpdatedKind::Rule,
        text.map(str::to_owned)
            .unwrap_or_else(|| format!("a rule from {}", response.page_title.trim())),
        from,
    );
    if text.is_some() {
        item.scope = Some(format!("from {}", response.page_title.trim()));
    }
    item.action = Some("removed".into());
    item.waits_as.clone_from(&response.waiting_plan);
    if response.revision_card_id.is_some() {
        (item.open_url, item.open_line) = opener.open_parts(&OpenItem::Page(&response.page_id));
    } else if response.status == crate::SavedRuleStatus::Waiting {
        item.open_line = opener.answer_rule_line();
    }
    finish_rule_item(&mut item, response.status, &response.sent_to);
    item
}

pub fn memory_stored(
    content: &str,
    gated: bool,
    updated: bool,
    source_id: &str,
    space: Option<String>,
    from: impl Into<String>,
    opener: &Opener<'_>,
) -> UpdatedItem {
    let mut item = UpdatedItem::new(UpdatedKind::Memory, memory_title(content), from);
    item.waiting = gated;
    item.action = Some(if updated { "updated" } else { "created" }.into());
    item.scope = space.map(|space| format!("Space: {space}"));
    (item.open_url, item.open_line) = opener.open_parts(&if gated {
        OpenItem::Review
    } else {
        OpenItem::Memory(source_id)
    });
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(kind: UpdatedKind, title: &str, action: &str) -> UpdatedItem {
        let mut item = UpdatedItem::new(kind, title, "Claude Code chat");
        item.action = Some(action.into());
        item
    }

    #[test]
    fn ux_chat_30_several_changes_share_one_headline() {
        use UpdatedKind::{Memory, Page, Skill};
        let headline = |items| UpdatedCard::new(items).headline;
        assert_eq!(headline(vec![changed(Page, "A", "updated")]), None);
        assert_eq!(
            headline(vec![
                changed(Page, "A", "updated"),
                changed(Page, "B", "updated")
            ])
            .unwrap(),
            "2 pages updated"
        );
        assert_eq!(
            headline(vec![
                changed(Memory, "A", "created"),
                changed(Skill, "B", "created")
            ])
            .unwrap(),
            "2 changes"
        );
    }

    #[test]
    fn ux_chat_30_one_card_for_a_message_counts_what_waits_as_not_made() {
        let mut waiting = changed(UpdatedKind::Skill, "refund-check", "created");
        waiting.waiting = true;
        let made = changed(UpdatedKind::Page, "Billing", "updated");
        let card = UpdatedCard::of_message(vec![made.clone(), waiting.clone()]);
        assert_eq!(card.headline.as_deref(), Some("1 of 2 changes made"));
        assert_eq!(card.items[0].said.as_deref(), Some("Waits for your OK"));
        let card = UpdatedCard::of_message(vec![waiting.clone(), waiting.clone()]);
        assert_eq!(card.headline.as_deref(), Some("2 changes wait for your OK"));
        // One call's waiting changes keep their own card, with every line.
        assert_eq!(
            UpdatedCard::new(vec![waiting.clone(), waiting]).headline,
            None
        );
    }

    #[test]
    fn ux_chat_31_what_did_not_happen_comes_first_and_counts_as_not_done() {
        let mut refused = changed(UpdatedKind::Page, "Pricing", "archived");
        refused.not_done = Some("You edited it".into());
        let card = UpdatedCard::new(vec![
            changed(UpdatedKind::Page, "Office move", "archived"),
            changed(UpdatedKind::Page, "Press list", "archived"),
            refused,
        ]);
        assert_eq!(card.headline.as_deref(), Some("2 of 3 pages archived"));
        assert_eq!(card.items[0].title, "Pricing");
        assert_eq!(card.items[0].said.as_deref(), Some("Not archived"));
        assert_eq!(card.items[1].said.as_deref(), Some("Page archived"));
    }

    #[test]
    fn ux_cli_19_receipt_shows_undo_only_when_available() {
        let opener = Opener {
            base_url: "http://localhost:9000",
            over_web: false,
            team_member: false,
            in_terminal: true,
        };
        let mut item = page_saved(
            "p1",
            "Plan",
            Some("updated"),
            None,
            false,
            "Terminal",
            &opener,
        );
        assert!(!format_updated_text(&UpdatedCard::new(vec![item.clone()])).contains("Undo"));
        item.set_undo(&opener, "abcdef".into());
        assert!(format_updated_text(&UpdatedCard::new(vec![item.clone()]))
            .contains("  Undo wenlan undo abcdef"));
        item.action = Some("removed".into());
        assert!(format_updated_text(&UpdatedCard::new(vec![item])).contains("  Undo "));
        let mut waiting = page_saved(
            "p1",
            "Plan",
            Some("updated"),
            None,
            true,
            "Terminal",
            &opener,
        );
        waiting.set_undo(&opener, "abcdef".into());
        assert!(waiting.undo_code.is_none());
        let member = Opener {
            team_member: true,
            ..opener
        };
        let mut item = page_saved(
            "p1",
            "Plan",
            Some("updated"),
            None,
            false,
            "Terminal",
            &member,
        );
        item.set_undo(&member, "abcdef".into());
        assert!(item.undo_code.is_none());
    }

    #[test]
    fn ux_cli_18_receipts_have_one_wording() {
        let opener = Opener {
            base_url: "http://127.0.0.1:7878",
            over_web: false,
            team_member: false,
            in_terminal: true,
        };
        let text = |item| format_updated_text(&UpdatedCard::new(vec![item]));
        let page = |action, waiting| {
            page_saved(
                "page_1",
                "Plan",
                action,
                Some("Space: Work".into()),
                waiting,
                "Terminal",
                &opener,
            )
        };
        assert_eq!(
            text(page(Some("created"), false)),
            "Wenlan · page created\n\"Plan\" · Space: Work\n  Open http://127.0.0.1:7878/#/page/page_1"
        );
        assert_eq!(
            text(page(None, true)),
            "Wenlan · page waits for your OK\n\"Plan\" · Space: Work\n  Open http://127.0.0.1:7878/#/page/page_1"
        );
        let skill = |action, waiting| skill_saved("notes", action, waiting, "Terminal", &opener);
        assert_eq!(
            text(skill(Some("created"), false)),
            "Wenlan · skill created\n\"notes\"\n  Open http://127.0.0.1:7878/#/skill/notes"
        );
        assert_eq!(
            text(skill(Some("updated"), false)),
            "Wenlan · skill updated\n\"notes\"\n  Open http://127.0.0.1:7878/#/skill/notes"
        );
        assert_eq!(
            text(skill(None, true)),
            "Wenlan · skill waits for your OK\n\"notes\"\n  Open http://127.0.0.1:7878/#/skills"
        );
        let saved = crate::SaveRuleResponse {
            waiting_plan: None,
            status: crate::SavedRuleStatus::Saved,
            rule_id: Some("r1".into()),
            space_name: String::new(),
            page_id: "page_1".into(),
            page_title: "Rules".into(),
            saved_from: "Terminal".into(),
            revision_card_id: None,
            message: String::new(),
            not_for_ai_tools: false,
            sent_to: vec![crate::RuleToolReached {
                tool: "Codex".into(),
                needs_review: true,
            }],
        };
        let card = UpdatedCard::new(vec![rule_saved(
            "Ship on Tuesdays",
            &saved,
            "Terminal",
            &opener,
        )]);
        assert_eq!(
            format_updated_text(&card),
            "Wenlan · rule created\n\"Ship on Tuesdays\" · every Space\n  sent to: ! Codex needs review\n  Open http://127.0.0.1:7878/#/page/page_1"
        );
        let memory = memory_stored(
            "A note",
            false,
            false,
            "m1",
            Some("Work".into()),
            "Terminal",
            &opener,
        );
        assert_eq!(
            format_updated_text(&UpdatedCard::new(vec![memory])),
            "Wenlan · memory created\n\"A note\" · Space: Work\n  Open http://127.0.0.1:7878/#/memory/m1"
        );
        let removed = crate::RemoveRuleResponse {
            waiting_plan: None,
            status: crate::SavedRuleStatus::Removed,
            id: "r1".into(),
            text: Some("Ship on Tuesdays".into()),
            page_id: "page_1".into(),
            page_title: "Rules".into(),
            was: None,
            revision_card_id: None,
            message: String::new(),
            sent_to: vec![],
        };
        assert_eq!(
            format_updated_text(&UpdatedCard::new(vec![rule_removed(
                &removed, "Terminal", &opener
            )])),
            "Wenlan · rule removed\n\"Ship on Tuesdays\" · from Rules"
        );
    }

    #[test]
    fn opener_commands_and_addresses_follow_connection_context() {
        let item = OpenItem::Page("page_1");
        let cases = [
            (
                "http://localhost:7878",
                true,
                false,
                Some("http://localhost:7878/#/page/page_1"),
                Some("wenlan rules review"),
            ),
            (
                "http://127.0.0.1:7878",
                true,
                false,
                Some("http://127.0.0.1:7878/#/page/page_1"),
                Some("wenlan rules review"),
            ),
            (
                "http://127.0.0.1:9000",
                false,
                false,
                Some("http://127.0.0.1:9000/#/page/page_1"),
                None,
            ),
            (
                "http://127.0.0.1:9000",
                true,
                false,
                Some("http://127.0.0.1:9000/#/page/page_1"),
                Some("wenlan rules review"),
            ),
            (
                "http://[::1]",
                false,
                false,
                Some("http://[::1]/#/page/page_1"),
                None,
            ),
            (
                "http://[::1]:9000",
                true,
                false,
                Some("http://[::1]:9000/#/page/page_1"),
                Some("wenlan rules review"),
            ),
            ("https://example.com", true, false, None, None),
            ("https://example.com", true, true, None, None),
        ];
        for (base_url, in_terminal, team_member, expected_url, expected_command) in cases {
            let opener = Opener {
                base_url,
                over_web: false,
                team_member,
                in_terminal,
            };
            let (url, line) = opener.open_parts(&item);
            assert_eq!(opener.review_command().as_deref(), expected_command);
            if team_member {
                assert_eq!((url, line), (None, None));
                assert_eq!(opener.undo_line("abc"), None);
            } else if let Some(expected_url) = expected_url {
                assert_eq!(url.as_deref(), Some(expected_url));
                assert_eq!(line, Some(format!("Open {expected_url}")));
                let mut saved = UpdatedItem::new(UpdatedKind::Page, "Page", "Terminal");
                saved.set_undo(&opener, "abc".into());
                assert_eq!(saved.undo_code.is_some(), expected_command.is_some());
                if expected_command.is_some() {
                    let suffix = if in_terminal
                        && !matches!(base_url, "http://127.0.0.1:7878" | "http://localhost:7878")
                    {
                        format!(" (with WENLAN_HOST set to {base_url})")
                    } else {
                        String::new()
                    };
                    assert_eq!(
                        opener.undo_line("abc"),
                        Some(format!("Undo wenlan undo abc{suffix}"))
                    );
                    assert!(format_updated_text(&UpdatedCard::new(vec![saved.clone()]))
                        .contains(&format!("Undo wenlan undo abc{suffix}")));
                    assert_eq!(
                        opener.answer_rule_line(),
                        Some(format!(
                            "Answer it on Wenlan's Rules page, or run: wenlan rules review{suffix}"
                        ))
                    );
                    assert!(serde_json::to_value(saved)
                        .unwrap()
                        .get("undo_context")
                        .is_none());
                }
            } else {
                assert_eq!(url, None);
                let expected_address = format!("{base_url}/#/page/page_1");
                assert_eq!(
                    line,
                    Some(format!(
                        "Open on the computer running Wenlan: {expected_address}"
                    ))
                );
            }
        }
    }

    #[test]
    fn ux_ask_6_the_line_says_what_was_done_by_kind() {
        let item = |kind, action: &str| {
            let mut item = UpdatedItem::new(kind, "Plan", "Codex");
            item.action = Some(action.into());
            item
        };
        let line = |items| EarlierChanges::new(items, false).map(|earlier| earlier.line);
        let page = |action| item(UpdatedKind::Page, action);
        assert_eq!(
            line(vec![
                page("created"),
                item(UpdatedKind::Rule, "updated"),
                page("updated"),
                page("updated"),
            ])
            .as_deref(),
            Some("Meanwhile: 2 pages updated, 1 added, 1 rule updated")
        );
        assert_eq!(line(vec![]), None);
        assert_eq!(
            EarlierChanges::new(vec![page("updated")], true)
                .unwrap()
                .line,
            "Meanwhile: 1 page updated, and more"
        );
    }
}
