// SPDX-License-Identifier: Apache-2.0
//! Human-facing setup/status commands for the Wenlan runtime.

use clap::{Subcommand, ValueEnum};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use wenlan_core::{config, on_device_models};

use crate::client::{origin_host_from_env, run_http_client, WenlanClient};

#[path = "secret_input.rs"]
mod secret_input;

#[derive(Clone, Debug)]
pub struct SetupArgs {
    pub basic: bool,
    pub model: Option<String>,
    pub anthropic_api_key_env: Option<String>,
    pub yes: bool,
    pub details: bool,
    pub keep_rule: Vec<usize>,
    /// A named agent or session must never make the person's share decision.
    pub person: bool,
    /// Write the settings and stop: no AI tool is connected, nothing is asked.
    pub config_only: bool,
    /// Skip the settings and do only what follows them (see [`finish`]).
    pub finish: bool,
    pub quiet: bool,
    /// Caller identity, so nested tool connections respect AI-session rules.
    pub agent_name: Option<String>,
    pub explicit_session: Option<String>,
    pub format: crate::output::ResolvedFormat,
}

#[derive(Subcommand)]
pub enum ModelCommand {
    /// List local models Wenlan can download and run.
    List,
    /// Show selected/downloaded local model state.
    Status,
    /// Download and select a local model.
    Install {
        /// Model id, for example qwen3.5-4b.
        model_id: Option<String>,
        /// Skip confirmation before downloading.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Stop using the selected local model; its downloaded files stay.
    Clear,
    /// Set the cross-encoder reranker mode (off/lite/full).
    #[command(hide = true)]
    Reranker {
        /// Mode to persist; the daemon reads it at startup.
        mode: RerankerModeArg,
    },
}

#[derive(Subcommand)]
pub enum KeyCommand {
    /// Show API key status.
    Status,
    /// Store an API key.
    Set {
        /// Provider to configure.
        provider: KeyProvider,
        /// Read the key from this environment variable instead of prompting.
        #[arg(long = "env", value_name = "ENV_VAR")]
        env_var: Option<String>,
    },
    /// Clear a stored API key.
    Clear {
        /// Provider to clear.
        provider: KeyProvider,
    },
}

#[derive(Subcommand)]
pub enum EnrichmentCommand {
    /// Show the effective source and ready/paused/off state for each job group.
    Status,
    /// Confirm exact sources and enable model-backed background work.
    Configure {
        /// Source for background organization.
        #[arg(long, value_enum)]
        everyday: EnrichmentSource,
        /// Source for page synthesis.
        #[arg(long, value_enum)]
        synthesis: EnrichmentSource,
        /// Confirm the mapping supplied on this command line.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Turn off all model-backed background work without removing providers.
    Disable,
    /// Whether your Claude Code and Codex conversations keep your pages up to date while automatic Steep does not.
    InChat {
        #[arg(value_enum)]
        state: OnOff,
    },
    /// Steep once now: organize what came in, write new pages from it, and add recaps.
    Run,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum EnrichmentSource {
    Anthropic,
    External,
    OnDevice,
}

impl EnrichmentSource {
    fn as_pin(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::External => "external",
            Self::OnDevice => "on_device",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::External => "configured external provider",
            Self::OnDevice => "on-device model",
        }
    }
}

#[derive(Clone, Debug, ValueEnum)]
pub enum KeyProvider {
    Anthropic,
}

/// Cross-encoder reranker mode, persisted to config and read by the daemon at
/// startup. Mirrors the core `RerankerMode` (off/lite/full).
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RerankerModeArg {
    /// No cross-encoder on any path (default).
    Off,
    /// Turbo CE (jina-turbo, ~146MB) on quick + context + explicit deep rerank.
    Lite,
    /// Turbo on the light paths; heavy bge-base (~1.1GB) on the deep rerank.
    Full,
}

impl RerankerModeArg {
    fn as_str(self) -> &'static str {
        match self {
            RerankerModeArg::Off => "off",
            RerankerModeArg::Lite => "lite",
            RerankerModeArg::Full => "full",
        }
    }
}

pub async fn run_setup(client: &WenlanClient, args: SetupArgs) -> anyhow::Result<()> {
    // An upgrade from 0.23.x: its login item for the menu bar icon is not
    // needed now that the daemon runs the icon. Removing it also asks the
    // helper it started to quit.
    super::icon::clear_leftover_icon(&wenlan_core::config::data_root(), true);
    if args.finish {
        // Connecting the tools matters more than this note, so a refusal or an
        // unreadable config leaves the note out and goes on.
        if ensure_daemon_does_not_refuse().await.is_ok() {
            if let Err(error) = mark_setup_completed() {
                eprintln!("wenlan: could not record that setup is done: {error}");
            }
        }
        return finish(client, &args).await;
    }
    if let Some(note) = super::home_bin::refresh_for_setup() {
        println!("{note}");
    }
    // The installer runs the settings on their own and quietly; what it uses is
    // said once, at the end of whichever run the person sees.
    let settings_only = args.config_only && !args.quiet;
    if let Some(model_id) = args.model.as_deref() {
        let installed = install_model(model_id, args.yes).await?;
        mark_setup_completed()?;
        if installed {
            print_enrichment_opt_in("on-device");
        }
    } else if let Some(env_name) = args.anthropic_api_key_env.as_deref() {
        let key = std::env::var(env_name)
            .map_err(|_| anyhow::anyhow!("environment variable {} is not set", env_name))?;
        set_anthropic_key(key).await?;
        mark_setup_completed()?;
        print_enrichment_opt_in("Anthropic");
    } else {
        // `--basic` says the same as nothing: a model or a key is asked for by
        // its own flag, never by a menu (UX-CLI-6).
        // In a terminal the questions come first, so this line would only be in
        // the way.
        let asks = !args.config_only && io::stdin().is_terminal() && io::stdout().is_terminal();
        configure_basic_memory(args.quiet || asks).await?;
    }
    if !args.config_only {
        finish(client, &args).await?;
    } else if settings_only {
        print_kept_settings();
    }
    Ok(())
}

/// What follows the settings, so that one `wenlan setup` leaves nothing to do
/// by hand but restarting the AI tools: the questions first (one folder, and
/// Codex's hooks), then the work, then what the person got. The installer
/// (`npx wenlan setup`) runs this as its own step, after Wenlan has started,
/// because bringing a folder in needs it running. Wenlan is started here when it is
/// not, and restarted when it still runs the version from before an update.
async fn finish(client: &WenlanClient, args: &SetupArgs) -> anyhow::Result<()> {
    use super::service::AfterSetup;
    use super::setup_report::ToolContents;
    match super::service::ready_after_setup(client.base_url()).await {
        AfterSetup::Running | AfterSetup::Started | AfterSetup::NotRunning(None) => {}
        AfterSetup::Updated => println!("Updated: Wenlan now runs {}.", env!("CARGO_PKG_VERSION")),
        AfterSetup::StillOlder(version) => println!(
            "Wenlan still runs {version}, not {}. `wenlan doctor` shows where it comes from.",
            env!("CARGO_PKG_VERSION")
        ),
        AfterSetup::NotRunning(Some(why)) => println!("{why}"),
    }
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let running = client.health().await.is_ok();
    // Setup is also how Wenlan is updated: whoever connected a folder is not
    // asked for one again.
    let has_folder = running && client.list_sources().await.is_ok_and(|all| !all.is_empty());
    let folder = if running && !has_folder && terminal {
        ask_folder()?
    } else {
        None
    };

    let home = wenlan_core::rulesync_personal::system_home().ok();
    let before = home.as_deref().map(ToolContents::read);
    let tools = super::init::connect_tools(
        client,
        super::init::Connect::All,
        args.quiet,
        args.agent_name.as_deref(),
        args.explicit_session.as_deref(),
    )
    .await?;
    let hooks = if tools.has_codex() {
        offer_codex_hooks(args.yes, args.details, terminal).unwrap_or_else(|error| {
            println!("Codex hooks were left as they are: {error:#}");
            CodexHooks::Unchanged
        })
    } else {
        CodexHooks::Unchanged
    };
    let (mut adoption, mut share, mut shares) = Default::default();
    if running {
        adoption = super::rulesync::adopt_during_setup(args.format).await;
        shares = should_offer_setup_share(
            adoption.adopted,
            args.person,
            io::stdin().is_terminal(),
            io::stdout().is_terminal(),
        );
        if shares {
            share = super::rulesync::share_during_setup(args.details, &args.keep_rule).await;
        }
    }

    if terminal {
        println!();
    }
    tools.print();
    let mut got = String::new();
    let mut gained_skills = false;
    let mut pointed = false;
    if let (Some(home), Some(before)) = (home.as_deref(), &before) {
        let now = ToolContents::read(home);
        gained_skills = before.gained_skills(&now);
        let received = before.received(&now, &share.tools);
        for line in &received {
            got.push_str(line);
            got.push('\n');
        }
        let kept: Vec<_> = [(adoption.rules, "rule"), (adoption.skills, "skill")]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, word)| super::rulesync::plural(count, word))
            .collect();
        if received.is_empty() && !kept.is_empty() {
            got.push_str(&format!(
                "Wenlan keeps your {}. An AI tool you add later gets them.\n",
                super::setup_report::listed(&kept)
            ));
        }
        if let Some(line) = before.pointer_line(&now) {
            got.push_str(line);
            got.push('\n');
            pointed = true;
        }
    }
    if adoption.left_alone > 0 {
        let one = adoption.left_alone == 1;
        got.push_str(&format!(
            "{} {} left as {}.\n",
            super::rulesync::plural(adoption.left_alone, "item"),
            if one { "was" } else { "were" },
            if one { "it was" } else { "they were" }
        ));
    }
    got.push_str(share.notes.trim_start());
    // A run by an AI tool or a script brings skills in; whether they are copied
    // too is up to the daemon.
    if !shares && !gained_skills && adoption.skills > 0 && tools.connect_names().len() > 1 {
        got.push_str(&format!(
            "`wenlan rules share` gives your {} to your other tools.\n",
            super::rulesync::plural(adoption.skills, "skill")
        ));
    }
    if let Some(line) = undo_line(adoption.changed || share.changed, pointed) {
        got.push_str(line);
    }
    print!("{}", super::rulesync::wrap_setup_text(&got).unwrap_or(got));
    print_kept_settings();
    if let Some(folder) = folder {
        if let Err(error) = super::ingest::bring_in_during_setup(client, folder).await {
            eprintln!(
                "wenlan: the folder was not brought in: {}",
                crate::client::recovery::display_error(&error)
            );
        }
    } else if !has_folder && !terminal {
        println!("`wenlan sources add <folder>` brings a folder of notes or docs in.");
    }
    if let Some(line) = last_step(&tools.new_labels(), hooks) {
        if terminal {
            println!();
        }
        println!("{line}");
    }
    println!("See it: wenlan open");
    Ok(())
}

