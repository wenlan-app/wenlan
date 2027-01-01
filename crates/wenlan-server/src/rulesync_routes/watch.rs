// SPDX-License-Identifier: Apache-2.0
//! Discover personal changes and deliver accepted content under the setup lock.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicI64, Ordering},
    time::{Duration, SystemTime},
};

use anyhow::{bail, ensure, Context, Result};
use fs2::FileExt;

use super::{
    group_drafts, inspect_rule, needs_conflict_card, record_rule_edit, snapshot_has_credentials,
    storage::{
        note_saved_rules, save_manifest, saved_rules_unreadable, BlobHash, StoredSetup, MANIFEST,
    },
    Code, Kind, Manifest, Setup, SkillPackages,
};
use crate::rulesync_apply::{FileMode, FileRoot, Snapshot};
use crate::state::SharedState;
use wenlan_core::{rulesync_renderer::RenderSession, rulesync_skill::SkillFiles};

use wenlan_core::rulesync_personal::enabled;

static LAST_CHECK: AtomicI64 = AtomicI64::new(0);

pub(super) fn last_checked_at() -> Option<i64> {
    let stamp = LAST_CHECK.load(Ordering::Relaxed);
    (stamp > 0).then_some(stamp)
}

/// How long a command, subagent or skill must be left alone before the
/// background check sends an edit of it on. Undo gives back what a tool had
/// before the last send, so an edit still being made waits until it is whole.
const SETTLED: Duration = Duration::from_secs(2 * 60);

