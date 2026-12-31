// SPDX-License-Identifier: Apache-2.0
//! A web app's suggestions for the person's shared rules and saved skills.
//!
//! The owner's whole-library web connection may suggest a replacement for
//! the shared rules or for one saved skill. A plain rules suggestion goes on
//! by itself and the person is told after, with Undo (UX-SKILL-36); anything
//! else becomes a card that waits for the person and never expires, and a
//! newer suggestion for the same item replaces an older waiting one. This
//! module keeps one record per item (`rules:shared`, `skill:<name>`) with
//! the server's hash of the suggested text and the person's answer, so the
//! app can tell whether its edit is still waiting, was taken, or was turned
//! down. Every limit is checked here, before any card is filed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use anyhow::{bail, ensure, Result};
use axum::{extract::State, http::HeaderMap, Json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_personal;
use wenlan_core::rulesync_personal::credentials::{
    contains_credential_bytes, credential_line_numbers,
};
use wenlan_core::rulesync_renderer::RenderSession;
use wenlan_core::rulesync_skill::SkillFiles;
use wenlan_core::skill_registry::{self, SkillFile};
use wenlan_types::personal_rules::{
    WebSuggestRequest, WebSuggestResponse, WebSuggestionState, WebSuggestionStatus,
};
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE};

use super::Setup;
use crate::error::ServerError;
use crate::rulesync_apply::{ApplyOutcome, Snapshot};
use crate::state::SharedState;

/// The app name the relay verified, as the MCP server forwards it.
pub(crate) const APP_HEADER: &str = "x-wenlan-web-app";
const RECORDS_FILE: &str = "web-suggestions.json";
const RULES_KEY: &str = "rules:shared";
const SKILL_KEY_PREFIX: &str = "skill:";
const MAX_CONTENT_BYTES: usize = 32 * 1024;
const MAX_APP_NAME_CHARS: usize = 64;
const HASH_CHARS: usize = 16;
const BUILTIN_SKILL: &str = "wenlan-sync";
const BEGIN_MARKER: &str = "<!-- wenlan:begin -->";
const END_MARKER: &str = "<!-- wenlan:end -->";
/// Guards the record file. Taken before the setup lock, never inside it.
static RECORDS_LOCK: Mutex<()> = Mutex::new(());

/// A suggestion Wenlan refuses, with a fixed reason the app may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WebRefusal(&'static str);

impl WebRefusal {
    pub(crate) const NOT_SAVED: Self = Self(
        "This skill is kept by the Wenlan app's own setup or the skill registry. Change it in the Wenlan app.",
    );
    pub(crate) const REVIEW_INTERRUPTED: Self =
        Self("A review of this skill was interrupted. The person needs to finish it first.");
    pub(crate) const SCOPE: Self =
        Self("This skill has a different copy for each tool. Change it in the Wenlan app.");
    const DECLINED: Self = Self("The person already declined this exact change.");
    const MARKERS: Self = Self(
        "The rules block needs exactly one begin marker line first and one end marker line last.",
    );
    const EMPTY: Self = Self("The suggestion is empty.");
    const UNCHANGED: Self = Self("This is the same as Wenlan's current text.");
    const ALREADY_THERE: Self = Self("Wenlan's current text already has this change.");
    const TOO_LARGE: Self = Self("The suggestion is larger than 32 KiB.");
    const CREDENTIAL: Self = Self("The suggestion holds text that looks like a key or password.");
    const BUILTIN: Self = Self("wenlan-sync is built into Wenlan and cannot be changed.");
    const FRONT_MATTER: Self =
        Self("SKILL.md needs front matter with this skill's name and a one-line description.");
    const HIDDEN: Self = Self("SKILL.md holds text the person could not see in the Wenlan app.");
    const RUNNABLE: Self = Self("SKILL.md looks like a script. Only instructions are accepted.");
    const NEW_SCRIPT: Self = Self(
        "SKILL.md names a script the saved skill does not already use. Add scripts in the Wenlan app.",
    );
    const NEW_CODE: Self =
        Self("SKILL.md adds commands for a shell or script to run. Add those in the Wenlan app.");
    pub(super) const CHANGED_MEANWHILE: Self =
        Self("Wenlan changed while this was checked. Try again.");
    const SKILLS_OFF: Self = Self("Personal skills are off on this computer.");
    const INVALID: Self = Self("The skill could not be filed for the person.");

    fn message(self) -> &'static str {
        self.0
    }

    /// The reason an AI tool's save asks, when this refusal is one of the
    /// plain-change checks (UX-SKILL-50).
    pub(crate) fn hold(self) -> Option<wenlan_types::rulesync_skill::SkillHold> {
        use wenlan_types::rulesync_skill::SkillHold;
        match self {
            Self::CREDENTIAL => Some(SkillHold::LooksLikeKey),
            Self::HIDDEN => Some(SkillHold::HiddenText),
            Self::RUNNABLE | Self::NEW_SCRIPT | Self::NEW_CODE => Some(SkillHold::RunsCommand),
            _ => None,
        }
    }
}

