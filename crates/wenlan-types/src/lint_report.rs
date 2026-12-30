// SPDX-License-Identifier: Apache-2.0
use super::*;
use serde::{de::Error as _, Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintTotals {
    checks: u32,
    passed: u32,
    findings: u32,
    actionable_findings: u32,
    advisory_findings: u32,
    incomplete: u32,
}
impl LintTotals {
    fn from_checks(checks: &[LintCheckResult]) -> Result<Self, LintContractError> {
        let checks_count =
            u32::try_from(checks.len()).map_err(|_| LintContractError::TooManyChecks)?;
        let mut totals = Self {
            checks: checks_count,
            passed: 0,
            findings: 0,
            actionable_findings: 0,
            advisory_findings: 0,
            incomplete: 0,
        };
        for check in checks {
            match check.outcome {
                LintOutcome::Pass => totals.passed += 1,
                LintOutcome::Finding => {
                    totals.findings += 1;
                    match check.gate_effect() {
                        LintGateEffect::Actionable => totals.actionable_findings += 1,
                        LintGateEffect::Advisory => totals.advisory_findings += 1,
                    }
                }
                LintOutcome::NotRunPrerequisite
                | LintOutcome::InconsistentSnapshot
                | LintOutcome::FailedToRun => totals.incomplete += 1,
            }
        }
        Ok(totals)
    }
    pub const fn checks(&self) -> u32 {
        self.checks
    }
    pub const fn findings(&self) -> u32 {
        self.findings
    }
    pub const fn actionable_findings(&self) -> u32 {
        self.actionable_findings
    }
    pub const fn advisory_findings(&self) -> u32 {
        self.advisory_findings
    }
    pub const fn passed(&self) -> u32 {
        self.passed
    }
    pub const fn incomplete(&self) -> u32 {
        self.incomplete
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LintReport {
    report_schema_version: u16,
    check_catalog_version: u16,
    profile: LintProfile,
    scope: LintScope,
    capability_context: LintCapabilityContext,
    snapshots: LintSnapshotReceipts,
    config_fingerprint: LintConfigFingerprint,
    producer_receipt: LintProducerReceipt,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_work: Option<LintAgentWork>,
    checks: Vec<LintCheckResult>,
    totals: LintTotals,
    complete: bool,
}
#[derive(Deserialize)]
struct LintReportWire {
    report_schema_version: u16,
    check_catalog_version: u16,
    profile: LintProfile,
    scope: LintScope,
    capability_context: LintCapabilityContext,
    snapshots: LintSnapshotReceipts,
    config_fingerprint: LintConfigFingerprint,
    producer_receipt: LintProducerReceipt,
    #[serde(default)]
    agent_work: Option<LintAgentWork>,
    checks: Vec<LintCheckResult>,
    totals: LintTotals,
    complete: bool,
}
impl LintReport {
    pub fn try_new(
        scope: LintScope,
        capability_context: LintCapabilityContext,
        snapshots: LintSnapshotReceipts,
        config_fingerprint: LintConfigFingerprint,
        producer_receipt: LintProducerReceipt,
        checks: Vec<LintCheckResult>,
    ) -> Result<Self, LintContractError> {
        Self::try_new_for_profile(
            LintProfile::General,
            scope,
            capability_context,
            snapshots,
            config_fingerprint,
            producer_receipt,
            checks,
        )
    }

    pub fn try_new_for_profile(
        profile: LintProfile,
        scope: LintScope,
        capability_context: LintCapabilityContext,
        snapshots: LintSnapshotReceipts,
        config_fingerprint: LintConfigFingerprint,
        producer_receipt: LintProducerReceipt,
        checks: Vec<LintCheckResult>,
    ) -> Result<Self, LintContractError> {
        Self::try_new_for_profile_with_agent_work(
            profile,
            scope,
            capability_context,
            snapshots,
            config_fingerprint,
            producer_receipt,
            checks,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new_for_profile_with_agent_work(
        profile: LintProfile,
        scope: LintScope,
        capability_context: LintCapabilityContext,
        snapshots: LintSnapshotReceipts,
        config_fingerprint: LintConfigFingerprint,
        producer_receipt: LintProducerReceipt,
        mut checks: Vec<LintCheckResult>,
        agent_work: Option<LintAgentWork>,
    ) -> Result<Self, LintContractError> {
        if profile == LintProfile::General && agent_work.is_some() {
            return Err(LintContractError::InvalidAgentWork);
        }
        checks.sort_by(|left, right| left.check_id().cmp(right.check_id()));
        let totals = LintTotals::from_checks(&checks)?;
        let complete = checks.iter().all(|check| check.outcome.is_complete());
        Ok(Self {
            report_schema_version: LINT_REPORT_SCHEMA_VERSION,
            check_catalog_version: LINT_CHECK_CATALOG_VERSION,
            profile,
            scope,
            capability_context,
            snapshots,
            config_fingerprint,
            producer_receipt,
            agent_work,
            checks,
            totals,
            complete,
        })
    }
    pub const fn complete(&self) -> bool {
        self.complete
    }
    pub const fn profile(&self) -> LintProfile {
        self.profile
    }
    pub const fn totals(&self) -> &LintTotals {
        &self.totals
    }
    pub fn checks(&self) -> &[LintCheckResult] {
        &self.checks
    }
    pub fn scope(&self) -> &LintScope {
        &self.scope
    }
    pub const fn capability_context(&self) -> LintCapabilityContext {
        self.capability_context
    }
    pub fn snapshots(&self) -> &LintSnapshotReceipts {
        &self.snapshots
    }
    pub fn config_fingerprint(&self) -> &LintConfigFingerprint {
        &self.config_fingerprint
    }
    pub fn producer_receipt(&self) -> &LintProducerReceipt {
        &self.producer_receipt
    }
    pub fn agent_work(&self) -> Option<&LintAgentWork> {
        self.agent_work.as_ref()
    }
}
impl<'de> Deserialize<'de> for LintReport {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = LintReportWire::deserialize(deserializer)?;
        if wire.report_schema_version != LINT_REPORT_SCHEMA_VERSION {
            return Err(D::Error::custom(LintContractError::UnsupportedReportSchema));
        }
        if wire.check_catalog_version != LINT_CHECK_CATALOG_VERSION {
            return Err(D::Error::custom(LintContractError::UnsupportedCheckCatalog));
        }
        let expected_checks = match wire.profile {
            LintProfile::General => LINT_GENERAL_CHECK_COUNT,
            LintProfile::Deep => LINT_DEEP_CHECK_COUNT,
        };
        let unique_ids = wire
            .checks
            .iter()
            .map(LintCheckResult::check_id)
            .collect::<BTreeSet<_>>();
        if wire.checks.len() != expected_checks || unique_ids.len() != wire.checks.len() {
            return Err(D::Error::custom(LintContractError::InvalidCatalogShape));
        }
        if wire.checks.iter().any(|check| {
            canonical_gate_effect(wire.profile, check.check_id()) != Some(check.gate_effect())
        }) {
            return Err(D::Error::custom(LintContractError::InvalidCatalogShape));
        }
        let report = Self::try_new_for_profile_with_agent_work(
            wire.profile,
            wire.scope,
            wire.capability_context,
            wire.snapshots,
            wire.config_fingerprint,
            wire.producer_receipt,
            wire.checks,
            wire.agent_work,
        )
        .map_err(D::Error::custom)?;
        if report.totals != wire.totals {
            return Err(D::Error::custom(LintContractError::InvalidTotals));
        }
        if report.complete != wire.complete {
            return Err(D::Error::custom(LintContractError::InvalidCompleteness));
        }
        Ok(report)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<LintProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
}

impl LintQuery {
    pub const fn new(profile: Option<LintProfile>, space: Option<String>) -> Self {
        Self { profile, space }
    }

    pub fn applied_profile(&self) -> LintProfile {
        self.profile.unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintRequestQuery {
    #[serde(flatten)]
    lint: LintQuery,
    #[serde(default, skip_serializing_if = "is_false")]
    external_egress: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    agent_assist: bool,
}

impl LintRequestQuery {
    pub const fn new(lint: LintQuery, external_egress: bool, agent_assist: bool) -> Self {
        Self {
            lint,
            external_egress,
            agent_assist,
        }
    }

    pub const fn lint(&self) -> &LintQuery {
        &self.lint
    }

    pub const fn external_egress(&self) -> bool {
        self.external_egress
    }

    pub const fn agent_assist(&self) -> bool {
        self.agent_assist
    }
}

const fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintErrorResponse {
    error: String,
}

impl LintErrorResponse {
    pub fn new(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
        }
    }

    pub fn error(&self) -> &str {
        &self.error
    }
}

impl LintReport {
    /// The report as the text `wenlan lint` prints and the MCP `lint` tool
    /// returns: totals, then what needs a look, in words a stranger knows,
    /// with what to do. The check's id and its evidence end each entry, for
    /// an agent or a bug report. The typed report stays the contract.
    pub fn render_text(&self) -> String {
        self.render_text_advising(None)
    }

    /// [`Self::render_text`], with other advice for one check: `(check id,
    /// what to do)`, for a cause only the caller can see.
    pub fn render_text_advising(&self, instead: Option<(&str, &str)>) -> String {
        let totals = self.totals();
        let mut output = format!(
            "Lint: {} check{}, {} fine, {} to fix, {} worth knowing, {} not finished\n",
            totals.checks(),
            if totals.checks() == 1 { "" } else { "s" },
            totals.passed(),
            totals.actionable_findings(),
            totals.advisory_findings(),
            totals.incomplete()
        );
        if let Some(work) = self.agent_work() {
            output.push_str(&format!(
                "Agent work: {} bounded records; digest={}\n",
                work.records().len(),
                work.work_digest().as_str()
            ));
        }
        let findings = |gate_effect: LintGateEffect| {
            move |check: &LintCheckResult| {
                check.outcome() == LintOutcome::Finding && check.gate_effect() == gate_effect
            }
        };
        append_section(
            &mut output,
            "To fix",
            self,
            instead,
            findings(LintGateEffect::Actionable),
        );
        append_section(
            &mut output,
            "Worth knowing",
            self,
            instead,
            findings(LintGateEffect::Advisory),
        );
        // A check that passed but still carries advice is waiting on the owner, not
        // broken, e.g. a graph channel with no model source chosen. It is not a
        // finding and does not change the exit code, but the reader still has to see
        // the one thing they can do about it.
        append_section(&mut output, "Waiting on you", self, instead, |check| {
            check.outcome() == LintOutcome::Pass && check.action_code().is_some()
        });
        append_section(&mut output, "Not finished", self, instead, |check| {
            !matches!(check.outcome(), LintOutcome::Pass | LintOutcome::Finding)
        });
        output
    }
}

/// One section, or nothing when no check belongs in it. Checks with the same
/// advice stand together, with that advice once under them.
fn append_section(
    output: &mut String,
    label: &str,
    report: &LintReport,
    instead: Option<(&str, &str)>,
    belongs: impl Fn(&LintCheckResult) -> bool,
) {
    let checks: Vec<_> = report
        .checks()
        .iter()
        .filter(|check| belongs(check))
        .collect();
    if checks.is_empty() {
        return;
    }
    output.push_str(&format!("\n{label} ({}):\n", checks.len()));
    let mut groups: Vec<(String, Vec<&LintCheckResult>)> = Vec::new();
    for check in checks {
        let action = match (instead, check.recommendation_code(), check.action_code()) {
            (Some((id, action)), _, _) if id == check.check_id() => action,
            (_, Some(recommendation), _) => recommendation.action(),
            (_, None, Some(action)) => action.action(),
            (_, None, None) => "",
        };
        let says = if check.outcome() == LintOutcome::Finding {
            action.to_string()
        } else {
            format!("{} {action}", check.summary_code().meaning())
        };
        match groups.iter_mut().find(|(said, _)| *said == says) {
            Some((_, checks)) => checks.push(check),
            None => groups.push((says, vec![check])),
        }
    }
    for (says, checks) in groups {
        let finding = checks[0].outcome() == LintOutcome::Finding;
        // One cause, such as a pages folder that is gone, can stop every check.
        let shown = if finding { checks.len() } else { 8 };
        for check in checks.iter().take(shown) {
            // A check that found nothing, or never ran, must not read as a finding.
            output.push_str(if finding { "  " } else { "  Checking: " });
            output.push_str(check_subject(check.check_id()));
            if finding {
                append_counts(output, check);
            }
            output.push_str(&format!(" [{}]\n", id_and_evidence(check)));
        }
        if checks.len() > shown {
            output.push_str(&format!(
                "  and {} more (`wenlan lint --format json` lists them)\n",
                checks.len() - shown
            ));
        }
        output.push_str(&format!("    {}\n", says.trim_end()));
    }
}

fn append_counts(output: &mut String, check: &LintCheckResult) {
    let affected =
        check
            .metrics()
            .iter()
            .find_map(|metric| match (metric.code(), metric.value()) {
                (LintMetricCode::AffectedRecords, LintMetricValue::Count { value }) => Some(*value),
                _ => None,
            });
    let evaluated = check.coverage().evaluated();
    let unread = check.coverage().denominator() - evaluated;
    if let Some(affected) = affected {
        output.push_str(&format!(": {affected} of {evaluated}"));
    }
    if unread > 0 {
        output.push_str(&format!(" ({unread} not looked at)"));
    }
}

fn id_and_evidence(check: &LintCheckResult) -> String {
    let evidence = check
        .evidence()
        .iter()
        .take(8)
        .map(evidence_name)
        .collect::<Vec<_>>();
    let more = check.evidence().len() - evidence.len();
    let mut text = check.check_id().to_string();
    if !evidence.is_empty() {
        text.push(' ');
        text.push_str(&evidence.join(","));
    }
    if more > 0 {
        text.push_str(&format!(",+{more}_more"));
    }
    text
}

fn evidence_name(evidence: &LintEvidenceRef) -> String {
    match evidence {
        LintEvidenceRef::OpaqueId { opaque_id } => format!("opaque:{}", opaque_id.ordinal()),
        LintEvidenceRef::OpaqueDigest { opaque_digest } => {
            format!("opaque-digest:{}", opaque_digest.as_str())
        }
        LintEvidenceRef::ReasonCode { reason_code } => {
            format!("reason:{}", reason_name(*reason_code))
        }
        LintEvidenceRef::SafeRootRelativePath {
            safe_root_relative_path,
        } => format!("path:{safe_root_relative_path:?}"),
        LintEvidenceRef::SemanticFinding { finding } => format!(
            "semantic:{}:{:?}:{:?}:{}:{:?}",
            finding.candidate_id().ordinal(),
            finding.proposed_action(),
            finding.reason_code(),
            finding.confidence_basis_points(),
            finding.provider_route(),
        ),
    }
}

const fn reason_name(reason: LintReasonCode) -> &'static str {
    match reason {
        LintReasonCode::MissingArtifact => "missing_artifact",
        LintReasonCode::InvalidCatalogState => "invalid_catalog_state",
        LintReasonCode::ExpectedEmptySubstrate => "expected_empty_substrate",
        LintReasonCode::InvalidSourceConfiguration => "invalid_source_configuration",
        LintReasonCode::TerminalOperationFailure => "terminal_operation_failure",
        LintReasonCode::ExpiredRetry => "expired_retry",
        LintReasonCode::InvalidOperationState => "invalid_operation_state",
        LintReasonCode::DurableNoProgress => "durable_no_progress",
        LintReasonCode::SemanticProviderUnavailable => "semantic_provider_unavailable",
        LintReasonCode::InsufficientSemanticEvidence => "insufficient_semantic_evidence",
        LintReasonCode::SemanticExecutionFailure => "semantic_execution_failure",
        LintReasonCode::SemanticAgentAdjudicationRequired => "semantic_agent_adjudication_required",
        LintReasonCode::SemanticAgentWorkStale => "semantic_agent_work_stale",
        LintReasonCode::SemanticAgentSubmissionInvalid => "semantic_agent_submission_invalid",
        LintReasonCode::SemanticCandidateGenerationFailure => {
            "semantic_candidate_generation_failure"
        }
        LintReasonCode::SemanticPopulationIncomplete => "semantic_population_incomplete",
        LintReasonCode::SemanticDisagreementUnresolved => "semantic_disagreement_unresolved",
        LintReasonCode::SemanticSecondJudgeRequired => "semantic_second_judge_required",
    }
}
