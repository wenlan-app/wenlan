// SPDX-License-Identifier: Apache-2.0
//! The weekly pass that turns repeats into rules (UX-SKILL-54).
//!
//! Once a week, in the night, after the night's own work and while the
//! computer is quiet, what the nights kept and the person met again in
//! another conversation becomes rules Wenlan applies itself and tells the
//! person after, with Undo:
//!
//! - a preference seen in two or more separate conversations goes into the
//!   person's shared rules;
//! - a tool problem or a lesson seen in two or more goes into one rule the
//!   AI reads only when needed.
//!
//! Everything that is the person's, undone or already covered is left alone
//! by the shared path (`wenlan_core::rule_auto::decide`). On by default;
//! the person can turn it off (`weekly_rules_enabled`). A failure is quiet and the
//! next night tries again.

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use wenlan_core::db::MemoryDB;
use wenlan_core::rule_auto::{AutoCaller, AutoLine, AutoOp, AutoTarget};
use wenlan_core::weekly_retro::{retro_lines, RetroLines, RetroMemory, LESSONS_RULE};

use crate::error::ServerError;
use crate::rulesync_routes::personal_rules::applied::{self, AutoOutcome, AutoRequest};
use crate::rulesync_routes::personal_rules::{PageRule, PageRuleSnapshot};
use crate::state::SharedState;

/// Where the last run is kept (`app_metadata`), as Unix seconds.
pub const LAST_RUN_KEY: &str = "weekly_rules_last_run_v1";

/// Where the last try is kept (`app_metadata`), as Unix seconds. A try that
/// failed or was skipped is not tried again until the next night.
pub const LAST_ATTEMPT_KEY: &str = "weekly_rules_last_attempt_v1";

/// At most one run in this many seconds (7 days).
pub const RUN_EVERY_SECS: i64 = 7 * 24 * 60 * 60;

/// At most one try in this many seconds: once a night, whatever the outcome.
pub const TRY_EVERY_SECS: i64 = 12 * 60 * 60;

/// Whether a run is due: the switch is on and a week has passed since the
/// last one (or there was none).
pub fn due(enabled: bool, last_run: Option<i64>, now: i64) -> bool {
    enabled && last_run.is_none_or(|last| now.saturating_sub(last) >= RUN_EVERY_SECS)
}

/// A preference as a line of the shared rules: no page behind it, named by
/// its memory, and not the person's own (they did not confirm it).
fn preference_rule(line: &AutoLine) -> PageRule {
    PageRule {
        text: line.text.clone(),
        source_text: line.text.clone(),
        location: wenlan_types::personal_rules::PageRuleLocation {
            page_id: None,
            line: 1,
        },
        rule_id: line.rule_id.clone().unwrap_or_default(),
        author: None,
        proposer: None,
        person_made: false,
        source_page_id: String::new(),
        source_quote: String::new(),
    }
}

/// The two changes the pass asks for, each only when it has lines.
pub(crate) fn requests(lines: RetroLines) -> Vec<AutoRequest> {
    let mut out = Vec::new();
    if !lines.preferences.is_empty() {
        let rules = lines.preferences.iter().map(preference_rule).collect();
        out.push(AutoRequest {
            caller: AutoCaller::WeeklyRetro,
            target: AutoTarget::Shared,
            op: AutoOp::Add,
            lines: lines.preferences,
            waiting_id: None,
            snapshot: PageRuleSnapshot {
                rules,
                ..Default::default()
            },
        });
    }
    if !lines.lessons.is_empty() {
        out.push(AutoRequest {
            caller: AutoCaller::WeeklyRetro,
            target: AutoTarget::ReadWhenNeeded {
                name: LESSONS_RULE.to_owned(),
            },
            op: AutoOp::Add,
            lines: lines.lessons,
            waiting_id: None,
            snapshot: PageRuleSnapshot::default(),
        });
    }
    out
}

/// Apply what `memories` earn, one request at a time. The first failure stops
/// the pass, so the whole week is tried again.
pub(crate) async fn apply_week<F, Fut>(
    memories: &[RetroMemory],
    mut apply: F,
) -> Result<Vec<AutoOutcome>, ServerError>
where
    F: FnMut(AutoRequest) -> Fut,
    Fut: Future<Output = Result<AutoOutcome, ServerError>>,
{
    let mut outcomes = Vec::new();
    for request in requests(retro_lines(memories)) {
        outcomes.push(apply(request).await?);
    }
    Ok(outcomes)
}