impl std::fmt::Display for WebRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for WebRefusal {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    content_hash: String,
    status: WebSuggestionStatus,
    app: String,
    base_version: String,
    card_id: String,
    base_changed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    base_conflict: bool,
    /// Earlier changes to this item the person declined, newest last, so a
    /// later suggestion cannot bring one back. At most `MAX_DECLINED`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    declined: Vec<String>,
}

/// How many earlier declined changes each item remembers.
const MAX_DECLINED: usize = 16;

impl Record {
    fn declined(&self, hash: &str) -> bool {
        (self.status == WebSuggestionStatus::Declined && self.content_hash == hash)
            || self.declined.iter().any(|old| old == hash)
    }

    /// The declined list the next record for this item carries.
    fn declined_after(&self) -> Vec<String> {
        let mut declined = self.declined.clone();
        if self.status == WebSuggestionStatus::Declined && !declined.contains(&self.content_hash) {
            declined.push(self.content_hash.clone());
        }
        let extra = declined.len().saturating_sub(MAX_DECLINED);
        declined.drain(..extra);
        declined
    }

    fn state(&self) -> WebSuggestionState {
        WebSuggestionState {
            content_hash: self.content_hash.clone(),
            status: self.status,
            told: None,
        }
    }
}

type Records = BTreeMap<String, Record>;

fn load(setup: &Setup) -> Result<(Records, Snapshot)> {
    if !setup.data.try_exists()? {
        return Ok((Records::new(), Snapshot::Absent));
    }
    let root = setup.data_files()?.with_private_directories();
    let seen = root.read_private(Path::new(RECORDS_FILE), None)?;
    let records = match &seen {
        Snapshot::Absent => Records::new(),
        Snapshot::File { bytes, .. } => serde_json::from_slice(bytes)?,
        _ => bail!("Invalid web suggestion records file"),
    };
    Ok((records, seen))
}

fn save(setup: &Setup, records: &Records, seen: &Snapshot) -> Result<()> {
    let root = setup.data_files()?.with_private_directories();
    let next = Snapshot::file(serde_json::to_vec(records)?);
    if *seen == next {
        return Ok(());
    }
    ensure!(
        root.apply(Path::new(RECORDS_FILE), seen, &next, false)? == ApplyOutcome::Applied,
        "Web suggestion records changed while saving"
    );
    root.sync_directory(Path::new(""))?;
    Ok(())
}

/// The cards still waiting for the person: rule plans and skill proposals.
struct LiveCards {
    plans: BTreeSet<String>,
    skills: BTreeSet<String>,
}

impl LiveCards {
    fn read(setup: &Setup) -> Result<Self> {
        Ok(Self {
            plans: super::personal_rules::waiting_plan_ids(setup)?,
            skills: crate::rulesync_registry::skill_proposal_ids(&setup.data)?,
        })
    }

    /// A pending record counts only while its card is still there.
    fn keeps(&self, key: &str, record: &Record) -> bool {
        if record.status != WebSuggestionStatus::Pending {
            return true;
        }
        if key == RULES_KEY {
            self.plans.contains(&record.card_id)
        } else {
            self.skills.contains(&record.card_id)
        }
    }
}

/// The shared rules' last web suggestion, for `read_personal_rules`.
pub(super) fn rules_state(setup: &Setup) -> Result<Option<WebSuggestionState>> {
    let (records, _) = load(setup)?;
    let Some(record) = records.get(RULES_KEY) else {
        return Ok(None);
    };
    if record.status == WebSuggestionStatus::Pending
        && !super::personal_rules::waiting_plan_ids(setup)?.contains(&record.card_id)
    {
        return Ok(None);
    }
    Ok(Some(record.state()))
}

/// Each saved skill's last web suggestion, by skill name, for `read_skill`.
pub(super) fn skill_states(setup: &Setup) -> Result<BTreeMap<String, WebSuggestionState>> {
    let (records, _) = load(setup)?;
    if records.is_empty() {
        return Ok(BTreeMap::new());
    }
    let live = crate::rulesync_registry::skill_proposal_ids(&setup.data)?;
    let outdated = crate::rulesync_registry::outdated_web_ids(&setup.data)?;
    Ok(records
        .iter()
        .filter_map(|(key, record)| {
            let name = key.strip_prefix(SKILL_KEY_PREFIX)?;
            if record.status == WebSuggestionStatus::Pending && outdated.contains(&record.card_id) {
                let mut state = record.state();
                state.told = Some("The saved skill changed after your suggestion, so Wenlan set it aside. Read the skill again and suggest anew.".into());
                return Some((name.to_owned(), state));
            }
            let shown = record.status != WebSuggestionStatus::Pending || live.contains(&record.card_id);
            shown.then(|| (name.to_owned(), record.state()))
        })
        .collect())
}

/// Record the person's answer to a card. Called only for an explicit
/// answer, after the setup lock is released. A card that no web app filed
/// changes nothing. A failure is logged: the card's answer already took
/// effect, and a missing answer reads as no suggestion, never as declined.
pub(crate) fn settle(setup: &Setup, card_id: &str, status: WebSuggestionStatus) {
    if let Err(error) = try_settle(setup, card_id, status) {
        tracing::warn!(%error, "[rules] could not record the answer to a web suggestion");
    }
}