/// How to undo what setup wrote in the tools' rule files, also when that is
/// only Wenlan's own line (`pointed`).
fn undo_line(shared: bool, pointed: bool) -> Option<&'static str> {
    match (shared, pointed) {
        (true, _) => Some("Undo the sharing: wenlan rules restore\n"),
        (false, true) => Some("Undo it: wenlan rules restore\n"),
        (false, false) => None,
    }
}

/// The one thing left by hand.
fn last_step(new: &[&str], hooks: CodexHooks) -> Option<String> {
    let restart = match new {
        [] => None,
        // By name: tools connected earlier may stand in the list above too.
        new => Some(format!(
            "Restart {} to finish.",
            super::setup_report::listed(new)
        )),
    };
    let hooks = match hooks {
        CodexHooks::Added => Some("In Codex, type /hooks once and trust Wenlan."),
        CodexHooks::Declined => {
            Some("Codex is missing Wenlan's hooks. `wenlan setup --finish --yes` adds them.")
        }
        CodexHooks::Outdated => {
            Some("Codex has old Wenlan hooks. `wenlan setup --finish --yes` updates them.")
        }
        CodexHooks::Unchanged => None,
    };
    match (restart, hooks) {
        (Some(restart), Some(hooks)) => {
            // Short lines, also on a narrow screen.
            let gap = match restart.len() + hooks.len() {
                0..80 => " ",
                _ => "\n",
            };
            Some(format!("{restart}{gap}{hooks}"))
        }
        (restart, hooks) => restart.or(hooks.map(str::to_string)),
    }
}

fn should_offer_setup_share(
    adopted: bool,
    person: bool,
    stdin_tty: bool,
    stdout_tty: bool,
) -> bool {
    adopted && person && stdin_tty && stdout_tty
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CodexHooks {
    Added,
    Declined,
    /// There, from an earlier version, and an update was declined.
    Outdated,
    /// They were there, or Codex has no settings folder.
    Unchanged,
}

fn offer_codex_hooks(yes: bool, details: bool, terminal: bool) -> anyhow::Result<CodexHooks> {
    let Some(codex_home) = super::init::codex_home(dirs::home_dir().as_deref()) else {
        return Ok(CodexHooks::Unchanged);
    };
    let plan = super::codex_hooks::plan(&codex_home)?;
    if !plan.needs_install {
        return Ok(CodexHooks::Unchanged);
    }
    if details || (terminal && !yes) {
        println!("{}", codex_hooks_summary(&plan));
    }
    if details {
        println!("Codex hook preview — exact contents:");
        print!("{}", plan.merged_json);
    }
    let question = if plan.added_events.is_empty() {
        "Update Wenlan's hooks in Codex? [Y/n]: "
    } else {
        "Add Wenlan's hooks to Codex? [Y/n]: "
    };
    let approved = yes || (terminal && enter_means_yes(&prompt_line(question)?));
    Ok(if super::codex_hooks::apply_if_approved(&plan, approved)? {
        CodexHooks::Added
    } else if plan.added_events.is_empty() {
        CodexHooks::Outdated
    } else {
        CodexHooks::Declined
    })
}

/// Enter, `y` or `yes`. A closed input is no answer, so it is a no.
fn enter_means_yes(answer: &str) -> bool {
    answer.ends_with('\n')
        && matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "" | "y" | "yes"
        )
}

fn codex_hooks_summary(plan: &super::codex_hooks::HookPlan) -> String {
    if plan.added_events.is_empty() {
        "Codex: update Wenlan's hook scripts.".to_string()
    } else {
        let count = plan.added_events.len();
        format!(
            "Codex: add {count} Wenlan hook{} ({}).",
            if count == 1 { "" } else { "s" },
            plan.added_events.join(", ")
        )
    }
}