/// One run when it is due: read what repeated, apply it, and keep the time.
/// The run time is kept only when the whole pass went through, so a failure
/// is tried again, but the try time is kept first: a failed or skipped pass
/// waits for the next night instead of retrying every quiet moment of this
/// one. `undone` is what the person took back. Returns whether it ran.
pub(crate) async fn run_with<F, Fut>(
    db: &MemoryDB,
    enabled: bool,
    now: i64,
    undone: &BTreeSet<String>,
    apply: F,
) -> Result<bool, ServerError>
where
    F: FnMut(AutoRequest) -> Fut,
    Fut: Future<Output = Result<AutoOutcome, ServerError>>,
{
    run_over(db, enabled, now, db.weekly_retro_memories(undone), apply).await
}

/// [`run_with`] over the rows `memories` reads, which are read only once the
/// run is due and has not been tried tonight.
pub(crate) async fn run_over<M, F, Fut>(
    db: &MemoryDB,
    enabled: bool,
    now: i64,
    memories: M,
    apply: F,
) -> Result<bool, ServerError>
where
    M: Future<Output = Result<Vec<RetroMemory>, wenlan_core::WenlanError>>,
    F: FnMut(AutoRequest) -> Fut,
    Fut: Future<Output = Result<AutoOutcome, ServerError>>,
{
    let stored = |key: &'static str| async move {
        Ok::<_, ServerError>(
            db.get_app_metadata(key)
                .await?
                .and_then(|value| value.trim().parse::<i64>().ok()),
        )
    };
    if !due(enabled, stored(LAST_RUN_KEY).await?, now) {
        return Ok(false);
    }
    if stored(LAST_ATTEMPT_KEY)
        .await?
        .is_some_and(|last| now.saturating_sub(last) < TRY_EVERY_SECS)
    {
        return Ok(false);
    }
    db.set_app_metadata(LAST_ATTEMPT_KEY, &now.to_string())
        .await?;
    let memories = memories.await?;
    apply_week(&memories, apply).await?;
    db.set_app_metadata(LAST_RUN_KEY, &now.to_string()).await?;
    Ok(true)
}

static RUNNING: AtomicBool = AtomicBool::new(false);

struct RunningGuard;

impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

/// Start the weekly pass in the background when it is on and due. The caller
/// has checked that it is night and the computer is quiet. Quiet: nothing
/// here asks the person, and a failure only means the next night tries again.
pub fn spawn_if_due(shared: SharedState) {
    if !wenlan_core::config::load_config().weekly_rules_enabled {
        return;
    }
    if RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    tokio::spawn(async move {
        let _running = RunningGuard;
        if let Err(error) = run(&shared).await {
            tracing::debug!(%error, "[rules] the weekly pass waits for the next night");
        }
    });
}