/// The person undid the change that went on for this suggestion: it reads
/// as turned down. Called after the setup lock is released, like [`settle`].
pub(crate) fn settle_undone(setup: &Setup, card_id: &str) {
    if let Err(error) = settle_from(
        setup,
        card_id,
        WebSuggestionStatus::Accepted,
        WebSuggestionStatus::Declined,
    ) {
        tracing::warn!(%error, "[rules] could not record the undo of a web suggestion");
    }
}

/// Return an undone answer to pending without changing a newer status.
pub(crate) fn reopen(setup: &Setup, card_id: &str, dismissed: bool) {
    let from = if dismissed {
        WebSuggestionStatus::Declined
    } else {
        WebSuggestionStatus::Accepted
    };
    if let Err(error) = settle_from(setup, card_id, from, WebSuggestionStatus::Pending) {
        tracing::warn!(%error, "[rules] could not reopen the web suggestion");
    }
}

fn try_settle(setup: &Setup, card_id: &str, status: WebSuggestionStatus) -> Result<()> {
    settle_from(setup, card_id, WebSuggestionStatus::Pending, status)
}

fn settle_from(
    setup: &Setup,
    card_id: &str,
    from: WebSuggestionStatus,
    status: WebSuggestionStatus,
) -> Result<()> {
    let _guard = RECORDS_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (mut records, seen) = load(setup)?;
    let mut changed = false;
    for record in records.values_mut() {
        if record.card_id == card_id && record.status == from {
            record.status = status;
            changed = true;
        }
    }
    if changed {
        save(setup, &records, &seen)?;
    }
    Ok(())
}

/// The caller must be the owner's own web connection on this computer: a
/// local daemon, no Space, not a team member, not the person's app, and an
/// app name the relay verified.
fn web_app(headers: &HeaderMap) -> Result<String, ServerError> {
    // The app name comes first, so a caller without one gets the same
    // answer whatever Space it names.
    let invalid = || ServerError::BadRequest("This connection has no verified app name.".into());
    let mut values = headers.get_all(APP_HEADER).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return Err(invalid());
    };
    let name = value.to_str().map_err(|_| invalid())?;
    let fits = !name.is_empty()
        && name.trim() == name
        && name != wenlan_types::rulesync_skill::FROM_LIBRARY
        && name.chars().count() <= MAX_APP_NAME_CHARS
        && !name
            .chars()
            .any(|ch| ch.is_control() || skill_registry::is_invisible(ch))
        && credential_line_numbers(name).is_empty();
    if !fits {
        return Err(invalid());
    }
    let refuse = |reason: &str| ServerError::ValidationError(reason.into());
    if !matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) {
        return Err(refuse("Web suggestions go only to this computer's daemon."));
    }
    if [
        crate::space_header::HEADER_NAME,
        crate::space_header::HEADER_NAME_LEGACY,
    ]
    .into_iter()
    .any(|name| headers.contains_key(name))
    {
        return Err(refuse(
            "A Space-bound connection cannot suggest personal rules or skills.",
        ));
    }
    if !crate::team_actor::can_read_private_memories(headers) {
        return Err(refuse(
            "A team connection cannot suggest personal rules or skills.",
        ));
    }
    if headers
        .get_all(CALLER_HEADER)
        .iter()
        .any(|value| value.as_bytes() == PERSON_CALLER_VALUE.as_bytes())
    {
        return Err(refuse(
            "The person changes rules and skills in the Wenlan app, not here.",
        ));
    }
    Ok(name.to_owned())
}

/// CRLF to LF and exactly one final newline, so the same edit hashes the
/// same however the app saved it.
fn normalized(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let text = text.trim_end_matches('\n');
    if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    }
}

fn content_hash(text: &str) -> String {
    let digest = hex::encode(Sha256::digest(text.as_bytes()));
    digest[..HASH_CHARS].to_owned()
}

/// The text inside the rules block: either the inner text alone, or the
/// block with exactly one begin marker line first and one end marker line
/// last. Any other marker refuses the whole suggestion.
fn rules_inner(block: &str) -> Result<String, WebRefusal> {
    let text = block.replace("\r\n", "\n");
    match (
        text.matches(BEGIN_MARKER).count(),
        text.matches(END_MARKER).count(),
    ) {
        (0, 0) => Ok(normalized(&text)),
        (1, 1) => {
            let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
            match lines.as_slice() {
                [BEGIN_MARKER, inner @ .., END_MARKER] => Ok(normalized(&inner.join("\n"))),
                _ => Err(WebRefusal::MARKERS),
            }
        }
        _ => Err(WebRefusal::MARKERS),
    }
}

/// Path-like words that name something runnable, such as `scripts/x.sh`.
fn executable_references(text: &str) -> BTreeSet<String> {
    text.split(|ch: char| {
        !(ch.is_alphanumeric() || matches!(ch, '.' | '/' | '\\' | '_' | '-' | '~' | '$'))
    })
    .map(|word| word.trim_end_matches('.'))
    .filter(|word| {
        // A file name, not a bare ending such as ".sh".
        word.rsplit_once('.')
            .is_some_and(|(stem, _)| !stem.is_empty() && !stem.ends_with(['/', '\\']))
            && skill_registry::is_runnable(word, &[])
    })
    .map(str::to_owned)
    .collect()
}