/// One question, answered with a path or with Enter to skip.
fn ask_folder() -> anyhow::Result<Option<std::path::PathBuf>> {
    print!("Bring a folder of notes or docs in? Type its path, or press Enter to skip: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(folder_answer(&answer, dirs::home_dir().as_deref()))
}

/// The folder a typed answer names: nothing for an empty line, `~` read as the
/// home folder, and quotes a drag-and-drop adds taken off.
fn folder_answer(answer: &str, home: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let typed = answer.trim().trim_matches(|c| c == '"' || c == '\'');
    if typed.is_empty() {
        return None;
    }
    let rest = typed
        .strip_prefix("~/")
        .or_else(|| typed.strip_prefix("~\\"));
    Some(match (typed, rest, home) {
        ("~", _, Some(home)) => home.to_path_buf(),
        (_, Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(typed),
    })
}

pub async fn run_model(command: ModelCommand) -> anyhow::Result<()> {
    match command {
        ModelCommand::List => {
            print_model_list();
            Ok(())
        }
        ModelCommand::Status => {
            print_model_status();
            Ok(())
        }
        ModelCommand::Install { model_id, yes } => {
            let id = model_id.unwrap_or_else(|| on_device_models::get_default_model().id.into());
            if install_model(&id, yes).await? {
                print_enrichment_opt_in("on-device");
            }
            Ok(())
        }
        ModelCommand::Clear => clear_model().await,
        ModelCommand::Reranker { mode } => run_reranker(mode).await,
    }
}

pub async fn run_key(command: KeyCommand) -> anyhow::Result<()> {
    match command {
        KeyCommand::Status => {
            print_key_status();
            Ok(())
        }
        KeyCommand::Set {
            provider: KeyProvider::Anthropic,
            env_var,
        } => {
            let key = match env_var {
                Some(name) => std::env::var(&name)
                    .map_err(|_| anyhow::anyhow!("environment variable {} is not set", name))?,
                None => prompt_secret("Anthropic API key: ")?,
            };
            set_anthropic_key(key).await?;
            print_enrichment_opt_in("Anthropic");
            Ok(())
        }
        KeyCommand::Clear {
            provider: KeyProvider::Anthropic,
        } => clear_anthropic_key().await,
    }
}

pub async fn run_enrichment(
    client: &WenlanClient,
    command: EnrichmentCommand,
    format: crate::output::ResolvedFormat,
) -> anyhow::Result<()> {
    match command {
        EnrichmentCommand::Run => run_steep_now(client, format).await,
        EnrichmentCommand::Status => {
            print_enrichment_status().await;
            Ok(())
        }
        EnrichmentCommand::Configure {
            everyday,
            synthesis,
            yes,
        } => configure_enrichment(everyday, synthesis, yes).await,
        EnrichmentCommand::Disable => disable_enrichment().await,
        EnrichmentCommand::InChat { state } => set_pages_in_chat(state == OnOff::On).await,
    }
}

/// `wenlan steep run`: one full pass now. It does more than the background,
/// which only organizes and writes or updates pages: recaps and decision logs
/// are written only here. Page writing uses the page model from `steep configure`;
/// without one nothing is written and the person is told how to choose one.
async fn run_steep_now(
    client: &WenlanClient,
    format: crate::output::ResolvedFormat,
) -> anyhow::Result<()> {
    if matches!(format, crate::output::ResolvedFormat::Table) {
        println!("Steeping now. With an on-device model this can take several minutes.");
    }
    let report = client.run_steep().await?;
    if matches!(format, crate::output::ResolvedFormat::Json) {
        return crate::output::print_json(&report);
    }
    print!("{}", steep_run_summary(&report));
    Ok(())
}

/// What `wenlan steep run` prints for a finished pass.
pub(crate) fn steep_run_summary(report: &wenlan_types::responses::SteepResponse) -> String {
    let mut out = String::new();
    // UX-QUIET-1: a pass stopped by heat or low memory says so first, and
    // does not blame the library for the pages it did not get to.
    let stopped = report
        .phases
        .iter()
        .find(|phase| phase.name == "steep")
        .and_then(|phase| phase.error.as_deref());
    if let Some(reason) = stopped {
        out.push_str(&format!(
            "Stopped because {reason}. Run `wenlan steep run` again later.\n"
        ));
    }
    match report.distilled {
        0 if stopped.is_some() => out.push_str("No new pages yet.\n"),
        0 => {
            out.push_str("No new pages this time.\n");
            out.push_str(
                "  A page is written once at least 3 related memories are waiting and a page model is chosen (`wenlan steep status`).\n",
            );
        }
        1 => out.push_str("1 new page. See it with `wenlan pages`.\n"),
        n => out.push_str(&format!("{n} new pages. See them with `wenlan pages`.\n")),
    }
    if report.pending_remaining > 0 {
        out.push_str(&format!(
            "{} suggested changes wait for you (`wenlan curate`).\n",
            report.pending_remaining
        ));
    }
    for phase in report
        .phases
        .iter()
        .filter(|phase| phase.error.is_some() && phase.name != "steep")
    {
        out.push_str(&format!(
            "  {} did not finish: {}\n",
            phase.name,
            phase.error.as_deref().unwrap_or_default()
        ));
    }
    out
}

/// Persist the cross-encoder reranker mode to config. The daemon reads it at
/// startup via `reranker_mode_resolved` (the `WENLAN_RERANKER_MODE` env var
/// still overrides it). Model weights download lazily on first use after restart
/// — `full`'s heavy bge-base loads in the background so startup never blocks.
pub async fn run_reranker(mode: RerankerModeArg) -> anyhow::Result<()> {
    let mode_str = mode.as_str();
    let mut cfg = config::load_config();
    cfg.reranker_mode = Some(mode_str.to_string());
    config::save_config(&cfg)?;
    println!("Reranker mode set to '{mode_str}'.");
    match mode {
        RerankerModeArg::Off => println!("Cross-encoder rerank is disabled."),
        RerankerModeArg::Lite => {
            println!(
                "Turbo cross-encoder (~146MB) on quick + context paths; downloads on first query."
            );
        }
        RerankerModeArg::Full => {
            println!("Turbo (~146MB) on light paths + heavy bge-base (~1.1GB) on deep rerank.");
            println!("The deep model downloads in the background after restart.");
        }
    }
    println!("Run `wenlan restart` to apply.");
    Ok(())
}

pub async fn run_doctor(repair: bool) -> anyhow::Result<()> {
    println!("Wenlan doctor");
    println!();
    print_data_root();
    let daemon_version = print_daemon_health().await;
    super::service::print_what_is_missing().await;
    super::home_bin::print_doctor_binaries(daemon_version, repair);
    #[cfg(target_os = "macos")]
    print_daemon_log_paths();
    print_key_status();
    print_model_status();
    print_reranker_status().await;

    println!();
    print_model_provider_hint();
    print_enrichment_status().await;

    let cwd = std::env::current_dir()?;
    print_space_resolution(&cwd);

    Ok(())
}

/// The store the daemon and CLI resolve to — the same `WENLAN_DATA_DIR`-aware
/// lookup the daemon uses at startup.
fn print_data_root() {
    let root = config::data_root();
    println!("Data root: {}", root.display());
    let tmpdir = std::env::var_os("TMPDIR").map(PathBuf::from);
    if let Some(warning) = scratch_data_root_warning(&root, tmpdir.as_deref()) {
        println!("{warning}");
    }
    let pages = config::load_config().knowledge_path_or_default();
    println!("Pages folder: {}", pages.display());
    if matches!(pages.try_exists(), Ok(false)) {
        println!(
            "  Not there. A new library has none yet. If it was moved or deleted, Wenlan still has \
             your pages: put it back, or run `wenlan restart` and Wenlan writes the files again."
        );
    }
    if wenlan_core::pages_folder::refuses_new_files(&pages) {
        println!(
            "  This terminal may not write there. If Wenlan cannot either, pages are not \
             saved: give your user account write access to that folder."
        );
    }
}

/// Warns when the data root sits in a directory the OS may empty on its own.
/// A daemon pointed at scratch space comes up serving an empty store while the
/// real memories stay where they were, and nothing else says so: on 2026-08-09
/// a `WENLAN_DATA_DIR` under `/private/tmp` served 0 memories and 0 spaces
/// against a store holding about 3,000.
///
/// An empty or root `TMPDIR` is ignored — every path starts with those.
fn scratch_data_root_warning(root: &Path, tmpdir: Option<&Path>) -> Option<String> {
    let mut scratch_roots = vec![Path::new("/tmp"), Path::new("/private/tmp")];
    if let Some(tmpdir) = tmpdir.filter(|dir| dir.parent().is_some()) {
        scratch_roots.push(tmpdir);
    }
    scratch_roots
        .iter()
        .any(|scratch| root.starts_with(scratch))
        .then(|| {
            "  WARNING: that is a temporary directory. The OS can empty it at any time, so the \
             daemon can come up serving an empty store while your real memories stay where they \
             were.\n  WENLAN_DATA_DIR is what points here: clear it from your shell and from the \
             background service registration to go back to the default store."
                .to_string()
        })
}

/// Where the daemon logs when its data root is not writable (mirrors
/// `fallback_log_root` in wenlan-server).
#[cfg(target_os = "macos")]
fn fallback_log_root() -> std::path::PathBuf {
    dirs::home_dir()
        .map(|home| home.join("Library/Logs/com.wenlan.server-fallback"))
        .unwrap_or_else(|| std::env::temp_dir().join("wenlan-server-fallback"))
}

#[cfg(target_os = "macos")]
fn print_daemon_log_paths() {
    let data_root = config::data_root();
    let fallback_root = fallback_log_root();
    println!(
        "Daemon log: {}",
        data_root.join("logs/wenlan-server.log").display()
    );
    println!(
        "Bootstrap log: {}",
        data_root.join("logs/wenlan-server.bootstrap.log").display()
    );
    println!(
        "Bootstrap fallback log: {}",
        fallback_root
            .join("logs/wenlan-server.bootstrap.log")
            .display()
    );
    println!(
        "Daemon fallback log: {}",
        fallback_root.join("logs/wenlan-server.log").display()
    );
    println!(
        "Launchd stderr log: {}",
        super::service::launchd_stderr_log_path(&data_root).display()
    );
}

fn print_model_list() {
    let hardware = on_device_models::detect_local_hardware();
    let cfg = config::load_config();
    let selected = cfg
        .on_device_model
        .as_deref()
        .map(|id| on_device_models::resolve_or_default(Some(id)))
        .map(|model| model.id);
    for model in on_device_models::MODELS {
        let cached = if on_device_models::is_cached(model) {
            "downloaded"
        } else {
            "not downloaded"
        };
        let marker = if Some(model.id) == selected { "*" } else { " " };
        let fit = hardware
            .as_ref()
            .map(|hw| on_device_models::model_fit(model, hw, on_device_models::is_cached(model)));
        let note = match fit {
            Some(on_device_models::ModelFit::TooLarge) => " - too large for this computer",
            Some(on_device_models::ModelFit::NoDiskSpace) => " - not enough disk space",
            Some(on_device_models::ModelFit::MaybeSlow) => " - may be slow",
            _ => "",
        };
        println!("{} {} ({})", marker, model.id, model.display_name);
        println!(
            "  {:.1}GB download, {:.0}GB RAM - {}{}",
            model.file_size_gb, model.ram_required_gb, cached, note
        );
    }
}

fn print_model_status() {
    let Some(selected) = configured_model() else {
        println!("Local model: not selected");
        return;
    };
    let cached = on_device_models::is_cached(selected);
    println!(
        "Local model: {} ({})",
        selected.id,
        if cached {
            "downloaded"
        } else {
            "not downloaded"
        }
    );
}

fn print_model_provider_hint() {
    let cfg = config::load_config();
    let has_key = cfg
        .anthropic_api_key
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_cached_model = configured_model()
        .map(on_device_models::is_cached)
        .unwrap_or(false);

    if has_key || has_cached_model {
        println!("Model provider: available for explicit foreground use.");
        println!("  Provider availability does not authorize background inference.");
    } else {
        println!("Model provider: none configured.");
        println!("  Run: wenlan models install");
        println!("  Or:  wenlan keys set anthropic");
    }
}

/// Whether the model is on this computer now: false when the person said no.
async fn install_model(model_id: &str, yes: bool) -> anyhow::Result<bool> {
    let model = on_device_models::get_model(model_id)
        .ok_or_else(|| anyhow::anyhow!("unknown model id: {}", model_id))?;

    if !on_device_models::is_cached(model) && !yes {
        println!(
            "{} is a {:.1}GB download and needs about {:.0}GB RAM.",
            model.display_name, model.file_size_gb, model.ram_required_gb
        );
        let answer = prompt_line("Download now? [y/N]: ")?;
        if !matches!(answer.trim(), "y" | "Y" | "yes" | "YES") {
            println!("Cancelled. No model was downloaded.");
            return Ok(false);
        }
    }

    let body = serde_json::json!({ "model_id": model.id });
    match post_json("/api/on-device-model/download", &body).await {
        Ok(_) => {
            println!("Local model downloaded and loaded: {}", model.id);
            Ok(true)
        }
        Err(err) if !daemon_unreachable(&err) => Err(err),
        Err(http_err) => {
            println!("Daemon not available for hot-load ({}).", http_err);
            println!("Downloading directly, then the daemon will load it on next start.");
            tokio::task::spawn_blocking(move || {
                wenlan_core::llm_provider::OnDeviceProvider::new_with_model(Some(model.id))
            })
            .await??;
            let mut cfg = config::load_config();
            cfg.setup_completed = true;
            cfg.on_device_model = Some(model.id.to_string());
            config::save_config(&cfg)?;
            println!("Local model ready: {}", model.id);
            Ok(true)
        }
    }
}

fn print_key_status() {
    let cfg = config::load_config();
    let configured = cfg
        .anthropic_api_key
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    println!(
        "Anthropic key: {}",
        if configured {
            "configured"
        } else {
            "not configured"
        }
    );
}

const ANTHROPIC_MODELS: &str = "https://api.anthropic.com/v1/models";

/// Ask Anthropic whether it knows `key`, by listing the models, which costs
/// nothing. A key it refuses is an error. False when it gave no clear answer:
/// no network, or an outage.
async fn anthropic_takes_key(url: &str, key: &str) -> anyhow::Result<bool> {
    let refused = || {
        anyhow::anyhow!(
            "Anthropic does not accept this key, so it was not saved. Run this again with \
             the whole key (it starts with sk-ant-), or make a new one at \
             https://platform.claude.com/settings/keys."
        )
    };
    // A stray line or letter from a copy cannot be sent at all.
    let mut secret = reqwest::header::HeaderValue::from_str(key).map_err(|_| refused())?;
    secret.set_sensitive(true);
    let answer = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .get(url)
        .header("x-api-key", secret)
        .header("anthropic-version", "2023-06-01")
        .send()
        .await;
    match answer.map(|answer| answer.status()) {
        Ok(reqwest::StatusCode::UNAUTHORIZED) => Err(refused()),
        Ok(status) => Ok(status.is_success()),
        Err(_) => Ok(false),
    }
}

async fn set_anthropic_key(key: String) -> anyhow::Result<()> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err(anyhow::anyhow!("API key cannot be empty"));
    }
    let checked = anthropic_takes_key(ANTHROPIC_MODELS, &key).await?;

    let body = serde_json::json!({ "api_key": key });
    match put_json("/api/setup/anthropic-key", &body).await {
        Ok(_) => println!("Anthropic key saved and active in the running daemon."),
        Err(err) if !daemon_unreachable(&err) => return Err(err),
        Err(_) => {
            let mut cfg = config::load_config();
            cfg.setup_completed = true;
            cfg.anthropic_api_key = Some(body["api_key"].as_str().unwrap().to_string());
            config::save_config(&cfg)?;
            println!("Anthropic key saved. Start or restart the daemon to activate it.");
        }
    }
    if !checked {
        println!(
            "Wenlan could not check the key with Anthropic. If no pages get written, set it again."
        );
    }
    Ok(())
}