fn send_settled_edits(
    setup: &Setup,
    generated: &crate::skill_grow::ToolFileLines,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> bool {
    setup
        .send_plain_edits_left_for(SETTLED, generated, render)
        .answered
}

#[derive(Default)]
pub struct RulesWatch {
    rules: BTreeMap<PathBuf, WatchedRule>,
    #[cfg(test)]
    reads: usize,
}

struct WatchedRule {
    stamp: (SystemTime, u64),
    content: Snapshot,
    hash: BlobHash,
    mode: FileMode,
}

impl RulesWatch {
    /// Keep filesystem work off the Tokio executor and retain the cache after
    /// recoverable failures. Report only fixed operation names, without causes
    /// that can contain absolute paths or rule text.
    pub async fn check(mut self, data: PathBuf, state: &SharedState) -> Self {
        if !enabled()
            || matches!(fs::symlink_metadata(data.join(MANIFEST)), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            return Self::default();
        }
        // Rules Wenlan applies by itself: retry a change that waited on a
        // tool's file, and the one-time cleanup of page-made lines.
        super::personal_rules::applied::rules_tick(state).await;
        let generated = match super::personal_rules::tool_lines_within(
            state,
            super::personal_rules::LIBRARY_WAIT,
        )
        .await
        {
            Ok(rules) => Some(rules),
            Err(_) => {
                tracing::warn!("rules watch could not read approved rules; will retry");
                None
            }
        };
        // What the person typed in a rule file of a whole library goes in
        // first, so this round brings it to the tools.
        if let Some(generated) = &generated {
            super::personal_rules::files::files_tick(generated.clone()).await;
        }
        match tokio::task::spawn_blocking(move || {
            let result = self.round(true, &data, Setup::tool_home, |setup, root, manifest| {
                let Some(generated) = generated.as_ref() else {
                    return Ok(());
                };
                if !enabled() {
                    return Ok(());
                }
                let session = RenderSession::new(&setup.binary);
                setup.watch_delivery(
                    root,
                    manifest,
                    generated,
                    |target, source| setup.render_member_rule(&session, target, source),
                    |target, skills| setup.render_skills(&session, target, skills),
                )
            });
            match result {
                Ok(true) => {
                    LAST_CHECK.store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
                    // A plain list line a tool added to its own rules file
                    // goes to every tool without a question (UX-SKILL-10),
                    // and so does a plain edit of a command, subagent or
                    // skill the round just found (UX-SKILL-44, UX-SKILL-45).
                    if let (Some(generated), Ok(setup)) = (&generated, Setup::system_ready()) {
                        // Sync may have gone off while the renderer got ready.
                        if enabled() {
                            let session = RenderSession::new(&setup.binary);
                            send_settled_edits(&setup, generated, |target, skills| {
                                setup.render_skills(&session, target, skills)
                            });
                        }
                    }
                }
                Ok(false) => (),
                // Saved rules that can't be read are logged once where they are read.
                Err(error) if saved_rules_unreadable(&error) => (),
                Err(_) => tracing::warn!("rules watch round failed; will retry"),
            }
            self
        })
        .await
        {
            Ok(watch) => watch,
            Err(_) => {
                tracing::warn!("rules watch worker failed; will retry");
                Self::default()
            }
        }
    }

    fn round(
        &mut self,
        enabled: bool,
        data: &Path,
        resolve_home: impl FnOnce() -> Result<PathBuf>,
        deliver: impl FnOnce(&Setup, &FileRoot, &mut Manifest) -> Result<()>,
    ) -> Result<bool> {
        if !enabled {
            return Ok(false);
        }
        match fs::symlink_metadata(data.join(MANIFEST)) {
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                *self = Self::default();
                return Ok(false);
            }
            Err(error) => return Err(error).context("check for rules setup"),
        }

        let data_root = FileRoot::open(data)
            .context("open rules setup directory")?
            .with_private_directories();
        let lock = data_root
            .open_existing_private_lock()
            .context("open rules setup lock")?;
        match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => (),
            Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                return Ok(false);
            }
            Err(error) => return Err(error).context("acquire rules setup lock"),
        }

        let Some(stored) = StoredSetup::read(&data_root)
            .context("read rules setup manifest")?
            .filter(|stored| stored.state.adopted && !stored.state.settings_only)
        else {
            *self = Self::default();
            return Ok(false);
        };
        // Leave interrupted operations to the existing Sync/review recovery path.
        if !stored.state.pending.is_empty()
            || !stored.state.stages.is_empty()
            || !stored.state.extension_paths.is_empty()
            || stored.state.settings_batch.is_some()
        {
            return Ok(false);
        }

        let home = resolve_home().context("resolve tool home")?;
        let root = FileRoot::open_home(&home).context("open tool home")?;
        let setup = Setup::new(home, data.to_owned());
        let loaded = stored.load_contents(&data_root);
        note_saved_rules(loaded.as_ref().err());
        let mut manifest = loaded.context("load rules setup receipts")?;
        if setup.finish_legacy_rule_import(&mut manifest)? {
            return Ok(true);
        }
        self.rules
            .retain(|path, _| stored.state.delivered.contains_key(path));
        let mut changed = Vec::new();
        for (path, delivery) in stored.state.active_deliveries() {
            if !matches!(delivery.kind, Kind::Rule { .. })
                || stored.state.recovery_issues.contains_key(path)
            {
                self.rules.remove(path);
                continue;
            }
            let Some(rule) = self.read_rule(&root, path)? else {
                continue;
            };
            let receipt = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
            if !matches!(receipt, Snapshot::File { bytes, mode }
                if *bytes == rule.hash && *mode == rule.mode)
            {
                changed.push(path);
            }
        }
        let mut blocked = BTreeMap::new();
        let mut drafts = Vec::new();
        for path in changed {
            let current = self.rules[path].content.clone();
            if let Some(draft) = inspect_rule(
                data,
                &manifest,
                path,
                &manifest.delivered[path],
                current,
                &mut blocked,
            )
            .context("inspect delivered rule edit")?
            {
                drafts.push(draft);
            }
        }
        if blocked
            .values()
            .any(|(code, _)| matches!(code, Code::RuleCompareFailed | Code::RuleEncoding))
        {
            bail!("compare delivered rule text");
        }

        let mut changed = false;
        for group in group_drafts(&drafts) {
            if !needs_conflict_card(&drafts, &group) {
                record_rule_edit(&setup, &mut manifest, &drafts[group[0]])
                    .context("record tool rule edit")?;
                changed = true;
            }
        }
        if changed {
            save_manifest(&data_root, &manifest).context("save scope reviews")?;
        }
        deliver(&setup, &root, &mut manifest)?;
        Ok(true)
    }

    fn read_rule(&mut self, root: &FileRoot, path: &Path) -> Result<Option<&WatchedRule>> {
        let stamp = || {
            root.file_stamp(path)
                .context("check delivered rule metadata")
        };
        let Some(current_stamp) = stamp()? else {
            self.rules.remove(path);
            return Ok(None);
        };
        if self
            .rules
            .get(path)
            .is_none_or(|rule| rule.stamp != current_stamp)
        {
            #[cfg(test)]
            {
                self.reads += 1;
            }
            let content = root.read(path, false).context("read delivered rule")?;
            ensure!(
                stamp()? == Some(current_stamp),
                "delivered rule changed during read"
            );
            if snapshot_has_credentials(&content) {
                // The delivery check records the location. Do not hash or
                // cache this text as an observed rules edit.
                self.rules.remove(path);
                return Ok(None);
            }
            let Snapshot::File { bytes, mode } = &content else {
                bail!("delivered rule was replaced during read");
            };
            self.rules.insert(
                path.to_owned(),
                WatchedRule {
                    stamp: current_stamp,
                    hash: BlobHash::of(bytes),
                    mode: *mode,
                    content,
                },
            );
        }
        Ok(Some(&self.rules[path]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rulesync_routes::tests::{
        fixture_rule_renderer, fixture_skill_renderer, Fixture, CLAUDE, CODEX, SHARED_RULES,
    };
    use crate::rulesync_routes::{
        discover_adoption, Manifest, PersonalMaster, PullbackAction, PullbackDecision,
        PullbackKind, MANIFEST_SAVES,
    };
    use std::{collections::BTreeMap, fs, path::PathBuf, time::SystemTime};

    fn round(watch: &mut RulesWatch, f: &Fixture) -> Result<bool> {
        watch.round(
            true,
            &f.setup.data,
            || Ok(f.setup.home.clone()),
            |setup, root, manifest| {
                setup.watch_delivery(
                    root,
                    manifest,
                    &crate::skill_grow::tfl(&[]),
                    fixture_rule_renderer,
                    fixture_skill_renderer,
                )
            },
        )
    }

    fn edit(f: &Fixture) {
        f.write(
            CODEX,
            &f.text(CODEX).replace("Second rule.", "Edited in Codex."),
        );
    }

    fn files(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
        fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let metadata = fs::symlink_metadata(&path).unwrap();
                if metadata.is_dir() {
                    walk(root, &path, files);
                } else {
                    assert!(metadata.is_file());
                    files.insert(
                        path.strip_prefix(root).unwrap().into(),
                        (fs::read(&path).unwrap(), metadata.modified().unwrap()),
                    );
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(root, root, &mut files);
        files
    }

    /// Nobody opens a page or runs a sync: the round finds the edit and the
    /// send that follows it in `check` gives it to the other tools.
    #[test]
    fn ux_skill_45_the_background_check_sends_a_plain_skill_edit_on() {
        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\nReview the changes.\n";
        for tool in [".claude", ".codex"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        let mut watch = RulesWatch::default();
        let mut check = || {
            assert!(round(&mut watch, &f).unwrap());
            send_settled_edits(
                &f.setup,
                &crate::skill_grow::tfl(&[]),
                fixture_skill_renderer,
            )
        };
        assert!(!check());

        let second = first.replace("Review ", "Compare ");
        f.write(&skill(".claude"), &second);
        // It may still be being edited.
        assert!(!check());
        assert_eq!(f.text(&skill(".codex")), first);
        let leave_alone = || {
            fs::File::options()
                .write(true)
                .open(f.setup.home.join(skill(".claude")))
                .unwrap()
                .set_modified(SystemTime::now() - SETTLED)
                .unwrap();
        };
        leave_alone();
        assert!(check());
        assert_eq!(f.text(&skill(".codex")), second);
        assert!(!check());

        // One that adds a command the tool runs stays a question.
        f.write(&skill(".claude"), &format!("{second}Now: !`date`\n"));
        leave_alone();
        assert!(!check());
        assert_eq!(f.text(&skill(".codex")), second);
    }

    fn accept_rule(f: &Fixture) {
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.shared.push_str("\nAccepted in Wenlan.\n");
        f.setup.save(&manifest).unwrap();
    }

    fn assert_delivered(f: &Fixture) {
        for path in [CLAUDE, CODEX] {
            assert!(
                f.text(path).contains("Accepted in Wenlan."),
                "round did not deliver to {path}"
            );
        }
    }

    #[test]
    fn rulesync_watch_follows_a_tagged_overlay_edit_without_opening_a_card() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(
            CODEX,
            &f.text(CODEX)
                .replace("Codex only.", "Updated Codex overlay."),
        );
        let mut watch = RulesWatch::default();
        round(&mut watch, &f).unwrap();
        round(&mut watch, &f).unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(f.setup.status().unwrap().proposals.is_empty());
        assert_eq!(
            manifest.master.overlays["codexcli"],
            "Updated Codex overlay.\n"
        );
        assert_eq!(manifest.personal_rule_history.len(), 2);
        assert!(!f.text(CLAUDE).contains("Updated Codex overlay."));
    }

    /// Moving lines in one tool's file, its own or shared ones, holds only
    /// that file, as the person saved it. The watcher and a sync still take the
    /// other tools' edits with no question, also a second edit of a line whose
    /// first one is not delivered yet.
    #[test]
    fn rulesync_moved_lines_in_one_tool_do_not_stop_the_others() {
        let own = "Codex one.\nCodex two.\nCodex three.\nCodex four.\n";
        for (one, other) in [
            ("Codex two.", "Codex three."),
            ("One rule.", "Second rule."),
        ] {
            let f = Fixture::new();
            for path in [SHARED_RULES, CODEX] {
                let text = f.text(path).replace("Codex only.\n", own);
                f.write(
                    path,
                    &text.replace("One rule.", "One rule.\nRule b.\nRule c."),
                );
            }
            f.adopt_from_plan();
            let text = f.text(CODEX);
            let moved = text
                .replace(one, "(moving)")
                .replace(other, one)
                .replace("(moving)", other);
            assert_ne!(moved, text);
            f.write(CODEX, &moved);

            for (step, old, new) in [
                ("watch", "Claude only.", "Claude watched."),
                ("sync", "Claude watched.", "Claude synced."),
            ] {
                f.write(CLAUDE, &f.text(CLAUDE).replace(old, new));
                if step == "watch" {
                    round(&mut RulesWatch::default(), &f).unwrap();
                } else {
                    let result = f.sync_with("");
                    assert!(result.proposals.is_empty(), "{result:?}");
                    assert_eq!(result.blocked.len(), 1, "{result:?}");
                    assert_eq!(result.blocked_codes[0].code, Code::RuleEditHeld);
                }
                let overlays = f.setup.load().unwrap().unwrap().master.overlays;
                assert_eq!(overlays["claudecode"], format!("{new}\n"));
                assert!(f.text(CLAUDE).ends_with(&format!("{new}\n")));
                assert_eq!(f.text(CODEX), moved);
            }

            // The advice works: undoing the move lets the file sync again.
            f.write(CODEX, &text);
            let result = f.sync_with("");
            assert!(result.blocked.is_empty(), "{result:?}");

            // A new line after an undelivered edit is still asked about.
            f.write(CODEX, &moved);
            let edited = f.text(CLAUDE).replace("Claude synced.", "Claude last.");
            f.write(CLAUDE, &edited);
            round(&mut RulesWatch::default(), &f).unwrap();
            f.write(CLAUDE, &format!("{edited}- For every tool.\n"));
            let result = f.sync_with("");
            assert_eq!(result.proposals.len(), 1, "{result:?}");
            let overlays = f.setup.load().unwrap().unwrap().master.overlays;
            assert_eq!(overlays["claudecode"], "Claude last.\n");
        }
    }

    #[test]
    fn rulesync_watch_delivery_positive() {
        let f = Fixture::new();
        f.adopt_from_plan();
        accept_rule(&f);
        round(&mut RulesWatch::default(), &f).unwrap();
        assert_delivered(&f);
    }

    #[test]
    fn ux_skill_24_sync_and_watch_ignore_changes_to_the_imported_rules_file() {
        let f = Fixture::new();
        let adapter = ".agents/adapters/claude/CLAUDE.md";
        fs::create_dir_all(f.setup.home.join(adapter).parent().unwrap()).unwrap();
        f.write(adapter, "@~/.agents/AGENTS.md\nClaude adapter rule.\n");
        f.write(
            CLAUDE,
            "@~/.agents/adapters/claude/CLAUDE.md\nClaude only.\n",
        );
        let shared = f.text(SHARED_RULES);
        f.write(CODEX, &format!("<!-- Generated by ~/.agents/scripts/sync-codex-agents.sh. Rerun. -->\n{shared}Codex only.\n"));
        f.adopt_from_plan();

        let claude = format!("{shared}Claude adapter rule.\nClaude only.\n");
        let codex = f.text(CODEX);
        assert_eq!(f.text(CLAUDE), claude);
        assert!(codex.starts_with("<!-- Managed by Wenlan."));
        assert!(codex.ends_with(&format!("{shared}Codex only.\n")));

        f.write(SHARED_RULES, "Changed outside Wenlan.\n");
        let sync = f.sync_with("");
        assert!(
            sync.written.is_empty() && sync.blocked.is_empty(),
            "{sync:?}"
        );
        assert!(round(&mut RulesWatch::default(), &f).unwrap());
        assert_eq!(f.setup.load().unwrap().unwrap().master.shared, shared);
        assert_eq!(f.text(CLAUDE), claude);
        assert_eq!(f.text(CODEX), codex);
        assert_eq!(f.text(SHARED_RULES), "Changed outside Wenlan.\n");

        let source = f.setup.home.join(SHARED_RULES);
        fs::remove_file(&source).unwrap();
        fs::create_dir(&source).unwrap();
        accept_rule(&f);
        assert!(round(&mut RulesWatch::default(), &f).unwrap());
        assert_delivered(&f);
        assert!(source.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_adopt_and_watch_allow_a_symlink_above_the_data_root() {
        use std::os::unix::fs::symlink;

        let mut f = Fixture::new();
        let scratch = f.setup.data.parent().unwrap();
        let real = scratch.join("real");
        let link = scratch.join("link");
        fs::create_dir(&real).unwrap();
        symlink(&real, &link).unwrap();
        let data_root = link.join("data");
        fs::rename(&f.setup.data, &data_root).unwrap();
        f.setup.data = data_root.join("rulesync");
        fs::create_dir_all(f.setup.data.join(".rulesync")).unwrap();

        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .expect("adopt preview through a symlinked data parent");
        assert!(!plan.files.is_empty());
        let adopted = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .expect("adopt through a symlinked data parent");
        assert!(adopted.blocked.is_empty(), "{adopted:?}");
        accept_rule(&f);
        round(&mut RulesWatch::default(), &f).unwrap();
        assert_delivered(&f);
    }

    #[test]
    fn rulesync_watch_delivery_open_card() {
        let f = Fixture::new();
        f.adopt_from_plan();
        edit(&f);
        let mut watch = RulesWatch::default();
        round(&mut watch, &f).unwrap();
        assert_eq!(f.setup.status().unwrap().proposals.len(), 1);
        accept_rule(&f);
        let before = files(&f.setup.home);
        round(&mut watch, &f).unwrap();
        assert_eq!(
            files(&f.setup.home),
            before,
            "open card allowed a tool write"
        );
    }

    #[test]
    fn rulesync_watch_delivery_stops_for_staged_writes() {
        let f = Fixture::new();
        f.adopt_from_plan();
        accept_rule(&f);
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.stages.insert(
            CODEX.into(),
            super::super::PendingStage {
                id: "interrupted-stage".into(),
                displaced: None,
            },
        );
        f.setup.save(&manifest).unwrap();
        let before = files(&f.setup.home);
        round(&mut RulesWatch::default(), &f).unwrap();
        assert_eq!(files(&f.setup.home), before);
    }

    #[test]
    fn rulesync_watch_leaves_a_new_one_tool_skill_alone_and_asks_nothing() {
        let f = Fixture::new();
        f.adopt_from_plan();
        accept_rule(&f);
        let skill = ".claude/skills/fresh/SKILL.md";
        fs::create_dir_all(f.setup.home.join(skill).parent().unwrap()).unwrap();
        f.write(
            skill,
            "---\nname: fresh\ndescription: Review a new skill\n---\nSkill body.\n",
        );
        let before = f.text(skill);
        round(&mut RulesWatch::default(), &f).unwrap();
        // The skill is left as written, and it does not hold up the rule
        // that was waiting to be delivered.
        assert_eq!(f.text(skill), before);
        assert!(f.text(CLAUDE).contains("Accepted in Wenlan."));
        assert!(!f.setup.home.join(".agents/skills/fresh").exists());
        let proposals =
            super::super::rulesync_registry::pending_skill_reviews(&f.setup, &Default::default())
                .unwrap();
        assert!(proposals.is_empty(), "{proposals:?}");
    }

    /// A page save whose delivery was skipped (the rules were busy, or the
    /// renderer too slow) leaves its lines for the next watch round, which
    /// delivers the library's lines as they are then.
    #[test]
    fn rulesync_watch_delivers_page_lines_a_skipped_save_left() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let line = "A rule saved on a page while the rules were busy.".to_owned();
        assert!(!f.text(CLAUDE).contains(&line));
        let generated = crate::skill_grow::tfl(std::slice::from_ref(&line));
        let mut watch = RulesWatch::default();
        watch
            .round(
                true,
                &f.setup.data,
                || Ok(f.setup.home.clone()),
                |setup, root, manifest| {
                    setup.watch_delivery(
                        root,
                        manifest,
                        &generated,
                        fixture_rule_renderer,
                        fixture_skill_renderer,
                    )
                },
            )
            .unwrap();
        for path in [CLAUDE, CODEX] {
            assert!(
                f.text(path).contains(&line),
                "round did not deliver to {path}"
            );
        }
    }

    #[test]
    fn rulesync_watch_delivery_busy_lock() {
        let f = Fixture::new();
        f.adopt_from_plan();
        accept_rule(&f);
        let before = files(&f.setup.home);
        let lock = f.setup.lock().unwrap();
        let mut watch = RulesWatch::default();
        round(&mut watch, &f).unwrap();
        assert_eq!(
            files(&f.setup.home),
            before,
            "busy lock allowed a tool write"
        );
        drop(lock);
    }

    #[test]
    fn rulesync_watch_delivery_receipt_mismatch() {
        let f = Fixture::new();
        f.adopt_from_plan();
        accept_rule(&f);
        edit(&f);
        let before = files(&f.setup.home);
        round(&mut RulesWatch::default(), &f).unwrap();
        assert_eq!(
            files(&f.setup.home),
            before,
            "receipt mismatch allowed a tool write"
        );
        assert_eq!(f.setup.status().unwrap().proposals.len(), 1);
    }

    #[test]
    fn ux_skill_24_rulesync_watch_records_scope_without_home_writes() {
        let f = Fixture::new();
        f.adopt_from_plan();
        edit(&f);
        let before = files(&f.setup.home);
        assert!(f.setup.status().unwrap().proposals.is_empty());

        round(&mut RulesWatch::default(), &f).unwrap();

        let [card] = f
            .setup
            .status()
            .unwrap()
            .proposals
            .try_into()
            .unwrap_or_else(|cards: Vec<_>| panic!("expected one scope card, got {cards:?}"));
        assert_eq!(card.kind, PullbackKind::Scope);
        assert_eq!(card.files, [CODEX]);
        assert!(card.diff.contains("+Edited in Codex."));
        assert_eq!(files(&f.setup.home), before);
    }

    /// Bring in that committed reports success even when the sync after it
    /// fails; the sync problem is a note the person sees.
    #[test]
    fn adopt_reports_success_when_the_sync_after_it_fails() {
        let f = Fixture::new();
        let report = f
            .setup
            .adopt_then_sync(
                true,
                || Ok(f.adopt_from_plan()),
                || Err(anyhow::anyhow!("the tool folder is busy")),
            )
            .expect("Bring in committed");
        assert!(f.setup.load().unwrap().unwrap().adopted);
        assert_eq!(
            report.blocked_codes,
            vec![wenlan_types::rulesync::RulesSetupNotice::from(
                wenlan_types::rulesync::RulesSetupCode::AdoptedSyncPending
            )],
            "{report:?}"
        );
        assert!(report.blocked[0].contains("brought in"), "{report:?}");
    }

    #[test]
    fn rulesync_scope_dismiss_matches_tool_only_through_watch_delivery() {
        let resolve = |action| {
            let f = Fixture::new();
            f.adopt_from_plan();
            let mut watch = RulesWatch::default();
            edit(&f);
            round(&mut watch, &f).unwrap();
            let [card] = f.setup.status().unwrap().proposals.try_into().unwrap();
            assert_eq!(card.kind, PullbackKind::Scope);
            let decision = PullbackDecision {
                id: card.id,
                action,
                file: None,
            };
            let preview = f.setup.preview_review(&decision).unwrap();
            let report = f
                .setup
                .review_using(&decision, |root, manifest| f.sync_review(root, manifest))
                .unwrap();
            let manifest = f.setup.load().unwrap().unwrap();
            // The edit changed a shared line, so Codex keeps its own version
            // and Wenlan stops updating its file.
            assert!(manifest.master.overrides.is_empty());
            assert!(manifest.master.kept_own_rule_files.contains("codexcli"));
            assert!(!manifest.delivered.contains_key(Path::new(CODEX)));
            assert!(manifest.scope_reviews.is_empty());
            assert!(manifest.scope_review_heads.is_empty());

            let kept = f.text(CODEX);
            let mut manifest = manifest;
            manifest.master.shared = manifest
                .master
                .shared
                .replace("One rule.", "Accepted in Wenlan.");
            f.setup.save(&manifest).unwrap();
            round(&mut watch, &f).unwrap();
            assert_eq!(f.text(CODEX), kept);
            assert!(f.text(CLAUDE).contains("Accepted in Wenlan."));
            assert!(f.setup.status().unwrap().proposals.is_empty());
            (report, preview, kept)
        };

        assert_eq!(
            resolve(PullbackAction::Dismiss),
            resolve(PullbackAction::ToolOnly)
        );
    }

    #[test]
    fn rulesync_watch_unchanged_round_does_not_save_or_duplicate() {
        let f = Fixture::new();
        f.adopt_from_plan();
        edit(&f);
        let mut watch = RulesWatch::default();
        let saves = MANIFEST_SAVES.get();
        round(&mut watch, &f).unwrap();
        assert_eq!(
            MANIFEST_SAVES.get(),
            saves + 1,
            "the first round records the card"
        );
        let manifest = f.setup.data.join("personal.json");
        let before = (
            fs::read(&manifest).unwrap(),
            fs::metadata(&manifest).unwrap().modified().unwrap(),
        );

        round(&mut watch, &f).unwrap();
        // A cold cache must also recognize the edit from the persisted receipt.
        round(&mut RulesWatch::default(), &f).unwrap();

        assert_eq!(MANIFEST_SAVES.get(), saves + 1);
        assert_eq!(f.setup.status().unwrap().proposals.len(), 1);
        assert_eq!(
            (
                fs::read(&manifest).unwrap(),
                fs::metadata(&manifest).unwrap().modified().unwrap()
            ),
            before
        );
    }

    #[test]
    fn rulesync_watch_skips_disabled_and_unadopted_before_resolving_home() {
        let f = Fixture::new();
        let mut watch = RulesWatch::default();
        let before = files(&f.setup.home);
        watch
            .round(
                true,
                &f.setup.data,
                || panic!("absent setup resolved home"),
                |_, _, _| unreachable!(),
            )
            .unwrap();
        {
            let _lock = f.setup.lock().unwrap();
            let master = PersonalMaster::new(&discover_adoption(&f.setup.home).unwrap());
            f.setup
                .save(&Manifest::new(master, BTreeMap::new()))
                .unwrap();
        }
        let before_data = files(&f.setup.data);
        watch
            .round(
                true,
                &f.setup.data,
                || panic!("unadopted setup resolved home"),
                |_, _, _| unreachable!(),
            )
            .unwrap();
        assert_eq!(files(&f.setup.data), before_data);
        assert_eq!(files(&f.setup.home), before);
        assert_eq!(watch.reads, 0);

        let f = Fixture::new();
        f.adopt_from_plan();
        edit(&f);
        let before_data = files(&f.setup.data);
        watch
            .round(
                false,
                &f.setup.data,
                || panic!("disabled setup resolved home"),
                |_, _, _| unreachable!(),
            )
            .unwrap();
        assert_eq!(watch.reads, 0);
        assert_eq!(files(&f.setup.data), before_data);
        round(&mut watch, &f).unwrap();
        assert_eq!(
            f.setup.status().unwrap().proposals.len(),
            1,
            "the same edit is noticed only when enabled and adopted"
        );
    }

    #[test]
    fn rulesync_watch_unchanged_mtime_and_size_skip_content_reads() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let mut watch = RulesWatch::default();
        round(&mut watch, &f).unwrap();
        let reads = watch.reads;
        assert_eq!(reads, 2, "the cold round reads both delivered rules once");
        round(&mut watch, &f).unwrap();
        assert_eq!(watch.reads, reads);

        edit(&f);
        round(&mut watch, &f).unwrap();
        assert_eq!(watch.reads, reads + 1);
    }

    #[test]
    fn rulesync_watch_skips_held_setup_lock_without_waiting() {
        let f = Fixture::new();
        f.adopt_from_plan();
        edit(&f);
        let lock = f.setup.lock().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut watch = RulesWatch::default();
                watch
                    .round(
                        true,
                        &f.setup.data,
                        || panic!("a busy round resolved home"),
                        |_, _, _| unreachable!(),
                    )
                    .unwrap();
                sender.send(watch).unwrap();
            });
            let skipped = receiver.recv_timeout(std::time::Duration::from_secs(2));
            // Release even if a regression blocks the worker, so the test can fail.
            drop(lock);
            let mut watch = skipped.expect("the round waited for the setup lock");
            assert_eq!(watch.reads, 0);
            assert!(f.setup.status().unwrap().proposals.is_empty());
            round(&mut watch, &f).unwrap();
            assert_eq!(
                f.setup.status().unwrap().proposals.len(),
                1,
                "the unlocked round records the waiting edit"
            );
        });
    }

    #[test]
    fn rulesync_watch_failed_round_preserves_cards_and_retries() {
        let f = Fixture::new();
        f.adopt_from_plan();
        edit(&f);
        let mut watch = RulesWatch::default();
        round(&mut watch, &f).unwrap();
        let pending = f.setup.status().unwrap().proposals;
        let [existing] = pending.as_slice() else {
            panic!("the first round should record a card");
        };
        f.write(
            CLAUDE,
            &f.text(CLAUDE).replace("One rule.", "Edited in Claude."),
        );
        // A non-regular replacement cannot be inspected as a delivered rule.
        let claude = f.setup.home.join(CLAUDE);
        let original = f.text(CLAUDE);
        fs::remove_file(&claude).unwrap();
        fs::create_dir(&claude).unwrap();
        let before_data = files(&f.setup.data);
        assert!(round(&mut watch, &f).is_err());
        assert_eq!(files(&f.setup.data), before_data);
        assert_eq!(f.setup.status().unwrap().proposals[0].id, existing.id);

        fs::remove_dir(&claude).unwrap();
        f.write(CLAUDE, &original);
        round(&mut watch, &f).unwrap();
        let proposals = f.setup.status().unwrap().proposals;
        assert_eq!(proposals.len(), 2);
        assert!(proposals.iter().any(|card| card.id == existing.id));
    }

    #[test]
    fn rulesync_watch_newer_edit_preserves_existing_card_and_requires_current_id() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let mut watch = RulesWatch::default();
        edit(&f);
        round(&mut watch, &f).unwrap();
        let first = f.setup.status().unwrap().proposals.remove(0);
        let saved = f.setup.load().unwrap().unwrap();
        let first_record = serde_json::to_value(&saved.scope_reviews[&first.id]).unwrap();

        f.write(
            CODEX,
            &f.text(CODEX)
                .replace("Edited in Codex.", "Edited a second time."),
        );
        round(&mut watch, &f).unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.scope_reviews.len(), 2);
        assert_eq!(
            serde_json::to_value(&manifest.scope_reviews[&first.id]).unwrap(),
            first_record
        );
        let [current] = f
            .setup
            .status()
            .unwrap()
            .proposals
            .try_into()
            .unwrap_or_else(|cards: Vec<_>| {
                panic!("expected one current scope card, got {cards:?}")
            });
        assert!(current.diff.contains("+Edited a second time."));
        let mut decision = PullbackDecision {
            id: first.id,
            action: PullbackAction::ToolOnly,
            file: None,
        };
        assert!(f.setup.preview_review(&decision).is_err());
        assert!(f
            .setup
            .review_using(&decision, |_, _| panic!("stale review applied"))
            .is_err());

        decision.id = current.id;
        f.setup
            .review_using(&decision, |root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert!(f.setup.load().unwrap().unwrap().scope_reviews.is_empty());
    }

    #[test]
    fn rulesync_watch_old_words_put_back_by_hand_end_the_question() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let before = f.text(CODEX);
        let mut watch = RulesWatch::default();
        edit(&f);
        round(&mut watch, &f).unwrap();
        assert_eq!(f.setup.status().unwrap().proposals.len(), 1);
        f.write(CODEX, &before);
        round(&mut watch, &f).unwrap();
        assert!(f.setup.status().unwrap().proposals.is_empty());
        assert_eq!(f.text(CODEX), before);
    }

    #[test]
    fn rulesync_watch_leaves_competing_edits_for_live_status() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CODEX, &f.text(CODEX).replace("One rule.", "Codex wording."));
        f.write(
            CLAUDE,
            &f.text(CLAUDE).replace("One rule.", "Claude wording."),
        );
        let before = files(&f.setup.home);
        let proposals = f.setup.status().unwrap().proposals;
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].reason_code, Some(Code::CompetingRules));
        let saves = MANIFEST_SAVES.get();

        round(&mut RulesWatch::default(), &f).unwrap();

        assert_eq!(f.setup.status().unwrap().proposals, proposals);
        assert_eq!(MANIFEST_SAVES.get(), saves);
        assert_eq!(files(&f.setup.home), before);
    }
}