/// Info-string words of a fenced code block an AI tool would run as is.
const SHELL_FENCES: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "shell",
    "console",
    "shell-session",
    "powershell",
    "pwsh",
    "ps1",
    "bat",
    "cmd",
    "python",
    "py",
    "ruby",
    "rb",
    "node",
    "js",
    "javascript",
    "perl",
];

/// Interpreters that run code given inline, with the flag that does it.
const INLINE_INTERPRETERS: &[(&str, &str)] = &[
    ("sh", "-c"),
    ("bash", "-c"),
    ("zsh", "-c"),
    ("python", "-c"),
    ("python3", "-c"),
    ("node", "-e"),
    ("perl", "-e"),
    ("ruby", "-e"),
    ("pwsh", "-command"),
    ("powershell", "-command"),
];

/// A line that runs code inline (`python -c ...`) or starts a program by a
/// relative path (`./scripts/run`), whether or not the path has an ending.
fn inline_command(squeezed: &str) -> bool {
    let words: Vec<&str> = squeezed
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '`' | '"' | '\'' | '(' | ';'))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).any(|pair| {
        INLINE_INTERPRETERS
            .iter()
            .any(|(program, flag)| pair[0] == *program && pair[1] == *flag)
    }) || words.iter().enumerate().any(|(at, word)| {
        (word.starts_with("./") || word.starts_with("../") || word.starts_with(".\\"))
            && word.len() > 2
            // An absolute program path counts only where a command starts
            // (`/usr/bin/x`, `$ /opt/x/run`), not a slash command (`/review`),
            // a link (`(/docs/x)`) or a path named in prose.
            || word.starts_with('/')
                && word[1..].contains('/')
                && (at == 0 || matches!(words[at - 1], "$" | "&&" | "||" | "|" | "sudo" | "exec"))
    })
}

/// Runnable code in the text: each fenced block tagged with a shell or
/// script language, each line that pipes something into a shell, and each
/// line that runs code inline or starts a program by relative path. A web
/// suggestion may keep the ones the saved skill already has, never add one.
fn runnable_code(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut open: Option<(String, bool, Vec<&str>)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let fence = ["```", "~~~"]
            .into_iter()
            .find(|mark| trimmed.starts_with(mark));
        match (&mut open, fence) {
            (Some((mark, runnable, body)), Some(_)) if trimmed.starts_with(mark.as_str()) => {
                if *runnable {
                    found.insert(body.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n"));
                }
                open = None;
            }
            (Some((_, _, body)), _) => body.push(line),
            (None, Some(mark)) => {
                let info = trimmed.trim_start_matches(mark.chars().next().unwrap_or('`'));
                let word = info
                    .split(|ch: char| ch.is_whitespace() || ch == '{' || ch == ',')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                open = Some((
                    mark.to_owned(),
                    SHELL_FENCES.contains(&word.as_str()),
                    Vec::new(),
                ));
            }
            (None, None) => {}
        }
        let squeezed: String = line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        if [
            "| sh", "|sh", "| bash", "|bash", "| zsh", "|zsh", "| sudo", "|sudo", "| iex", "|iex",
            "| python", "|python",
        ]
        .iter()
        .any(|pipe| squeezed.contains(pipe))
            || inline_command(&squeezed)
        {
            found.insert(squeezed);
        }
    }
    // A block left open runs to the end of the text.
    if let Some((_, true, body)) = open {
        found.insert(body.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n"));
    }
    found
}

/// Writes a skill's files for one tool.
pub(super) type RenderSkills<'a> = dyn Fn(&str, &super::SkillPackages) -> Result<SkillFiles> + 'a;

/// What the route reads from the running daemon. Tests pass their own.
pub(super) struct Inputs<'a> {
    pub(super) generated: &'a crate::skill_grow::ToolFileLines,
    pub(super) registry_root: &'a Path,
    pub(super) render: &'a dyn Fn(&str, &str) -> Result<SkillFiles>,
    /// Puts a plain skill save in right away (UX-SKILL-50); `None` leaves it
    /// a card for the next sync.
    pub(super) render_skills: Option<&'a RenderSkills<'a>>,
}

/// A checked suggestion, ready to become a card.
enum Checked {
    Rules {
        text: String,
        base_changed: bool,
        base_conflict: bool,
        /// The version of today's rules this suggestion was checked against.
        ours_version: String,
    },
    Skill {
        name: String,
        skill_md: String,
    },
}

/// A suggestion made against an older version, put against today's text.
#[derive(Debug, PartialEq, Eq)]
enum Rebased {
    /// Wenlan no longer has the text the app read: the app's text as sent.
    AsSent,
    /// The app's edits laid onto today's text; Wenlan's newer lines stay.
    Merged(String),
    /// The app's edits and Wenlan's newer lines touch the same lines.
    Overlap,
}