async fn clear_anthropic_key() -> anyhow::Result<()> {
    match delete("/api/setup/anthropic-key").await {
        Ok(_) => println!("Anthropic key cleared from the running daemon."),
        Err(err) if !daemon_unreachable(&err) => return Err(err),
        Err(_) => {
            let mut cfg = config::load_config();
            cfg.anthropic_api_key = None;
            config::save_config(&cfg)?;
            println!("Anthropic key cleared. Start or restart the daemon to apply the change.");
        }
    }
    Ok(())
}

async fn clear_model() -> anyhow::Result<()> {
    ensure_daemon_does_not_refuse().await?;
    config::update_config(|cfg| {
        cfg.on_device_model = None;
        // Steep must not wait for a model that will not load.
        let on_device = Some(EnrichmentSource::OnDevice.as_pin());
        for source in [&mut cfg.everyday_source, &mut cfg.synthesis_source] {
            if source.as_deref() == on_device {
                *source = None;
            }
        }
        Ok(())
    })?;
    println!("No local model is selected, and Steep no longer uses one.");
    println!("Its downloaded files were kept.");
    println!("If Wenlan is running, `wenlan restart` unloads it.");
    Ok(())
}

fn mark_setup_completed() -> anyhow::Result<()> {
    config::update_config(|cfg| {
        cfg.setup_completed = true;
        Ok(())
    })?;
    Ok(())
}

/// The daemon is asked before a command writes the config itself: if it
/// answers with a refusal, nothing is written.
async fn ensure_daemon_does_not_refuse() -> anyhow::Result<()> {
    match get_json("/api/config").await {
        Err(err) if !daemon_unreachable(&err) => Err(err),
        _ => Ok(()),
    }
}

/// Setup runs again on a computer that already has Wenlan (an upgrade, a
/// repair, a stopped daemon), so it only marks setup as done. A saved key,
/// model or Steep choice goes only through the command that names it.
async fn configure_basic_memory(quiet: bool) -> anyhow::Result<()> {
    ensure_daemon_does_not_refuse().await?;
    mark_setup_completed()?;
    if !quiet {
        println!("Wenlan is set up for local memory.");
    }
    Ok(())
}

/// One line for the saved choices Wenlan runs with, from this setup or before.
fn print_kept_settings() {
    let cfg = config::load_config();
    let saved = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.trim().is_empty());
    let kept: Vec<_> = [
        (saved(&cfg.anthropic_api_key), "Anthropic key"),
        (saved(&cfg.on_device_model), "local model"),
        (steep_is_set_up(&cfg), "Steep (background upkeep) choices"),
    ]
    .into_iter()
    .filter(|(saved, _)| *saved)
    .map(|(_, name)| name.to_string())
    .collect();
    if !kept.is_empty() {
        println!("Uses your {}.", super::setup_report::listed(&kept));
    }
}

/// Allowed, with a source chosen. Whether it can run now is the daemon's to
/// say (`wenlan steep status`).
pub(super) fn steep_is_set_up(cfg: &config::Config) -> bool {
    cfg.background_ai_enabled() && (cfg.everyday_source.is_some() || cfg.synthesis_source.is_some())
}

fn print_enrichment_opt_in(source: &str) {
    if steep_is_set_up(&config::load_config()) {
        println!("{source} is set up. Your Steep choices were kept.");
        return;
    }
    println!("{source} is set up, but Steep is still off.");
    println!("To review the task mapping and turn it on, run `wenlan steep configure --help`.");
}

async fn configure_enrichment(
    everyday: EnrichmentSource,
    synthesis: EnrichmentSource,
    yes: bool,
) -> anyhow::Result<()> {
    let current = get_json("/api/config").await?;
    anyhow::ensure!(
        supports_background_consent(&current),
        "the running Wenlan daemon does not support explicit background consent; upgrade it before turning on Steep"
    );
    let routing = get_json("/api/config/routing").await.map_err(|err| {
        anyhow::anyhow!(
            "the running Wenlan runtime does not support background consent status: {err}"
        )
    })?;
    require_configured_source(&routing, everyday)?;
    require_configured_source(&routing, synthesis)?;

    println!("Turn on Steep?");
    println!(
        "  Everyday organization: {} (classify, structure, entities, links, titles, citations, and page inputs)",
        everyday.label()
    );
    println!(
        "  Page synthesis:       {} (draft and update synthesized pages)",
        synthesis.label()
    );
    if matches!(everyday, EnrichmentSource::OnDevice)
        || matches!(synthesis, EnrichmentSource::OnDevice)
    {
        println!(
            "  On-device work uses CPU/GPU/RAM and may briefly warm the machine. Wenlan admits one bounded inference at a time and pauses new work when the host is busy."
        );
    }
    if matches!(everyday, EnrichmentSource::Anthropic)
        || matches!(synthesis, EnrichmentSource::Anthropic)
    {
        println!(
            "  Anthropic receives relevant memory content and may charge your provider account."
        );
    }
    if matches!(everyday, EnrichmentSource::External)
        || matches!(synthesis, EnrichmentSource::External)
    {
        println!(
            "  The configured external endpoint receives relevant memory content; remote providers may charge your account."
        );
    }

    if !yes {
        let answer = prompt_line("Write these two hard pins and turn on Steep? [y/N]: ")?;
        if !matches!(answer.trim(), "y" | "Y" | "yes" | "YES") {
            println!("Steep settings were not changed.");
            return Ok(());
        }
    }

    let body = serde_json::json!({
        "background_ai_enabled": true,
        "everyday_source": everyday.as_pin(),
        "synthesis_source": synthesis.as_pin(),
    });
    put_json("/api/config", &body).await?;
    let saved = get_json("/api/config").await?;
    anyhow::ensure!(
        saved["background_ai_enabled"].as_bool() == Some(true)
            && saved["everyday_source"].as_str() == Some(everyday.as_pin())
            && saved["synthesis_source"].as_str() == Some(synthesis.as_pin()),
        "the running Wenlan daemon did not verify the requested background consent and pins; check status before relying on this change"
    );
    println!("Steep consent saved.");
    print_enrichment_status().await;
    Ok(())
}