async fn run(shared: &SharedState) -> Result<(), ServerError> {
    // Rules are only changed once the page rules have moved into shared.
    if !crate::rulesync_routes::personal_rules::page_rules_merged()? {
        return Ok(());
    }
    let db = shared
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    // A pass over the library never waits behind another one.
    let Ok(_serial) = crate::skill_grow::SKILLS_MUTATION_LOCK.try_lock() else {
        return Ok(());
    };
    let enabled = wenlan_core::config::load_config().weekly_rules_enabled;
    let now = chrono::Utc::now().timestamp();
    let undone = applied::undone_entries().await?;
    let ran = run_with(&db, enabled, now, &undone, |request| {
        applied::apply_by_wenlan(shared, request)
    })
    .await?;
    if ran {
        tracing::info!("[rules] the weekly pass ran");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill_grow::tests::Scratch;
    use wenlan_core::weekly_retro::RetroKind;

    const DAY: i64 = 24 * 60 * 60;

    #[test]
    fn ux_skill_54_it_runs_when_on_and_a_week_has_passed() {
        let now = 10 * RUN_EVERY_SECS;
        assert!(!due(false, None, now), "off means never");
        assert!(due(true, None, now));
        assert!(!due(true, Some(now - 6 * DAY), now));
        assert!(due(true, Some(now - 7 * DAY), now));
        // A clock set back is not a reason to run again.
        assert!(!due(true, Some(now + DAY), now));
    }

    #[tokio::test]
    async fn ux_skill_54_one_run_a_week_and_none_while_off() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let scratch = Scratch::new(true).await;
        let apply = |_request: AutoRequest| async { Ok(AutoOutcome::Nothing) };
        let now = 1_800_000_000;
        let none = BTreeSet::new();
        // Off: nothing is read and no time is kept.
        assert!(!run_with(&scratch.db, false, now, &none, apply)
            .await
            .unwrap());
        assert_eq!(
            scratch.db.get_app_metadata(LAST_RUN_KEY).await.unwrap(),
            None
        );
        // On: it runs and keeps the time.
        assert!(run_with(&scratch.db, true, now, &none, apply)
            .await
            .unwrap());
        assert_eq!(
            scratch.db.get_app_metadata(LAST_RUN_KEY).await.unwrap(),
            Some(now.to_string())
        );
        // The next nights of the week do not run it again.
        for days in 1..7 {
            assert!(!run_with(&scratch.db, true, now + days * DAY, &none, apply)
                .await
                .unwrap());
        }
        // A week later it does.
        assert!(run_with(&scratch.db, true, now + 7 * DAY, &none, apply)
            .await
            .unwrap());
    }

    fn repeated(id: &str, kind: RetroKind) -> RetroMemory {
        RetroMemory {
            id: id.into(),
            kind,
            text: format!("Text of {id}."),
            first: Some(("claude-code".into(), "a".into())),
            again: vec![("claude-code".into(), "b".into())],
            confirmed: false,
            forgotten: false,
        }
    }

    #[tokio::test]
    async fn ux_skill_54_a_failed_pass_waits_for_the_next_night() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let scratch = Scratch::new(true).await;
        let now = 1_800_000_000;
        let rows = || async { Ok(vec![repeated("p", RetroKind::Preference)]) };
        let calls = std::cell::Cell::new(0);
        let failing = |_request: AutoRequest| {
            calls.set(calls.get() + 1);
            async { Err::<AutoOutcome, _>(ServerError::Conflict("needs review".into())) }
        };
        assert!(run_over(&scratch.db, true, now, rows(), failing)
            .await
            .is_err());
        assert_eq!(calls.get(), 1);
        // The run time is not kept, but the try is: the quiet moments of the
        // same night do not try again.
        assert_eq!(
            scratch.db.get_app_metadata(LAST_RUN_KEY).await.unwrap(),
            None
        );
        assert!(!run_over(&scratch.db, true, now + 3_600, rows(), failing)
            .await
            .unwrap());
        assert_eq!(calls.get(), 1);
        // The next night tries again, and a pass that goes through is done.
        let ok = |_request: AutoRequest| async { Ok(AutoOutcome::Nothing) };
        assert!(run_over(&scratch.db, true, now + DAY, rows(), ok)
            .await
            .unwrap());
        assert_eq!(
            scratch.db.get_app_metadata(LAST_RUN_KEY).await.unwrap(),
            Some((now + DAY).to_string())
        );
    }

    #[tokio::test]
    async fn ux_skill_54_a_failed_pass_is_tried_again_and_asks_for_nothing_it_has_not_earned() {
        let memory = |id: &str, kind, sessions: &[&str]| RetroMemory {
            id: id.into(),
            kind,
            text: format!("Text of {id}."),
            first: Some(("claude-code".into(), sessions[0].into())),
            again: sessions[1..]
                .iter()
                .map(|s| ("claude-code".into(), (*s).into()))
                .collect(),
            confirmed: false,
            forgotten: false,
        };
        let rows = [
            memory("p", RetroKind::Preference, &["a", "b"]),
            memory("l", RetroKind::Lesson, &["a", "b"]),
            memory("one", RetroKind::Preference, &["a"]),
        ];
        // Each request names its own target and the weekly caller.
        let mut seen = Vec::new();
        let outcomes = apply_week(&rows, |request| {
            seen.push((request.caller, request.target.clone(), request.lines.len()));
            async { Ok(AutoOutcome::Nothing) }
        })
        .await
        .unwrap();
        assert_eq!(outcomes.len(), 2);
        assert_eq!(
            seen,
            [
                (AutoCaller::WeeklyRetro, AutoTarget::Shared, 1),
                (
                    AutoCaller::WeeklyRetro,
                    AutoTarget::ReadWhenNeeded {
                        name: LESSONS_RULE.into()
                    },
                    1
                ),
            ]
        );
        // A failure stops the pass and is reported, so the week is retried.
        let failed = apply_week(&rows, |_| async {
            Err(ServerError::Conflict("a tool needs review".into()))
        })
        .await;
        assert!(failed.is_err());
    }
}