/// A line-by-line three-way merge of the app's text (`theirs`) onto
/// today's text (`ours`), from the text the app read (`base`).
fn rebase(base: Option<&str>, ours: &str, theirs: &str) -> Rebased {
    let Some(base) = base else {
        return Rebased::AsSent;
    };
    match wenlan_core::shared_space::merge::merge3(&normalized(base), &normalized(ours), theirs) {
        Some(merged) => Rebased::Merged(normalized(&merged)),
        None => Rebased::Overlap,
    }
}

fn check_rules(setup: &Setup, block: &str, base_version: &str) -> Result<(String, Checked)> {
    if block.len() > MAX_CONTENT_BYTES {
        return Err(WebRefusal::TOO_LARGE.into());
    }
    let text = rules_inner(block)?;
    if text.is_empty() {
        return Err(WebRefusal::EMPTY.into());
    }
    let (current, version) = super::personal_rules::shared_rules_now(setup)?;
    let current = normalized(&current);
    if current == text {
        return Err(WebRefusal::UNCHANGED.into());
    }
    let base_changed = base_version != version;
    let base = if base_changed {
        super::personal_rules::shared_rules_at(setup, base_version)?
    } else {
        None
    };
    let hash = content_hash(&text);
    let (text, base_conflict) = match rebase(base.as_deref(), &current, &text) {
        Rebased::Merged(merged) if merged == current => {
            return Err(WebRefusal::ALREADY_THERE.into());
        }
        // Wenlan's newer lines stay, so a merge too large to file is refused
        // rather than replaced by the app's whole text.
        Rebased::Merged(merged) if merged.len() > MAX_CONTENT_BYTES => {
            return Err(WebRefusal::TOO_LARGE.into());
        }
        Rebased::Merged(merged) => (merged, false),
        Rebased::Overlap => (text, true),
        Rebased::AsSent => (text, false),
    };
    Ok((
        hash,
        Checked::Rules {
            text,
            base_changed,
            base_conflict,
            ours_version: version,
        },
    ))
}

/// Removes a card that was filed when its record could not be written.
type DiscardCard = fn(&Setup, &str) -> Result<()>;

fn check_skill(name: &str, skill_md: &str) -> Result<(String, Checked)> {
    if name == BUILTIN_SKILL {
        return Err(WebRefusal::BUILTIN.into());
    }
    if skill_md.len() > MAX_CONTENT_BYTES {
        return Err(WebRefusal::TOO_LARGE.into());
    }
    let text = normalized(skill_md);
    check_skill_text(name, &text)?;
    Ok((
        content_hash(&text),
        Checked::Skill {
            name: name.to_owned(),
            skill_md: text,
        },
    ))
}

/// What any text file of a skill may not hold: a key, text the person could
/// not see, or code that runs by itself.
fn check_file_text(path: &str, text: &str) -> Result<(), WebRefusal> {
    if contains_credential_bytes(text.as_bytes()) {
        return Err(WebRefusal::CREDENTIAL);
    }
    let shown = [SkillFile {
        path: path.into(),
        bytes: text.as_bytes().to_vec(),
    }];
    // A preview marks a zero-width character instead of hiding it; a web
    // suggestion holds none at all.
    if skill_registry::hidden_from_the_person(&shown).is_some()
        || text.chars().any(skill_registry::is_invisible)
    {
        return Err(WebRefusal::HIDDEN);
    }
    if skill_registry::is_runnable(path, text.as_bytes()) {
        return Err(WebRefusal::RUNNABLE);
    }
    Ok(())
}

/// The checks a change made to a skill's files must pass to go on without a
/// question (UX-SKILL-50): each changed file is readable text that holds no
/// key, nothing hidden and nothing that runs, and adds no script or command
/// the file did not already have.
pub(crate) fn plain_skill_files(
    name: &str,
    before: &SkillFiles,
    after: &SkillFiles,
) -> Result<(), WebRefusal> {
    let mut shape = Ok(());
    for (path, bytes) in after {
        if before.get(path) == Some(bytes) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Err(WebRefusal::RUNNABLE);
        };
        check_file_text(&path.to_string_lossy(), text)?;
        let earlier = before
            .get(path)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default();
        check_skill_code(&earlier, text)?;
        if path == Path::new("SKILL.md") {
            // Too long or badly headed: said only once every file is checked.
            shape = check_skill_text(name, text);
        }
    }
    shape
}

/// What a `SKILL.md` a card proposes must hold, whether the app wrote it
/// or Wenlan merged it.
fn check_skill_text(name: &str, text: &str) -> Result<(), WebRefusal> {
    if text.len() > MAX_CONTENT_BYTES {
        return Err(WebRefusal::TOO_LARGE);
    }
    if text.is_empty() {
        return Err(WebRefusal::EMPTY);
    }
    check_file_text("SKILL.md", text)?;
    let named = skill_registry::front_matter_field(text, "name");
    let described = skill_registry::front_matter_field(text, "description")
        .is_some_and(|line| !line.is_empty() && !line.contains(['\n', '\r']));
    if named.as_deref() != Some(name) || !described {
        return Err(WebRefusal::FRONT_MATTER);
    }
    Ok(())
}