/// Whether the background works but corrects no sentences: the page model is
/// on this computer or at the person's own address, or none is chosen.
fn page_model_leaves_sentences(cfg: &serde_json::Value) -> bool {
    cfg["background_ai_enabled"].as_bool() == Some(true)
        && cfg["synthesis_source"].as_str() != Some("anthropic")
}

/// The setting `in-chat` changes. Beside a background model it is one of its
/// own, off at first, because the page text then leaves that model
/// (UX-HAND-10).
fn in_chat_key(beside: bool) -> &'static str {
    if beside {
        "pages_in_chat_beside_model"
    } else {
        "pages_in_chat"
    }
}

/// `wenlan steep in-chat on|off` (UX-HAND-9, UX-HAND-10).
async fn set_pages_in_chat(on: bool) -> anyhow::Result<()> {
    let beside = page_model_leaves_sentences(&get_json("/api/config").await?);
    let key = in_chat_key(beside);
    if on {
        println!(
            "The pages your Claude Code and Codex conversations check go to Anthropic or OpenAI."
        );
    }
    let saved = put_json("/api/config", &serde_json::json!({ key: on })).await?;
    anyhow::ensure!(
        saved[key].as_bool() == Some(on),
        "the running Wenlan is older than this command and cannot change that; update Wenlan, then try again"
    );
    println!(
        "{}",
        if !on {
            "Off. Your Claude Code and Codex conversations no longer work on your pages by themselves."
        } else if beside {
            "On. When a newer decision makes a sentence wrong, your next Claude Code or Codex conversation corrects it, just before it answers your first request."
        } else {
            "On. While automatic Steep does not update your pages, your next Claude Code or Codex conversation does, just before it answers your first request."
        }
    );
    Ok(())
}

/// Who keeps the pages true while nothing steeps in the background, and how
/// much waits for it.
fn in_chat_line(cfg: &serde_json::Value, waiting: Option<serde_json::Value>) -> String {
    let beside = page_model_leaves_sentences(cfg);
    let on = cfg[in_chat_key(beside)].as_bool();
    if beside && on != Some(true) {
        return "Sentences that a newer decision made wrong wait, because only Claude or Codex corrects them. `wenlan steep in-chat on` lets your next Claude Code or Codex conversation do it; the pages it checks then go to Anthropic or OpenAI.".into();
    }
    if on == Some(false) {
        return "Your conversations do not work on your pages by themselves; turn that on with `wenlan steep in-chat on`. The pages they check then go to Anthropic or OpenAI.".into();
    }
    let count = |key: &str, one: &str| {
        let n = waiting.as_ref().map_or(0, |w| w[key].as_u64().unwrap_or(0));
        (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }))
    };
    let waits: Vec<String> = [count("decisions", "decision"), count("pages", "page")]
        .into_iter()
        .flatten()
        .collect();
    let waits = match &waiting {
        None => "how much waits could not be counted".into(),
        Some(_) if waits.is_empty() => "nothing waits now".into(),
        Some(reply) if reply["state"] == "question" => {
            format!(
                "{} left, and a conversation is at it now",
                waits.join(" and ")
            )
        }
        Some(_) => format!("{} to check", waits.join(" and ")),
    };
    format!("Your next Claude Code or Codex conversation corrects sentences that a newer decision made wrong ({waits}). The pages it checks go to Anthropic or OpenAI. Turn that off with `wenlan steep in-chat off`.")
}

async fn disable_enrichment() -> anyhow::Result<()> {
    match get_json("/api/config").await {
        Ok(current) => {
            disable_running_enrichment(&current).await?;
            println!("Steep disabled. Providers and downloaded models were kept.");
        }
        Err(err)
            if err
                .downcast_ref::<reqwest::Error>()
                .is_some_and(reqwest::Error::is_connect) =>
        {
            let mut cfg = config::load_config();
            // The unreachable daemon may predate the global consent flag.
            cfg.everyday_source = None;
            cfg.synthesis_source = None;
            config::save_config_with_background_ai(&cfg, false)?;
            println!(
                "Steep disabled in local config. Saved source choices were cleared for older-daemon safety. Restart Wenlan if an older daemon is running."
            );
        }
        Err(err) => {
            return Err(anyhow::anyhow!(
                "the running Wenlan daemon could not verify Steep is disabled; no local config was changed: {err}"
            ));
        }
    }
    Ok(())
}

fn supports_background_consent(cfg: &serde_json::Value) -> bool {
    // Null is the current API's legacy preference: it preserves the historical
    // enabled default until the user explicitly changes consent.
    cfg.get("background_ai_enabled")
        .is_some_and(|value| value.is_boolean() || value.is_null())
}

async fn disable_running_enrichment(current: &serde_json::Value) -> anyhow::Result<()> {
    if supports_background_consent(current) {
        put_json(
            "/api/config",
            &serde_json::json!({"background_ai_enabled": false}),
        )
        .await?;
        let saved = get_json("/api/config").await?;
        anyhow::ensure!(
            saved["background_ai_enabled"].as_bool() == Some(false),
            "daemon did not persist background_ai_enabled=false"
        );
    } else {
        // Older daemons gate enrichment with the hard pins. Keep their safe
        // disable path, then verify routing rather than trust an ignored field.
        put_json(
            "/api/config",
            &serde_json::json!({"everyday_source": "", "synthesis_source": ""}),
        )
        .await?;
        let routing = get_json("/api/config/routing").await?;
        anyhow::ensure!(
            routing["everyday"]["mode"].as_str() == Some("unconfigured")
                && routing["synthesis"]["mode"].as_str() == Some("unconfigured"),
            "legacy daemon still reports active background routes after clearing pins"
        );
    }
    Ok(())
}

fn require_configured_source(
    routing: &serde_json::Value,
    source: EnrichmentSource,
) -> anyhow::Result<()> {
    let pool = &routing["pool"];
    let configured = match source {
        EnrichmentSource::Anthropic => pool["anthropic"]["configured"].as_bool() == Some(true),
        EnrichmentSource::External => !pool["external"].is_null(),
        EnrichmentSource::OnDevice => !pool["on_device"].is_null(),
    };
    anyhow::ensure!(
        configured,
        "{} is not configured; install or connect it first. No background pins were changed",
        source.label()
    );
    Ok(())
}

pub async fn print_enrichment_status() {
    match get_json("/api/config").await {
        Ok(cfg) if cfg["background_ai_enabled"].as_bool() == Some(false) => {
            println!("Steep: On demand");
            println!(
                "  Nothing steeps in the background; run /wenlan steep in Claude Code or $wenlan steep in Codex. Saved model choices are kept."
            );
            println!(
                "  {}",
                in_chat_line(&cfg, get_json("/api/steep/sentences").await.ok())
            );
        }
        Ok(cfg) if supports_background_consent(&cfg) => {
            match get_json("/api/config/routing").await {
                Ok(routing) => {
                    println!("Steep:");
                    print_job_route("Everyday organization", &routing["everyday"]);
                    print_job_route("Page synthesis", &routing["synthesis"]);
                    // Conversations correct sentences beside it when the person turned that on.
                    if let Ok(waiting) = get_json("/api/steep/sentences").await {
                        if waiting["state"] != "automatic" {
                            println!("  {}", in_chat_line(&cfg, Some(waiting)));
                        }
                    }
                }
                Err(err) => println!("Steep: status unavailable ({err})"),
            }
        }
        Ok(_) => println!(
            "Steep: status unavailable (daemon does not expose the background consent preference)"
        ),
        Err(err) if daemon_unreachable(&err) || crate::client::is_another_program(&err) => {
            println!("Steep: unknown until Wenlan is running")
        }
        Err(err) => println!("Steep: status unavailable ({err})"),
    }
}

fn steep_summary(modes: [&str; 2]) -> &'static str {
    match modes {
        ["pinned_unavailable", _] | [_, "pinned_unavailable"] => {
            "paused (run `wenlan steep status`)"
        }
        ["unconfigured", "unconfigured"] => "off",
        ["pinned", "pinned"] => "ready",
        // `wenlan models clear` leaves the job that runs on another source.
        ["pinned", "unconfigured"] | ["unconfigured", "pinned"] => {
            "partly set up (run `wenlan steep status`)"
        }
        _ => "status unavailable (run `wenlan steep status`)",
    }
}

/// One line for `wenlan status`: is Steep off, ready, or paused? The
/// per-task breakdown stays in `wenlan steep status`.
pub async fn print_steep_summary() {
    let summary = match get_json("/api/config").await {
        Ok(cfg) if cfg["background_ai_enabled"].as_bool() == Some(false) => "off".to_string(),
        Ok(cfg) if supports_background_consent(&cfg) => match get_json("/api/config/routing").await
        {
            Ok(routing) => {
                let modes = [&routing["everyday"], &routing["synthesis"]]
                    .map(|route| route["mode"].as_str().unwrap_or("unsupported"));
                steep_summary(modes).to_string()
            }
            Err(err) => format!("status unavailable ({err})"),
        },
        Ok(_) => "status unavailable (daemon does not expose the background consent preference)"
            .to_string(),
        Err(err)
            if err
                .downcast_ref::<reqwest::Error>()
                .is_some_and(reqwest::Error::is_connect) =>
        {
            "unknown until Wenlan is running".to_string()
        }
        Err(err) if crate::client::is_another_program(&err) => {
            "unknown until Wenlan is running".to_string()
        }
        Err(err) => format!("status unavailable ({err})"),
    };
    println!("Steep: {summary}");
    print_following_pages().await;
}

