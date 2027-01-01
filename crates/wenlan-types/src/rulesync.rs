// SPDX-License-Identifier: Apache-2.0
//! Personal rules and skills setup shared by the CLI and daemon.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{rulesync_settings::SettingsPlan, rulesync_skill::SkillProposal};

pub const BRING_IN_COMMAND: &str = "wenlan rules adopt";
pub const STATUS_COMMAND: &str = "wenlan rules status";
pub const SYNC_COMMAND: &str = "wenlan rules status --sync";
pub const TO_REVIEW_COMMAND: &str = "wenlan rules review";
pub const RESTORE_COMMAND: &str = "wenlan rules restore";

/// Said to the AI tool, so it can tell the person what left their list.
pub const REPLACED_OLDER: &str =
    "It replaced an earlier suggestion that still waited; tell the person.";

/// How long a skill update, a sent or shared change and a removed skill can
/// be undone.
pub const UNDO_KEPT_SECS: u64 = 14 * 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedEditWaiting {
    pub id: String,
    pub layer_name: String,
    pub files: Vec<String>,
    pub markdown: String,
    pub first_seen: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedEditDecisionRequest {
    pub id: String,
    pub send: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SharedEditDecision {
    Send { proposal: String },
    Decline,
}

/// Localizable setup diagnostics. Legacy terminal copy is carried separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RulesSetupCode {
    ScopeEdit,
    CompetingRules,
    UnverifiedRule,
    /// A read-when-needed rule's file was edited by hand.
    ReadWhenNeededEdit,
    /// A rules file Wenlan delivered was removed outside Wenlan. The card's
    /// answers are `revert` (put it back) and `tool_only` (keep it removed).
    RuleFileRemoved,
    /// A rules file Wenlan delivered was replaced with a link. Wenlan leaves
    /// the link and its target alone until a regular file is back.
    RuleFileLinked,
    /// A rules file Wenlan delivered can't be read now. Wenlan leaves it
    /// alone until it can be read again.
    RuleFileUnreadable,
    /// A tool's own rules file holds text that looks like a key. Wenlan
    /// leaves it alone until the key is out.
    RuleFileCredential,
    /// The tool keeps its own version of its rules file, chosen in a review.
    /// Wenlan doesn't write that file; every other tool still gets shared
    /// changes. Only the person uses the shared rules there again, for that
    /// one tool; a full Bring in skips it.
    RuleFileOwnVersion,
    /// A key Wenlan shared between tools was removed or changed since.
    KeyShareChanged,
    /// A write to the tool's files was interrupted; a sync finishes it.
    WriteInterrupted,
    /// A delivery to the tool's files failed; a sync tries again.
    DeliveryFailed,
    /// An edit made in the tool waits for an answer.
    ToolEditWaiting,
    /// The tool's settings file changed since Wenlan wrote it.
    SettingsChanged,
    /// A skill's change for this tool waits for an answer.
    SkillWaiting,
    PersonalFileEdit,
    CompetingPersonalFiles,
    RestoreReview,
    ShareRule,
    KeepRule,
    /// Keeping a tool's added lines in that tool moves them below the shared
    /// rules in its file. No line is lost.
    ToolOnlyMovesLines,
    PersonalOnly,
    PersonalShare,
    KeepEdit,
    KeepRemoval,
    CreateCopy,
    RemoveCopy,
    ReplaceCopy,
    KeepCopy,
    SkipToolOnly,
    SkipIncompatible,
    SkipDestination,
    SkipNoCopy,
    WiderRead,
    GitDelivery,
    PermissionsChanged,
    LineEndingsChanged,
    CreateEmpty,
    RemoveEmpty,
    NoFinalNewline,
    ToolMissing,
    PersonalName,
    PersonalUnreadable,
    LegacyWorkflow,
    RuleUnavailable,
    LinkedRule,
    SkillUnreadable,
    LinkedSkillsRoot,
    SkillNameEncoding,
    LinkedSkill,
    SkillEntryMissing,
    SharedSkill,
    SkillPreviewFailed,
    SkillByteCopy,
    PersonalByteCopy,
    PersonalImport,
    EntryLink,
    EntryBinary,
    EntryDirectory,
    OfflineInventory,
    AddTools,
    CodexScript,
    PersonalImportNotes,
    IgnoreUnsupported,
    GitRule,
    GitSkills,
    GitPersonalFile,
    GitSharedSkills,
    CheckoutNeedsReview,
    OriginalMissing,
    OriginalChanged,
    OriginalUnverified,
    RecoveryNeeded,
    NameConflict,
    SharedReadOnly,
    // Why a file a rule line points to is not brought in (its line stays)
    PointedFileMissing,
    PointedFileUnreadable,
    PointedFileNotFile,
    PointedFileNotText,
    PointedFileLink,
    PointedFileTooLarge,
    PointedFileEmpty,
    PointedFileKey,
    PointedFileHidden,
    PointedFileSkill,
    PointedFilePathUnsupported,
    PointedFileNameUnusable,
    PointedFileNameTaken,
    PointedFileExists,
    PointedFileWhenTooLong,
    PointedFileWhenControl,
    RestoreBlocked,
    ChangedSinceDelivery,
    ChangedDuringRestore,
    ChangedDuringSync,
    GitUnreviewed,
    RuleConflict,
    RenderUnavailable,
    RenderMissing,
    ReviewNeeded,
    ReadFailed,
    PersonalPreviewFailed,
    RuleEncoding,
    SharedRuleChanged,
    SharedRulePending,
    SharedRuleNeedsConfirm,
    SharedRuleRejected,
    MixedRuleLayers,
    RuleEditHeld,
    RuleCompareFailed,
    MetadataChanged,
    SkillUnmanaged,
    SkillDestinationExists,
    DestinationPermissions,
    SkillMasterMissing,
    SkillDismissed,
    SkillNameInvalid,
    SkillReviewInterrupted,
    SkillProposalFailed,
    SkillQueueFull,
    AdoptRequired,
    /// Bring in moved portable Claude Code rules to the shared layer.
    BroughtInRulesShared,
    /// Some Claude Code rules stayed local because they name a tool or are
    /// otherwise unsafe to move independently.
    BroughtInRulesStayedLocal,
    /// A Claude Code rule stayed local because the person chose Keep only.
    BroughtInRulesKeptLocal,
    /// Bring in succeeded, but the sync that follows it in the same request
    /// failed; the next background check tries again.
    AdoptedSyncPending,
    /// The saved rules name a stored file that is missing or damaged.
    SavedRulesUnreadable,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSetupNotice {
    pub code: RulesSetupCode,
    /// Tool display names from the catalog, in display order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// The folder the notice is about, when the person has to find it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl From<RulesSetupCode> for RulesSetupNotice {
    fn from(code: RulesSetupCode) -> Self {
        Self {
            code,
            tools: Vec::new(),
            path: None,
        }
    }
}

impl RulesSetupNotice {
    pub fn for_tool(code: RulesSetupCode, tool: &str) -> Self {
        Self {
            code,
            tools: vec![tool.into()],
            path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionPlan {
    #[serde(default)]
    pub plan_id: String,
    /// Binds approval to the exact files seen by the preview.
    pub token: String,
    /// Nonempty lines in the shared rules once, plus each tool's own overlay.
    /// Absent when the daemon predates this count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_lines: Option<usize>,
    pub files: Vec<AdoptionChange>,
    /// Display paths of the referenced rule files found during this preview.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SettingsPlan>,
    #[serde(default)]
    pub skills: Vec<AdoptionSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Settings intentionally left in their native tool during adoption.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_in_place: Vec<KeptInPlace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_codes: Vec<RulesSetupNotice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<AdoptionTool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tool_codes: Vec<RulesSetupNotice>,
    /// Tools the first sync will write files for that do not exist yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_files: Vec<AdoptionNewFiles>,
    /// Files rule lines point to that become rules read when needed, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_when_needed: Vec<AdoptionReadWhenNeeded>,
}

/// A pointed file Bring in turns into a rule read when needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionReadWhenNeeded {
    pub name: String,
    pub when: String,
    /// The rule's text, with home folders written as `~`.
    pub text: String,
    /// The `files` row that writes the rule's file, home-relative.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionNewFiles {
    pub tool: String,
    pub files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionTool {
    pub name: String,
    pub rule_files: usize,
    pub skills: usize,
    pub other_files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionSkill {
    pub path: String,
    #[serde(flatten)]
    pub outcome: AdoptionSkillOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_copy_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<RulesSetupTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<RulesSetupCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_copy_reason_code: Option<RulesSetupCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AdoptionSkillOutcome {
    TrackedUpstream { upstream: SkillUpstream },
    PlainCopy,
    Skipped { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillUpstream {
    GitHub {
        repository: String,
        /// Empty for a skill in the repository root.
        directory: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
        /// Home-relative checkout for local tracking if the remote requires authentication.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkout: Option<std::path::PathBuf>,
    },
    Npm {
        package: String,
        version: String,
        directory: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptedSkillUpdate {
    pub name: String,
    pub upstream: SkillUpstream,
    pub status: SkillUpdateStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SkillUpdateStatus {
    Current,
    Available {
        revision: String,
        /// Names the new version's files when Wenlan read them. A source
        /// that gets commits elsewhere keeps the same offer while the
        /// skill's own files stay the same.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
    },
    Unavailable {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionChange {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub diff: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<RulesSetupTool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notice_codes: Vec<RulesSetupCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_diff: Option<AdoptionTextDiff>,
}

/// Plain file changes can reuse the terminal diff. Entries with synthetic
/// descriptions provide a separate diff of the underlying text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AdoptionTextDiff {
    FileText,
    Extracted { diff: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptPreviewRequest {
    /// The CLI's expected local tool home.
    pub home: std::path::PathBuf,
}

/// A tool that keeps its own version of its rule file takes the shared rules
/// again. Only that tool's rule file changes. A person's action only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UseSharedAgainPreviewRequest {
    pub home: std::path::PathBuf,
    /// The tool's agent id, for example `claude-code`.
    pub tool: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UseSharedAgainRequest {
    pub home: std::path::PathBuf,
    pub tool: String,
    /// The token of the preview the person saw.
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_plan_id: Option<String>,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePreviewRequest {
    pub home: std::path::PathBuf,
    /// An empty list includes rule lines with no opt-outs. An omitted field
    /// keeps the item-only preview for clients that cannot display rule lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_rule: Option<Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareRequest {
    #[serde(flatten)]
    pub approval: AdoptRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_rule: Option<Vec<usize>>,
}

/// What `wenlan rules share` would copy into the other managed tools.
/// Approval binds to `token`; an AI session confirms with `plan_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingPlan {
    pub plan_id: String,
    pub token: String,
    /// Tools that would receive something, with the names they get.
    #[serde(default)]
    pub tools: Vec<SharingTool>,
    /// Items that stay where they are, one plain reason each.
    #[serde(default)]
    pub stays: Vec<SharingStay>,
    /// Numbered rule lines, including any the person chose to keep in place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SharingRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_stays: Vec<SharingRuleStay>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_notes: Vec<String>,
    /// Copies another tool already has with the same content.
    #[serde(default)]
    pub already_there: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingTool {
    pub tool: String,
    #[serde(default)]
    pub rules: usize,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default)]
    pub subagents: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    /// Hooks, each as its event and command. Only the person's own yes in
    /// their terminal copies them; an AI caller's confirmation leaves them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingRule {
    pub number: usize,
    pub line: String,
    pub tools: Vec<String>,
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingRuleStay {
    pub tool: String,
    /// Omitted for a possible credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// One-based position of a possible credential in the live file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_number: Option<usize>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingStay {
    /// The tool the item stays in.
    pub tool: String,
    pub item: String,
    pub reason: String,
}

impl SharingStay {
    pub const KEY_GUIDANCE: &'static str =
        "Put the key in an environment variable and refer to it as ${NAME}; then it's shared to the tools that can read an environment reference.";

    pub fn is_key_refusal(&self) -> bool {
        self.reason.ends_with(Self::KEY_GUIDANCE)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSyncReport {
    pub written: Vec<String>,
    pub blocked: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_codes: Vec<RulesSetupNotice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notice_codes: Vec<RulesSetupNotice>,
    /// Settings intentionally left in their native tool during sync.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_in_place: Vec<KeptInPlace>,
    pub proposals: Vec<PullbackCard>,
    pub message: String,
    /// One-step Undo for rules moved into shared rules during Bring in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bring_in_undo_id: Option<String>,
    /// Rule files restore left as they are, because the person had changed a
    /// line from before Wenlan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_as_edited: Vec<LeftRuleFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftRuleFile {
    pub tool: String,
    /// The file's text before Wenlan; none when there was no text file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptInPlace {
    pub tool: String,
    pub count: usize,
}

impl RulesSyncReport {
    pub fn block(&mut self, code: impl Into<RulesSetupNotice>, message: impl Into<String>) {
        self.blocked.push(message.into());
        self.blocked_codes.push(code.into());
    }

    /// The note a committed Bring in leaves when the sync that follows it
    /// failed. It rides with the blocked items but blocks nothing.
    pub fn adopted_sync_pending(&self) -> Option<&str> {
        let index = self
            .blocked_codes
            .iter()
            .position(|notice| notice.code == RulesSetupCode::AdoptedSyncPending)?;
        (self.blocked.len() == self.blocked_codes.len()).then(|| self.blocked[index].as_str())
    }

    pub fn extend_blocks(
        &mut self,
        code: RulesSetupCode,
        messages: impl IntoIterator<Item = String>,
    ) {
        for message in messages {
            self.block(code, message);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullbackCard {
    pub id: String,
    pub files: Vec<String>,
    pub diff: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<RulesSetupCode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diff_codes: Vec<RulesSetupCode>,
    #[serde(default)]
    pub kind: PullbackKind,
    /// Files on this card that would leave Wenlan's management if kept in
    /// their tool: their edit drops or changes a shared rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaves_shared: Vec<String>,
    /// Files whose edit, used in all tools, would remove every shared rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub empties_shared: Vec<String>,
    /// Files whose edit changes a shared rule and the tool's own lines in one
    /// save. Using it in all tools would share the tool's own lines, so the
    /// card offers only keeping it in the tool or putting the shared rules back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes_own_lines: Vec<String>,
    /// Files on this card that their tool deleted (the file is gone, not
    /// emptied or cut), so the app says "deleted" rather than "changed".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    /// Files whose command or subagent no other tool holds or would get:
    /// "all tools" means only their own tool, so the card does not offer it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only_in_its_tool: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullbackKind {
    Scope,
    #[default]
    Conflict,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSetupStatus {
    pub enabled: bool,
    pub adopted: bool,
    /// One-step Undo receipt for rules moved by Bring in, if still current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bring_in_undo_id: Option<String>,
    pub can_adopt: bool,
    pub can_restore: bool,
    pub in_sync: bool,
    /// A sync would change something for a reason other than a held or
    /// blocked tool file: shared rules not yet delivered, a failed write, or
    /// pending, staged, settings or draft changes. `in_sync` is also false
    /// while any file is held; this one is not, so a held file alone never
    /// asks for a sync.
    #[serde(default)]
    pub sync_needed: bool,
    pub proposals: Vec<PullbackCard>,
    /// Source files for these cards, with their actual owning tool.
    pub review_tools: BTreeMap<String, RulesSetupTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<i64>,
    #[serde(default)]
    pub tools: Vec<RulesToolStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_key_notices: Vec<String>,
    /// Plain notices about local rules and settings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Show the one-time notice for setups upgraded from source following.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rule_import_finished: bool,
    /// Rule plans that wait for the person's yes (`proposals` above is a
    /// different thing: edits found in a tool's own files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_plans: Vec<WaitingRulePlan>,
    /// Localizable states of the whole setup, such as saved rules that can't
    /// be read. `notes` carries the same in plain terminal words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notice_codes: Vec<RulesSetupNotice>,
    /// Rules Wenlan added or took out by itself, shown as one quiet line
    /// each with Undo (UX-SKILL-51). Not proposals and not counted as
    /// waiting on the person.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<AppliedChangeLine>,
}

/// One rule plan waiting for the person to confirm it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingRulePlan {
    pub id: String,
    /// Unix time in seconds after which the plan must be made again.
    pub expires_at: i64,
    /// The AI tool that proposed it, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposer: Option<String>,
    /// True for the one-time move of page rules, confirmed with
    /// `wenlan rules merge-pages`; other plans use `rules shared apply`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_merge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSetupTool {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesToolStatus {
    #[serde(flatten)]
    pub tool: RulesSetupTool,
    pub state: RulesToolState,
    pub counts: RulesToolCounts,
    /// Why the tool needs review when no answer alone explains it, such as a
    /// delivered rules file removed outside Wenlan or replaced with a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<RulesSetupCode>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RulesToolState {
    UpToDate,
    NeedsReview,
    #[default]
    NotManaged,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesToolCounts {
    pub rules: usize,
    pub skills: usize,
    pub commands: usize,
    pub subagents: usize,
    pub mcp: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesReviewList {
    pub items: Vec<RulesReviewItem>,
    pub review_tools: BTreeMap<String, RulesSetupTool>,
    /// Skills Wenlan moved to their author's new version by itself. They
    /// need nothing from the person; each can be undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated: Vec<SkillUpdatedLine>,
    /// Edits made in one tool that Wenlan sent to the other tools by
    /// itself. They need nothing from the person; each can be undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<ToolChangeSentLine>,
    /// AI suggestions Wenlan set aside because the saved skill changed after
    /// them (UX-SKILL-50): told once, nothing to answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set_aside: Vec<SkillSetAsideLine>,
    /// Rules Wenlan added to, or took out of, the person's tools by itself
    /// (UX-SKILL-51, UX-SKILL-52). One quiet line each, never a row and
    /// never counted with what needs the person; each can be undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<AppliedChangeLine>,
    /// Rules Wenlan took out more than 7 days ago that nobody put back: no
    /// news, so not in `applied`, but the Rules page still marks them "Not
    /// sent to your tools" and offers their Undo (UX-SKILL-51).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_back: Vec<AppliedChangeLine>,
    /// Skills the person removed lately. Each can be undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<SkillRemovedLine>,
    /// Rule lines added in one tool that Wenlan shared with every tool by
    /// itself. They need nothing from the person; each can be undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_lines: Vec<RuleLinesSharedLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSetAsideLine {
    /// Another one when more are set aside.
    pub id: String,
    pub name: String,
    pub count: usize,
}

/// `<name> removed from <tools>`, with Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRemovedLine {
    /// Names this removal for Undo.
    pub id: String,
    pub name: String,
    /// The tools whose copy was taken away, by display name.
    pub tools: Vec<String>,
    /// Exact folders taken away, for explaining every affected copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
    /// The removal stopped before Wenlan could prove every folder is safe to expire.
    #[serde(default)]
    pub recovery_pending: bool,
    /// The person deleted the copy in the tool itself; Wenlan leaves it out
    /// there and in no other tool. Undo puts it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
}

/// What a change Wenlan made by itself did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppliedChangeKind {
    /// `N rules added from your pages`.
    Added,
    /// `Wenlan stopped sending N rules that weren't your own words`.
    TakenOut,
    /// `<app> changed your rules`: an AI tool's change, applied and told after.
    Changed,
}

/// Where a change Wenlan made by itself came from, which words its result
/// line uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppliedChangeFrom {
    /// The person's pages.
    #[default]
    Pages,
    /// The weekly pass: what the person told their tools more than once,
    /// added to their shared rules. Said without a number.
    WeeklyPreferences,
    /// The weekly pass: what went wrong more than once, added to a rule
    /// read when needed. Said without a number.
    WeeklyLessons,
}

impl AppliedChangeFrom {
    pub fn is_pages(&self) -> bool {
        *self == Self::Pages
    }

    /// The plain result line of a weekly change; `None` for pages, whose
    /// line says how many.
    pub fn weekly_line(&self) -> Option<&'static str> {
        match self {
            Self::Pages => None,
            Self::WeeklyPreferences => {
                Some("Added to your rules: what you told your tools more than once")
            }
            Self::WeeklyLessons => {
                Some("Saved as a rule to read when needed: what went wrong more than once")
            }
        }
    }
}

/// One change Wenlan made to the person's rules by itself, for the result
/// line and its Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedChangeLine {
    /// Names this change for Undo.
    pub id: String,
    pub kind: AppliedChangeKind,
    /// The AI app or tool that made the change, for `Changed` (its own name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What the change came from. A weekly change has no number in its line.
    #[serde(default, skip_serializing_if = "AppliedChangeFrom::is_pages")]
    pub from: AppliedChangeFrom,
    /// How many rules.
    pub count: usize,
    /// Seconds since 1970.
    pub at: u64,
    /// Held back until a tool's file is reviewed. Not shown as done.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
    /// The rules, in the person's words, for a tool that reads them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<String>,
}

/// `GET /api/rules/personal/applied`: the changes Wenlan made by itself, and
/// what the person undid, so a later pass does not do it again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedChanges {
    pub changes: Vec<AppliedChangeLine>,
    /// The words of each rule the person undid, with case, spacing and
    /// punctuation taken out.
    #[serde(default)]
    pub undone: Vec<String>,
    /// The memories (`preference:<id>`) behind the rules the person undid.
    /// A pass does not propose a preference in this set again.
    #[serde(default)]
    pub undone_memories: Vec<String>,
}

/// The answer to an Undo of a change Wenlan made by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedChangeUndone {
    pub id: String,
    pub kind: AppliedChangeKind,
    /// How many lines the Undo changed.
    pub count: usize,
    /// Lines of an addition left in place because they are the person's now.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub kept: usize,
    /// The change had not been written yet: Undo only stops it from being sent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// `Claude Code added a rule, now also in Codex and Cursor`, with Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleLinesSharedLine {
    /// Names this line for Undo.
    pub id: String,
    /// The tool the line was added in, by display name.
    pub tool: String,
    /// The other tools that got it, by display name.
    pub tools: Vec<String>,
    /// Tools that did not get it yet: their rules file has an edit waiting
    /// for review, which Wenlan never writes over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    /// The rule lines as written, each a list item.
    pub lines: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
}

/// The most changes a page shows in full; the rest are counted.
pub const MOST_WORDS_SHOWN: usize = 30;

/// `Wenlan sent your <tool> change to <name> to <tools>`, with Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolChangeSentLine {
    /// Names this line for Undo.
    pub id: String,
    /// The code the AI tool that made the change was given for it, which
    /// `wenlan undo` lists and takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_code: Option<String>,
    /// The command or subagent.
    pub name: String,
    /// The tool the edit was made in.
    pub tool: String,
    /// The tools that got it.
    pub tools: Vec<String>,
    /// An AI tool's save of a skill Wenlan sent on by itself (UX-SKILL-50):
    /// `tool` is empty and Undo gives every tool the earlier text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_ai_tool: bool,
    /// That save came along from another of the person's computers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_library: bool,
    /// The AI tool's save added the skill, so Undo takes it out of every tool and Wenlan.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    /// A person answered a skill card: accepted, added, or dismissed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The old and the new words of the skill's text (UX-ASK-5). `None` when
    /// only its layout changed, or Wenlan could not read an earlier copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<crate::text_change::TextChanges>,
    /// The same changes in whole sentences, for "See what changed"; the first
    /// [`MOST_WORDS_SHOWN`] of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all_changes: Vec<crate::text_change::TextChange>,
    /// The skill's other files that changed with it, by path in its folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_files: Vec<String>,
    /// The person's other tools that did not get it, and why. `None` when
    /// Wenlan did not note them, so nothing may say "all your tools".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<Vec<ToolLeftOut>>,
    /// The tool it was made in has moved on since, so it is only in `tools`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub earlier: bool,
    /// Seconds since 1970.
    pub at: u64,
}

/// A connected tool a skill edit did not go to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ToolLeftOut {
    /// Its display name.
    pub tool: String,
    pub why: LeftOutReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOutReason {
    /// The tool does not have the skill.
    NotThere,
    /// The person keeps another version of it there.
    OwnVersion,
    /// The connected tool's folder is absent.
    FolderGone,
}

/// `<name> updated from <from> to <to> in <tools>`, with Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUpdatedLine {
    /// Names this update for Undo.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
    /// The tools whose copy changed, by display name.
    pub tools: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesReviewItem {
    pub id: String,
    pub answers: Vec<PullbackAction>,
    #[serde(flatten)]
    pub content: RulesReviewContent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RulesReviewContent {
    ToolEdit {
        card: PullbackCard,
    },
    SkillProposal {
        proposal: SkillProposal,
    },
    SkillUpdate {
        update: AdoptedSkillUpdate,
        /// Wenlan can download this version: the person can take it through
        /// its update plan. Otherwise the item can only be skipped.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        can_update: bool,
    },
    Settings {
        plan: SettingsPlan,
    },
    PersonalPlan {
        plan: crate::personal_rules::PersonalRulePlan,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissSkillUpdate {
    pub id: String,
}

/// What taking an adopted skill's new version does, shown to the person
/// before they say yes. `Update <name> from <from> to <to> in <tools>?`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUpdatePlan {
    /// The review item this plan is for.
    pub id: String,
    /// Names exactly this plan; the yes must carry it.
    pub token: String,
    pub name: String,
    /// The version in use now, when the source names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
    /// The tools whose copy changes, by display name.
    pub tools: Vec<String>,
    /// Each file of the skill that changes, once, by its path in the skill.
    pub files: Vec<SkillUpdateFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUpdateFile {
    pub path: String,
    pub change: SkillUpdateChange,
    /// The new file can run on the person's computer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runs: bool,
    /// Lines taken out and put in, for a changed text file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillUpdateChange {
    Added,
    Changed,
    Removed,
}

/// The person's yes to a [`SkillUpdatePlan`] they were shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeSkillUpdate {
    pub id: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUpdateTaken {
    pub name: String,
    pub to: String,
    pub tools: Vec<String>,
    /// Tools the undo did not reach: their rules file has an edit waiting
    /// for review, so the rule line is still there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
}

/// The selected action and source as shown to the person before approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullbackPreview {
    pub diff: String,
    pub plan: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_codes: Vec<RulesSetupNotice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diff_codes: Vec<RulesSetupCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullbackDecision {
    pub id: String,
    pub action: PullbackAction,
    /// The chosen alternative when several files changed the same rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A rule review that a host's question box can show whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolRuleReview {
    pub id: String,
    pub token: String,
    pub reason: String,
    pub tool: String,
    pub before: String,
    pub after: String,
    pub answers: Vec<PullbackAction>,
    pub leaves_shared: bool,
    /// Keeping it in its tool only moves the tool's added lines below the
    /// shared rules (the terminal says so too).
    #[serde(default)]
    pub tool_only_moves: bool,
    /// `before` and `after` hold only the changed lines, not whole texts,
    /// so the question cannot say where they sit.
    #[serde(default)]
    pub only_changed_lines: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolRuleReviews {
    pub count: usize,
    pub first_reason: Option<String>,
    pub first_askable: bool,
    pub cards: Vec<AiToolRuleReview>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolRuleReviewAnswer {
    pub id: String,
    pub token: String,
    pub choice: PullbackAction,
    pub source: crate::personal_rules::AiToolAnswerSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullbackAction {
    ToolOnly,
    AllTools,
    Dismiss,
    Revert,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CheckoutRulesRequest {
    pub repo: std::path::PathBuf,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CheckoutRulesReceipt {
    pub directory: std::path::PathBuf,
    pub report: RulesSyncReport,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectTeamRulesRequest {
    pub team: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedRulesProposalRequest {
    pub markdown: String,
}
/// The adoption note for a setup that is already adopted and has nothing new.
pub const NOTHING_NEW_TO_ADOPT_NOTE: &str =
    "No additional tools, commands, subagents or settings found.";

/// The `code` of the refusal when a shared rule line is no longer listed
/// (undone, kept, or past its days). A screen words it in the person's
/// language; the terminal shows the `error` text.
pub const RULE_LINE_NO_LONGER_LISTED_CODE: &str = "rule_line_no_longer_listed";
/// A confirmed shared edit is based on a superseded approved revision.
pub const SHARED_EDIT_STALE_REVISION_CODE: &str = "shared_edit_stale_revision";
pub const SHARED_EDIT_STALE_REVISION_MESSAGE: &str = "The team's rules changed since this edit. Run `wenlan rules sync`, then confirm it again with `wenlan rules shared-edits`.";