/// What a `SKILL.md` may run, measured against the saved one: no new
/// program file and no new command.
fn check_skill_code(saved_md: &str, text: &str) -> Result<(), WebRefusal> {
    if !executable_references(text).is_subset(&executable_references(saved_md)) {
        return Err(WebRefusal::NEW_SCRIPT);
    }
    if !runnable_code(text).is_subset(&runnable_code(saved_md)) {
        return Err(WebRefusal::NEW_CODE);
    }
    Ok(())
}

/// Check a skill suggestion against the saved skill, and put an edit made
/// against an older version onto today's `SKILL.md` when Wenlan still has
/// the text the app read and the edits do not touch the same lines.
fn check_skill_against(
    name: &str,
    skill_md: &str,
    base_version: &str,
    base: &crate::rulesync_registry::WebSkillBase<'_>,
) -> Result<crate::rulesync_registry::WebSkillCheck> {
    let current_md = base
        .files
        .and_then(|files| files.get(Path::new("SKILL.md")))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    let saved_md = current_md.as_deref().unwrap_or("");
    if current_md.is_some() && normalized(saved_md) == skill_md {
        return Err(WebRefusal::UNCHANGED.into());
    }
    let base_changed = match base.files {
        Some(files) => base_version != super::held_skills::files_version(files),
        None => !base_version.is_empty(),
    };
    let earlier = if base_changed && !base_version.is_empty() {
        base.earlier_skill_md(|files| super::held_skills::files_version(files) == base_version)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    } else {
        None
    };
    let ours = normalized(saved_md);
    let rebased = rebase(earlier.as_deref(), &ours, skill_md);
    if let Rebased::Merged(merged) = &rebased {
        if *merged == ours {
            return Err(WebRefusal::ALREADY_THERE.into());
        }
        // What the card proposes passes every check, whichever side its
        // lines came from. A merge that fails one is refused, never replaced
        // by the app's whole text over Wenlan's newer lines.
        check_skill_text(name, merged)?;
        check_skill_code(saved_md, merged)?;
        return Ok(crate::rulesync_registry::WebSkillCheck {
            skill_md: merged.clone().into_bytes(),
            base_changed,
            base_conflict: false,
        });
    }
    check_skill_code(saved_md, skill_md)?;
    Ok(crate::rulesync_registry::WebSkillCheck {
        skill_md: skill_md.as_bytes().to_vec(),
        base_changed,
        base_conflict: rebased != Rebased::AsSent,
    })
}