/// Count each page waiting on a change to a page it follows once.
/// Silent when there are none, or when the daemon cannot say.
async fn print_following_pages() {
    let Ok(groups) = get_json("/api/pages/basis-pending").await else {
        return;
    };
    let mut waiting: Vec<&str> = groups
        .as_array()
        .into_iter()
        .flatten()
        .filter(|group| group["state"].as_str() == Some("pending"))
        .flat_map(|group| group["citers"].as_array().into_iter().flatten())
        .filter_map(|citer| citer["page_id"].as_str())
        .collect();
    waiting.sort_unstable();
    waiting.dedup();
    if let Some(line) = following_line(waiting.len()) {
        println!("{line}");
    }
}

fn following_line(waiting: usize) -> Option<String> {
    match waiting {
        0 => None,
        1 => Some(
            "1 page needs to catch up with a page it follows. The next steep updates it.".into(),
        ),
        n => Some(format!(
            "{n} pages need to catch up with pages they follow. The next steep updates them."
        )),
    }
}

fn print_job_route(label: &str, route: &serde_json::Value) {
    let mode = route["mode"].as_str().unwrap_or("unsupported");
    let source = route["pin"]
        .as_str()
        .or_else(|| route["source"].as_str())
        .unwrap_or("none");
    let state = match mode {
        "pinned" => "ready",
        "pinned_unavailable" => "paused (exact source unavailable; no fallback)",
        "unconfigured" => "off",
        _ => "unsupported daemon state",
    };
    println!("  {label}: {state} [{source}]");
}

fn configured_model() -> Option<&'static on_device_models::OnDeviceModel> {
    let cfg = config::load_config();
    cfg.on_device_model
        .as_deref()
        .map(|id| on_device_models::resolve_or_default(Some(id)))
}

async fn print_daemon_health() -> Option<wenlan_core::home_bin::Version> {
    let url = origin_url("/api/health");
    match run_http_client().get(&url).send().await {
        Ok(resp) if resp.status().is_success() => {
            match resp.json::<wenlan_types::responses::HealthResponse>().await {
                Ok(health) => {
                    println!("Daemon: running on {url}");
                    wenlan_core::home_bin::Version::parse(&health.version).ok()
                }
                Err(_) => {
                    match crate::client::recovery::another_program_at(&origin_host_from_env()).await
                    {
                        Some(another) => println!("Daemon: {another}"),
                        None => println!("Daemon: running on {url}"),
                    }
                    None
                }
            }
        }
        answer => {
            if let Some(another) =
                crate::client::recovery::another_program_at(&origin_host_from_env()).await
            {
                println!("Daemon: {another}");
                return None;
            }
            if let Ok(resp) = answer {
                println!("Daemon: unhealthy ({})", resp.status());
                return None;
            }
            println!("Daemon: not reachable on {url}");
            if super::service::autostart_off_marker_exists() {
                println!(
                    "  The background service is switched off (`wenlan stop`); turn it back on with `wenlan start`."
                );
                return None;
            }
            print_last_daemon_error();
            None
        }
    }
}

/// The daemon's rotating file log in the data root, read here on macOS only
/// (Windows writes it too; Linux logs to the service console).
#[cfg(target_os = "macos")]
pub(crate) fn daemon_log_path() -> std::path::PathBuf {
    config::data_root().join("logs/wenlan-server.log")
}

/// The error the daemon's most recent run ended with, and the log it was read
/// from. The fallback log is consulted only when the primary one does not
/// exist at all (the daemon could not write its data root), so an old fallback
/// entry never shadows a healthy primary log.
#[cfg(target_os = "macos")]
pub(crate) fn current_daemon_error() -> Option<(std::path::PathBuf, String)> {
    let log_path = daemon_log_path();
    if log_path.exists() {
        last_daemon_error(&log_path).map(|line| (log_path, line))
    } else {
        let fallback = fallback_log_root().join("logs/wenlan-server.log");
        last_daemon_error(&fallback).map(|line| (fallback, line))
    }
}

/// macOS: the daemon keeps a rotating file log (primary data root, else the
/// fallback root), so a daemon that exited on purpose can say why.
#[cfg(target_os = "macos")]
fn print_last_daemon_error() {
    match current_daemon_error() {
        Some((path, line)) => {
            println!("  Last daemon error ({}):", path.display());
            println!("    {line}");
            if line.contains("newer than this build supports") {
                print_downgrade_barrier_hint();
            } else {
                println!(
                    "  Fix the cause above, then run `wenlan start` (or open the Wenlan app)."
                );
            }
        }
        None => {
            println!(
                "  No daemon error recorded in {}.",
                daemon_log_path().display()
            );
            println!(
                "  Start it with `wenlan start` (or open the Wenlan app); if it stops again, that log says why."
            );
        }
    }
}

/// Linux and Windows: the daemon logs to the service's console (journal or
/// Task Scheduler), not to a file this command can read.
#[cfg(not(target_os = "macos"))]
fn print_last_daemon_error() {
    println!("  Start it with `wenlan start` (or open the Wenlan app).");
    println!(
        "  If it stops again, the service log says why (Linux: `journalctl --user -u wenlan-server`); \
         a store migrated by a NEWER Wenlan is refused on purpose — upgrade Wenlan."
    );
}

/// The last `ERROR` line of the daemon's most recent run, colour codes
/// stripped, so a daemon that exited on purpose (newer schema, missing model,
/// bad data root) is not reported as merely "not running". Only the lines
/// after the last startup banner count, and an error that was followed by a
/// clean shutdown is history rather than the current state.
#[cfg(any(target_os = "macos", test))]
fn last_daemon_error(log_path: &std::path::Path) -> Option<String> {
    last_daemon_error_since(log_path, 0)
}

/// Like [`last_daemon_error`], but only the bytes written after `offset`
/// count: a caller that noted the log's length before starting the daemon
/// never blames this start for an error from an earlier run.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn last_daemon_error_since(log_path: &std::path::Path, offset: u64) -> Option<String> {
    let bytes = std::fs::read(log_path).ok()?;
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(bytes.len());
    let lines: Vec<String> = String::from_utf8_lossy(&bytes[start..])
        .lines()
        .map(strip_ansi)
        .collect();
    let start = lines
        .iter()
        .rposition(|line| line.contains("wenlan-server v"))
        .unwrap_or(0);
    let run = &lines[start..];
    let error_at = run.iter().rposition(|line| line.contains("ERROR"))?;
    if run[error_at..]
        .iter()
        .any(|line| line.contains("graceful shutdown complete"))
    {
        return None;
    }
    let line = run[error_at].trim();
    let count = line.chars().count();
    Some(if count > 400 {
        // Keep both ends: the cause sits at the front, the advice at the back.
        let head: String = line.chars().take(300).collect();
        let tail: String = line.chars().skip(count - 80).collect();
        format!("{head} … {tail}")
    } else {
        line.to_string()
    })
}

#[cfg(any(target_os = "macos", test))]
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A daemon that refuses to start because the store was migrated by a newer
/// build looks exactly like a daemon that is simply not running. Say the
/// difference out loud: the refusal is deliberate, it is written to the daemon
/// log verbatim, and the fix is to upgrade rather than to keep restarting.
#[cfg(target_os = "macos")]
fn print_downgrade_barrier_hint() {
    println!(
        "  If the store was migrated by a NEWER Wenlan, this build refuses to open it \
         on purpose (this build supports schema version {}).",
        wenlan_core::db::SCHEMA_VERSION
    );
    println!("  Check the daemon log for: \"newer than this build supports\".");
    println!("  Fix: upgrade Wenlan, or quit the newer copy. Restarting will not clear it.");
}

/// Fetch `/api/status` and print why the search model is missing, when it is,
/// and the per-path reranker summary (mode + deep + light).
/// Silent on network error — the daemon being down is already surfaced by the
/// preceding health check.
async fn print_reranker_status() {
    use wenlan_types::responses::{EmbeddingModelStatus, RerankerStatus};
    let url = origin_url("/api/status");
    let Ok(resp) = run_http_client().get(&url).send().await else {
        return;
    };
    let Ok(status) = resp.json::<wenlan_types::responses::StatusResponse>().await else {
        return;
    };
    if let Some(line) = status.embedding_model.missing_line() {
        println!("{line}");
        if let EmbeddingModelStatus::Unavailable { reason } = &status.embedding_model {
            if !reason.is_empty() {
                println!("  {reason}");
            }
        }
    }
    let fmt = |s: &RerankerStatus| match s {
        RerankerStatus::Disabled => "disabled".to_string(),
        RerankerStatus::Active { model_id } => format!("active ({model_id})"),
        RerankerStatus::Failed { reason } => format!("failed ({reason})"),
    };
    let mode = if status.reranker_mode.is_empty() {
        "off"
    } else {
        status.reranker_mode.as_str()
    };
    println!("Reranker mode: {mode}");
    println!(
        "  deep  (/api/memory/search rerank=true): {}",
        fmt(&status.reranker)
    );
    println!(
        "  light (/api/search + /api/context): {}",
        fmt(&status.reranker_light)
    );
    if mode == "off" {
        println!("  (set WENLAN_RERANKER_MODE=lite|full to enable cross-encoder rerank)");
    }
}

/// Whether nothing answered at the daemon's address. Only then may a command
/// write the config file in the daemon's place.
fn daemon_unreachable(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>()
        .is_some_and(reqwest::Error::is_connect)
}

fn origin_url(path: &str) -> String {
    format!("{}{}", origin_host_from_env(), path)
}

/// The JSON Wenlan answered with, or why there is none: another program on its
/// port, or the status it refused with.
async fn json_answer(resp: reqwest::Response) -> anyhow::Result<serde_json::Value> {
    let status = resp.status();
    let refused = match resp.json().await {
        Ok(answer) if status.is_success() => return Ok(answer),
        // A refusal in JSON is Wenlan's own.
        Ok(answer) if wenlan_types::responses::refused_as_wenlan(&answer) => {
            anyhow::bail!("HTTP {status}")
        }
        Ok(_) => anyhow::anyhow!("HTTP {status}"),
        Err(_) if !status.is_success() => anyhow::anyhow!("HTTP {status}"),
        Err(error) => error.into(),
    };
    Err(another_program_or(refused).await)
}

/// `error`, unless another program answers at Wenlan's address: then that.
async fn another_program_or(error: anyhow::Error) -> anyhow::Error {
    match crate::client::recovery::another_program_at(&origin_host_from_env()).await {
        Some(another) => another.into(),
        None => error,
    }
}

async fn get_json(path: &str) -> anyhow::Result<serde_json::Value> {
    let request = if matches!(path, "/api/steep/sentences" | "/api/pages/basis-pending") {
        WenlanClient::run_page_get(path).await?
    } else {
        run_http_client().get(origin_url(path))
    };
    let resp = match request.send().await {
        Ok(resp) => resp,
        Err(error) if error.is_connect() => return Err(error.into()),
        Err(error) => return Err(another_program_or(error.into()).await),
    };
    json_answer(resp).await
}

async fn post_json(path: &str, body: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    let resp = run_http_client()
        .post(origin_url(path))
        .json(body)
        .send()
        .await?;
    json_answer(resp).await
}

async fn put_json(path: &str, body: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    let resp = run_http_client()
        .put(origin_url(path))
        .json(body)
        .send()
        .await?;
    json_answer(resp).await
}

async fn delete(path: &str) -> anyhow::Result<()> {
    let resp = run_http_client().delete(origin_url(path)).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow::anyhow!("HTTP {}", resp.status()));
    }
    Ok(())
}

fn print_space_resolution(cwd: &std::path::Path) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = writeln!(out, "\n--- Space resolution ---");

    let env = std::env::var("WENLAN_SPACE").ok().filter(|s| !s.is_empty());
    let _ = writeln!(
        out,
        "WENLAN_SPACE env:      {}",
        env.as_deref().unwrap_or("(unset)")
    );

    let cfg = dirs::home_dir().map(|home| wenlan_types::places::Place::SpacesFile.under(&home));
    let cfg_exists = cfg.as_ref().map(|p| p.exists()).unwrap_or(false);
    let _ = writeln!(
        out,
        "~/.wenlan/spaces.toml: {}",
        if cfg_exists { "present" } else { "missing" }
    );

    let _ = writeln!(out, "cwd:                   {}", cwd.display());

    let plugin_resolver = std::env::var("CLAUDE_PLUGIN_ROOT")
        .ok()
        .map(|p| format!("{}/scripts/resolve-space.sh", p));
    if let Some(p) = plugin_resolver {
        if std::path::Path::new(&p).exists() {
            let _ = writeln!(out, "Plugin resolver:       {}", p);
            let output = std::process::Command::new(&p)
                .arg("--cwd")
                .arg(cwd)
                .output();
            if let Ok(o) = output {
                let s = String::from_utf8_lossy(&o.stdout);
                let s = s.trim().replace('\t', " (from ");
                let s = if s.contains(" (from ") {
                    format!("{})", s)
                } else {
                    s.to_string()
                };
                let _ = writeln!(out, "Resolved:              {}", s);
            }
        } else {
            let _ = writeln!(out, "Plugin resolver:       not found at {}", p);
        }
    } else {
        let _ = writeln!(
            out,
            "Plugin resolver:       CLAUDE_PLUGIN_ROOT not set (running outside Claude Code)"
        );
    }
}

fn prompt_line(prompt: &str) -> anyhow::Result<String> {
    print!("{}", prompt);
    io::stdout().flush()?;
    let mut value = String::new();
    io::stdin().read_line(&mut value)?;
    Ok(value)
}

fn prompt_secret(prompt: &str) -> anyhow::Result<String> {
    print!("{}", prompt);
    io::stdout().flush()?;
    Ok(secret_input::read_secret()?)
}

#[cfg(test)]
mod finish_tests {
    use super::{codex_hooks_summary, folder_answer, should_offer_setup_share};
    use std::path::{Path, PathBuf};

    #[test]
    fn ux_quiet_1_a_stopped_pass_says_why_first() {
        use wenlan_types::responses::{Nudge, PhaseResult, SteepResponse};
        let report = SteepResponse {
            memories_decayed: 0,
            recaps_generated: 0,
            distilled: 0,
            pending_remaining: 0,
            phases: vec![PhaseResult {
                name: "steep".to_string(),
                duration_ms: 1,
                items_processed: 0,
                error: Some("this computer is running hot".to_string()),
                nudge: Nudge::Silent,
                headline: None,
            }],
        };
        assert_eq!(
            super::steep_run_summary(&report),
            "Stopped because this computer is running hot. Run `wenlan steep run` again later.\nNo new pages yet.\n"
        );
    }

    #[test]
    fn steep_summary_names_a_half_set_up_steep() {
        use super::steep_summary;
        assert_eq!(steep_summary(["pinned", "pinned"]), "ready");
        assert_eq!(steep_summary(["unconfigured", "unconfigured"]), "off");
        assert!(steep_summary(["pinned", "unconfigured"]).starts_with("partly set up"));
        assert!(steep_summary(["pinned", "pinned_unavailable"]).starts_with("paused"));
        assert!(steep_summary(["pinned", "unsupported"]).starts_with("status unavailable"));
    }

    #[test]
    fn ux_cli_6_a_line_only_wenlan_added_can_be_undone_too() {
        use super::undo_line;
        assert!(undo_line(true, true)
            .unwrap()
            .starts_with("Undo the sharing"));
        assert_eq!(
            undo_line(false, true),
            Some("Undo it: wenlan rules restore\n")
        );
        assert_eq!(undo_line(false, false), None);
    }

    #[test]
    fn enter_skips_the_folder_and_a_typed_path_names_it() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(folder_answer("\n", home), None);
        assert_eq!(folder_answer("   \n", home), None);
        assert_eq!(folder_answer("notes\n", home), Some(PathBuf::from("notes")));
        assert_eq!(folder_answer("~\n", home), Some(PathBuf::from("/home/me")));
        assert_eq!(
            folder_answer("~/Documents/notes\n", home),
            Some(PathBuf::from("/home/me/Documents/notes"))
        );
        // A path dragged into the terminal arrives in quotes.
        assert_eq!(
            folder_answer("'/Users/me/My Notes'\n", home),
            Some(PathBuf::from("/Users/me/My Notes"))
        );
    }

    #[test]
    fn ux_cli_8_setup_share_requires_person_tty_and_successful_adoption() {
        assert!(should_offer_setup_share(true, true, true, true));
        for flags in [
            (false, true, true, true),
            (true, false, true, true),
            (true, true, false, true),
            (true, true, true, false),
        ] {
            assert!(!should_offer_setup_share(
                flags.0, flags.1, flags.2, flags.3
            ));
        }
    }

    #[test]
    fn ux_cli_6_setup_hooks_summary_names_only_hooks_actually_added() {
        let (_temp, home) = super::super::codex_hooks::fake_codex_home();
        let plan = super::super::codex_hooks::plan(&home).unwrap();
        assert_eq!(
            codex_hooks_summary(&plan),
            "Codex: add 3 Wenlan hooks (session start, each prompt, stop)."
        );
        super::super::codex_hooks::apply(&plan).unwrap();
        let hooks_path = home.join("hooks.json");
        let mut hooks: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&hooks_path).unwrap()).unwrap();
        hooks["hooks"].as_object_mut().unwrap().remove("Stop");
        std::fs::write(&hooks_path, serde_json::to_vec(&hooks).unwrap()).unwrap();
        let one_missing = super::super::codex_hooks::plan(&home).unwrap();
        assert_eq!(
            codex_hooks_summary(&one_missing),
            "Codex: add 1 Wenlan hook (stop)."
        );
        super::super::codex_hooks::apply(&one_missing).unwrap();
        let scripts = home.join("wenlan-hooks");
        std::fs::remove_file(scripts.join("brief-context.sh")).unwrap();
        let update = super::super::codex_hooks::plan(&home).unwrap();
        assert_eq!(
            codex_hooks_summary(&update),
            "Codex: update Wenlan's hook scripts."
        );
    }
}

#[cfg(test)]
mod doctor_tests {
    use super::{
        last_daemon_error, last_daemon_error_since, scratch_data_root_warning, strip_ansi,
    };
    use std::path::Path;