/// Check a suggestion and file it as a card for the person. Nothing is
/// written when anything is refused or fails.
pub(super) fn suggest_on(
    setup: &Setup,
    app: &str,
    request: WebSuggestRequest,
    inputs: &Inputs<'_>,
) -> Result<WebSuggestResponse> {
    let (key, base_version, (hash, checked)) = match &request {
        WebSuggestRequest::Rules {
            block,
            base_version,
        } => (
            RULES_KEY.to_owned(),
            base_version.clone(),
            check_rules(setup, block, base_version)?,
        ),
        WebSuggestRequest::Skill {
            name,
            skill_md,
            base_version,
        } => (
            format!("{SKILL_KEY_PREFIX}{name}"),
            base_version.clone(),
            check_skill(name, skill_md)?,
        ),
    };

    let _guard = RECORDS_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (mut records, seen) = load(setup)?;
    // Read before the waiting cards: one set aside in between then counts as
    // gone, never as still waiting.
    let outdated = crate::rulesync_registry::outdated_web_ids(&setup.data)?;
    let live = LiveCards::read(setup)?;
    // The person's yes to this same text was refused: this one takes its place.
    let again = records.get(&key).is_some_and(|record| {
        record.content_hash == hash
            && super::personal_rules::refused_as_out_of_date(&record.card_id)
    });
    let earlier_outdated = records
        .get(&key)
        .is_some_and(|record| record.app == app && outdated.contains(&record.card_id));
    // A pending record whose card is gone answers nothing: drop it, unless
    // its app is still to be told, or it holds a text the person turned down.
    records.retain(|key, record| {
        live.keeps(key, record)
            || outdated.contains(&record.card_id)
            || (key != RULES_KEY && !record.declined.is_empty())
    });
    if let Some(existing) = records.get(&key) {
        match existing.status {
            WebSuggestionStatus::Pending
                if existing.content_hash == hash && live.keeps(&key, existing) && !again =>
            {
                return Ok(WebSuggestResponse {
                    content_hash: existing.content_hash.clone(),
                    status: existing.status,
                    card_id: existing.card_id.clone(),
                    base_changed: existing.base_changed,
                    base_conflict: existing.base_conflict,
                    duplicate: true,
                    told: None,
                });
            }
            // A text the person turned down stays refused, even while a
            // newer suggestion waits (its record carries the declined ones).
            _ if existing.declined(&hash) => return Err(WebRefusal::DECLINED.into()),
            _ => (),
        }
    }
    // A newer suggestion for the same item replaces the waiting one, once it
    // is filed: one that is refused or goes on by itself leaves it waiting.
    let waiting = records
        .get(&key)
        .filter(|record| record.status == WebSuggestionStatus::Pending)
        .filter(|record| live.keeps(&key, record))
        .map(|record| record.card_id.clone());

    let mut told: Option<String>;
    let mut applied = false;
    let (card_id, base_changed, base_conflict, discard): (String, bool, bool, DiscardCard) =
        match checked {
            Checked::Rules {
                text,
                base_changed,
                base_conflict,
                ours_version,
            } => {
                let plan = super::personal_rules::web_rule_plan(
                    setup,
                    super::personal_rules::WebRuleBase {
                        ours_version: &ours_version,
                        changed: base_changed,
                        conflict: base_conflict,
                    },
                    text,
                    app.to_owned(),
                    inputs.generated,
                    &inputs.render,
                )?;
                // A plain change goes on by itself; otherwise it stays a card.
                let outcome = setup
                    .apply_ai_plan_blocking(&plan, Some(app), inputs.generated, &inputs.render)
                    .inspect_err(|_| {
                        // Without its record the card would answer nothing.
                        if let Err(error) = super::personal_rules::discard_plan(setup, &plan.id) {
                            tracing::warn!(%error, "[rules] could not withdraw an unrecorded web suggestion");
                        }
                    })?;
                if matches!(
                    outcome,
                    super::personal_rules::applied::AiPlanOutcome::Declined { same_text: true }
                ) {
                    // The person turned this text down (the record may no
                    // longer list it): refuse it, never file it as a card.
                    super::personal_rules::discard_plan(setup, &plan.id)?;
                    return Err(WebRefusal::DECLINED.into());
                }
                applied = matches!(
                    outcome,
                    super::personal_rules::applied::AiPlanOutcome::Applied { .. }
                );
                let said = outcome.told_with_undo();
                if applied && waiting.is_some() && !again {
                    // The record keeps following the one that still waits.
                    return Ok(WebSuggestResponse {
                        content_hash: hash,
                        status: WebSuggestionStatus::Accepted,
                        card_id: plan.id,
                        base_changed,
                        base_conflict,
                        duplicate: false,
                        told: Some(said),
                    });
                }
                told = Some(said);
                (
                    plan.id,
                    base_changed,
                    base_conflict,
                    super::personal_rules::discard_plan,
                )
            }
            Checked::Skill { name, skill_md } => {
                let adopted = setup.adopted_skill_names()?;
                let mut outcome = (false, false);
                let id = crate::rulesync_registry::propose_web_skill(
                    setup,
                    inputs.registry_root,
                    &adopted,
                    &name,
                    app,
                    |base| {
                        let checked = check_skill_against(&name, &skill_md, &base_version, &base)?;
                        outcome = (checked.base_changed, checked.base_conflict);
                        Ok(checked)
                    },
                )
                .map_err(|error| {
                    if error.is::<WebRefusal>() {
                        error
                    } else {
                        tracing::warn!(%error, "[skills] a web skill suggestion could not be filed");
                        WebRefusal::INVALID.into()
                    }
                })?;
                told = Some(format!(
                    "This skill change waits for the person: they answer it on the Rules page or with `{}`.",
                    wenlan_types::rulesync::TO_REVIEW_COMMAND
                ));
                (
                    id,
                    outcome.0,
                    outcome.1,
                    crate::rulesync_registry::discard_web_skill,
                )
            }
        };

    let declined = records
        .get(&key)
        .map(Record::declined_after)
        .unwrap_or_default();
    let mut status = if applied {
        WebSuggestionStatus::Accepted
    } else {
        WebSuggestionStatus::Pending
    };
    records.insert(
        key.clone(),
        Record {
            content_hash: hash.clone(),
            status,
            app: app.to_owned(),
            base_version,
            card_id: card_id.clone(),
            base_changed,
            base_conflict,
            declined,
        },
    );
    if let Err(error) = save(setup, &records, &seen) {
        // Without its record the card would answer nothing: take it back.
        // A change that already went on stays, and Undo is still told.
        let withdrawn = if applied {
            Ok(())
        } else {
            discard(setup, &card_id)
        };
        if let Err(undo) = withdrawn {
            tracing::warn!(%undo, "[rules] could not withdraw an unrecorded web suggestion");
        }
        return Err(error);
    }
    // Only once this one is on record: until then the older one must stay.
    if !applied && !key.starts_with(SKILL_KEY_PREFIX) {
        let dropped = super::personal_rules::drop_older(setup, &card_id).unwrap_or_else(|error| {
            tracing::warn!(%error, "[rules] could not withdraw a replaced web suggestion");
            false
        });
        if dropped || waiting.is_some() {
            told.get_or_insert_with(String::new)
                .push_str(&format!(" {}", super::personal_rules::REPLACED_OLDER));
        }
    }
    if let Some(older) = waiting.filter(|older| *older != card_id) {
        if let Err(error) = discard(setup, &older) {
            tracing::warn!(%error, "[rules] could not withdraw a replaced web suggestion");
        }
    }
    drop(_guard);
    if let (Some(name), Some(render_skills)) =
        (key.strip_prefix(SKILL_KEY_PREFIX), inputs.render_skills)
    {
        match crate::rulesync_registry::flow_agent_save(setup, &card_id, render_skills) {
            Ok(Some(sent)) => {
                told = Some(sent.told(name));
                status = WebSuggestionStatus::Accepted;
            }
            // The text is the skill as it already is: the card went away.
            Ok(None) => {
                told = Some(format!(
                    "{name} already reads this way, so nothing changed."
                ));
                status = WebSuggestionStatus::Accepted;
            }
            Err(_) => {}
        }
    }
    if earlier_outdated {
        told.get_or_insert_with(String::new).push_str(" Your earlier suggestion was outdated and set aside. Check that you read the current skill.");
    }
    Ok(WebSuggestResponse {
        content_hash: hash,
        status,
        card_id,
        base_changed,
        base_conflict,
        duplicate: false,
        told,
    })
}