    #[test]
    fn last_daemon_error_since_ignores_errors_written_before_the_mark() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("wenlan-server.log");
        std::fs::write(
            &log,
            "INFO wenlan-server v0.17.0\nERROR wenlan_server: stale failure from last week\n",
        )
        .expect("write log");
        let mark = std::fs::metadata(&log).expect("metadata").len();
        assert_eq!(last_daemon_error_since(&log, mark), None);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .expect("open log");
        std::io::Write::write_all(
            &mut file,
            b"INFO wenlan-server v0.17.1\nERROR wenlan_server: fresh failure\n",
        )
        .expect("append");
        assert_eq!(
            last_daemon_error_since(&log, mark).as_deref(),
            Some("ERROR wenlan_server: fresh failure")
        );
        assert_eq!(
            last_daemon_error(&log).as_deref(),
            Some("ERROR wenlan_server: fresh failure")
        );
    }

    #[test]
    fn last_daemon_error_returns_the_final_error_line_without_colour_codes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("wenlan-server.log");
        std::fs::write(
            &log,
            concat!(
                "\x1b[2m2026-08-25T07:01:50Z\x1b[0m \x1b[32m INFO\x1b[0m wenlan_server: wenlan-server v0.17.0\n",
                "\x1b[2m2026-08-25T07:01:52Z\x1b[0m \x1b[33m WARN\x1b[0m wenlan_core::db: creating schema...\n",
                "\x1b[2m2026-08-25T07:01:53Z\x1b[0m \x1b[31mERROR\x1b[0m wenlan_server: first failure\n",
                "\x1b[2m2026-08-25T07:01:54Z\x1b[0m \x1b[31mERROR\x1b[0m wenlan_server: wenlan-server terminated with an error: Embedding error: could not load the embedding model\n",
                "\x1b[2m2026-08-25T07:01:55Z\x1b[0m \x1b[32m INFO\x1b[0m wenlan_server: bye\n",
            ),
        )
        .expect("write log");
        let line = last_daemon_error(&log).expect("an ERROR line");
        assert!(!line.contains('\x1b'), "{line}");
        assert!(
            line.ends_with("could not load the embedding model"),
            "{line}"
        );
        assert!(line.starts_with("2026-08-25T07:01:54Z"), "{line}");
        assert_eq!(last_daemon_error(&dir.path().join("missing.log")), None);
    }

    #[test]
    fn an_error_from_a_previous_run_or_before_a_clean_shutdown_is_not_current() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("wenlan-server.log");
        // Run 1 failed, then run 2 came up and shut down cleanly: nothing current.
        std::fs::write(
            &log,
            concat!(
                "2026-08-24T10:00:00Z  INFO wenlan_server: wenlan-server v0.17.0\n",
                "2026-08-24T10:00:01Z ERROR wenlan_server: wenlan-server terminated with an error: old failure\n",
                "2026-08-25T09:00:00Z  INFO wenlan_server: wenlan-server v0.17.0\n",
                "2026-08-25T09:00:05Z ERROR wenlan_core::scheduler: one job failed\n",
                "2026-08-25T09:30:00Z  INFO wenlan_server: graceful shutdown complete\n",
            ),
        )
        .expect("write log");
        assert_eq!(last_daemon_error(&log), None);

        // Run 3 failed again: only that run's error counts, and one bad byte
        // in the file does not hide it.
        let mut bytes = std::fs::read(&log).expect("read log");
        bytes.extend_from_slice(
            b"2026-08-25T10:00:00Z  INFO wenlan_server: wenlan-server v0.17.0 \xff\n",
        );
        bytes.extend_from_slice(
            b"2026-08-25T10:00:01Z ERROR wenlan_server: wenlan-server terminated with an error: new failure\n",
        );
        std::fs::write(&log, bytes).expect("rewrite log");
        let line = last_daemon_error(&log).expect("the current run's ERROR line");
        assert!(line.ends_with("new failure"), "{line}");
    }

    #[test]
    fn strip_ansi_leaves_plain_text_alone() {
        assert_eq!(strip_ansi("plain ERROR line"), "plain ERROR line");
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m"), "red");
    }

    #[test]
    fn a_scratch_data_root_is_warned_about() {
        for root in ["/tmp/wenlan", "/private/tmp/wenlan-scratch"] {
            let warning = scratch_data_root_warning(Path::new(root), None)
                .unwrap_or_else(|| panic!("{root} must be warned about"));
            assert!(warning.contains("temporary directory"), "{warning}");
            assert!(warning.contains("WENLAN_DATA_DIR"), "{warning}");
        }
        assert!(
            scratch_data_root_warning(
                Path::new("/var/folders/ab/T/wenlan"),
                Some(Path::new("/var/folders/ab/T")),
            )
            .is_some(),
            "a data root under $TMPDIR is scratch space too"
        );
    }

    #[test]
    fn a_real_data_root_is_not_warned_about() {
        assert_eq!(
            scratch_data_root_warning(
                Path::new("/Users/someone/Library/Application Support/wenlan"),
                Some(Path::new("/var/folders/ab/T")),
            ),
            None
        );
    }

    /// An unset or degenerate TMPDIR must not turn every store into a warning.
    #[test]
    fn an_empty_or_root_tmpdir_matches_nothing() {
        for tmpdir in ["", "/"] {
            assert_eq!(
                scratch_data_root_warning(
                    Path::new("/Users/someone/Library/Application Support/wenlan"),
                    Some(Path::new(tmpdir)),
                ),
                None,
                "TMPDIR={tmpdir:?}"
            );
        }
    }
}

#[cfg(test)]
mod following_tests {
    use super::following_line;

    #[test]
    fn the_line_shows_only_when_a_page_waits() {
        assert_eq!(following_line(0), None);
        assert_eq!(
            following_line(1).unwrap(),
            "1 page needs to catch up with a page it follows. The next steep updates it."
        );
        assert_eq!(
            following_line(3).unwrap(),
            "3 pages need to catch up with pages they follow. The next steep updates them."
        );
    }
}

#[cfg(test)]
mod in_chat_tests {
    use super::in_chat_line;

    #[test]
    fn ux_hand_9_status_says_what_waits_and_how_to_turn_it_off() {
        let on = serde_json::json!({"pages_in_chat": true});
        let waiting = serde_json::json!({"state": "waiting", "decisions": 1, "pages": 2});
        let line = in_chat_line(&on, Some(waiting));
        assert!(line.contains("(1 decision and 2 pages to check)"), "{line}");
        assert!(line.contains("`wenlan steep in-chat off`"), "{line}");
        assert!(line.contains("go to Anthropic or OpenAI"), "{line}");
        let busy = serde_json::json!({"state": "question", "decisions": 0, "pages": 2});
        assert!(in_chat_line(&on, Some(busy))
            .contains("(2 pages left, and a conversation is at it now)"));
        let done = serde_json::json!({"state": "done", "decisions": 0, "pages": 0});
        assert!(in_chat_line(&on, Some(done)).contains("(nothing waits now)"));
        assert!(in_chat_line(&on, None).contains("(how much waits could not be counted)"));
        let off = serde_json::json!({"pages_in_chat": false});
        let line = in_chat_line(&off, None);
        assert!(line.contains("`wenlan steep in-chat on`"), "{line}");
        assert!(line.contains("go to Anthropic or OpenAI"), "{line}");
    }

    #[test]
    fn ux_hand_10_beside_an_own_model_status_says_where_the_text_would_go() {
        let mut cfg = serde_json::json!({
            "background_ai_enabled": true,
            "synthesis_source": "on_device",
            "pages_in_chat": true,
            "pages_in_chat_beside_model": false,
        });
        let line = in_chat_line(&cfg, None);
        assert!(line.contains("`wenlan steep in-chat on`"), "{line}");
        assert!(line.contains("go to Anthropic or OpenAI"), "{line}");
        cfg["pages_in_chat_beside_model"] = true.into();
        let waiting = serde_json::json!({"state": "waiting", "decisions": 0, "pages": 1});
        let line = in_chat_line(&cfg, Some(waiting));
        assert!(line.contains("(1 page to check)"), "{line}");
        assert!(line.contains("go to Anthropic or OpenAI"), "{line}");
        assert!(line.contains("`wenlan steep in-chat off`"), "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ux_cli_6_a_key_anthropic_refuses_is_not_saved() {
        use std::io::Read as _;
        let answers = |status: &'static str| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1/models", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                assert!(stream.read(&mut [0; 4096]).unwrap() > 0);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            });
            url
        };
        let ask = |url: String| async move { anthropic_takes_key(&url, "sk-ant-x").await };

        assert!(ask(answers("200 OK")).await.unwrap());
        let refused = ask(answers("401 Unauthorized")).await.unwrap_err();
        assert!(refused.to_string().contains("so it was not saved"));
        // An outage, a limit or no network says nothing about the key.
        assert!(!ask(answers("529 Overloaded")).await.unwrap());
        assert!(!ask("http://127.0.0.1:9/v1/models".into()).await.unwrap());
        // Two lines pasted at once cannot be a key.
        assert!(anthropic_takes_key("http://127.0.0.1:9", "sk-ant\nx")
            .await
            .is_err());
    }
}