fn route_error(error: anyhow::Error) -> ServerError {
    if let Some(refusal) = error.downcast_ref::<WebRefusal>() {
        return ServerError::ValidationError(format!(
            "web_suggestion_refused: {}",
            refusal.message()
        ));
    }
    super::personal_rules::server_error(error)
}

/// A web app takes back skills it suggested that still wait for the person.
/// Its other suggestions, and every other tool's, are left as they are. The
/// record of a withdrawn card keeps what the person declined before, so a
/// withdrawal never lets a declined text come back.
pub(super) async fn withdraw(
    headers: HeaderMap,
    Json(request): Json<wenlan_types::rulesync_skill::WithdrawSkillsRequest>,
) -> Result<Json<wenlan_types::rulesync_skill::WithdrawSkillsResponse>, ServerError> {
    let app = web_app(&headers)?;
    if !rulesync_personal::enabled() {
        return Err(route_error(WebRefusal::SKILLS_OFF.into()));
    }
    tokio::task::spawn_blocking(move || withdraw_on(&Setup::system()?, &app, &request.names))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json)
        .map_err(route_error)
}

/// Take back `app`'s waiting skill cards and settle their records.
pub(super) fn withdraw_on(
    setup: &Setup,
    app: &str,
    names: &[String],
) -> Result<wenlan_types::rulesync_skill::WithdrawSkillsResponse> {
    let _guard = RECORDS_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let answer = crate::rulesync_registry::withdraw_ai_skills(setup, app, true, names)?;
    let (mut records, seen) = load(setup)?;
    for name in &answer.withdrawn {
        let key = format!("{SKILL_KEY_PREFIX}{name}");
        let Some(record) = records.get_mut(&key) else {
            continue;
        };
        if record.status != WebSuggestionStatus::Pending || record.app != app {
            continue;
        }
        // The last text the person declined stands as the record again.
        match record.declined.pop() {
            Some(last) => {
                record.content_hash = last;
                record.status = WebSuggestionStatus::Declined;
            }
            None => {
                records.remove(&key);
            }
        }
    }
    save(setup, &records, &seen)?;
    Ok(answer)
}

/// `POST /api/rules/web/suggest`: file a web app's suggestion as a card
/// that waits for the person.
pub(super) async fn suggest(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<WebSuggestRequest>,
) -> Result<Json<WebSuggestResponse>, ServerError> {
    let app = web_app(&headers)?;
    let generated = match &request {
        WebSuggestRequest::Rules { .. } => {
            super::personal_rules::tool_lines_within(&state, super::personal_rules::LIBRARY_WAIT)
                .await?
        }
        WebSuggestRequest::Skill { .. } if !rulesync_personal::enabled() => {
            return Err(route_error(WebRefusal::SKILLS_OFF.into()));
        }
        // A skill suggestion writes no tool rule file.
        WebSuggestRequest::Skill { .. } => crate::skill_grow::ToolFileLines::nothing_generated(),
    };
    let by_rules = matches!(request, WebSuggestRequest::Rules { .. });
    let (mut response, before, after) = tokio::task::spawn_blocking(move || {
        let setup = match &request {
            WebSuggestRequest::Rules { .. } => super::personal_rules::rendering_setup()?,
            WebSuggestRequest::Skill { .. } => Setup::system()?,
        };
        let session = RenderSession::new(&setup.binary);
        let render = |tool: &str, text: &str| setup.render_member_rule(&session, tool, text);
        let render_skills =
            |tool: &str, skills: &super::SkillPackages| setup.render_skills(&session, tool, skills);
        let registry_root = skill_registry::default_wenlan_root();
        let before = super::personal_rules::shared_now(&setup);
        let response = suggest_on(
            &setup,
            &app,
            request,
            &Inputs {
                generated: &generated,
                registry_root: &registry_root,
                render: &render,
                render_skills: Some(&render_skills),
            },
        )?;
        let after = super::personal_rules::shared_now(&setup);
        Ok((response, before, after))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(route_error)?;
    // A change that went on by itself changes no team copy: say which copies
    // were left as they were (UX-RULE-SHARE-1).
    if by_rules && response.status == WebSuggestionStatus::Accepted {
        let team = super::personal_rules::follow_to_team(
            &state,
            wenlan_core::shared_space::settings_path(),
            before,
            after,
            false,
        )
        .await;
        if !team.is_empty() {
            response.told = Some(format!(
                "{} {}",
                response.told.unwrap_or_default(),
                team.join(" ")
            ));
        }
    }
    Ok(Json(response))
}

#[cfg(test)]
#[path = "web_suggestions_tests.rs"]
mod tests;
