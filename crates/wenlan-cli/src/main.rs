// SPDX-License-Identifier: Apache-2.0
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use output::OutputFormat;
use std::path::PathBuf;
use std::process::ExitCode;
use wenlan_cli::space_context::{
    resolve_agent_name, resolve_cli_space, resolve_cli_space_offline, resolve_native_read_space,
    CliSpaceOperation, CliSpaceSource,
};
use wenlan_cli::{client, commands, output};
use wenlan_types::lint::LintProfile;

#[derive(Parser)]
#[command(
    name = "wenlan",
    version,
    about = "Tell one agent, and the others know it. Wenlan remembers your decisions,\nkeeps docs current with sources, and syncs rules and skills to your agents."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,

    /// Output format. Auto-detects JSON when piped, table on TTY.
    #[arg(long, value_enum, default_value_t = OutputFormat::Auto, global = true)]
    format: OutputFormat,

    /// Suppress all non-error output. Useful for scripts.
    #[arg(long, short, global = true)]
    quiet: bool,

    /// Identify the caller in X-Agent-Name audit metadata.
    #[arg(long, global = true)]
    agent_name: Option<String>,

    /// AI session as tool:id (for example claude-code:<session id>); links what you write to that conversation.
    /// Defaults to WENLAN_SESSION, then CODEX_THREAD_ID.
    #[arg(long, global = true, value_name = "TOOL:ID")]
    session: Option<String>,

    /// Use one registered Space for scope-aware reads and writes.
    #[arg(long, global = true, conflicts_with = "all_spaces")]
    space: Option<String>,

    /// Read across every Space. Invalid for writes and strict WENLAN_SPACE pins.
    #[arg(long, global = true)]
    all_spaces: bool,
}

#[derive(Subcommand)]
enum Commands {
    /// Check whether Wenlan is running, and which Space this folder uses.
    Status,
    /// See the daily backups of your library, rules and skills, or go back to one.
    Backup {
        #[command(subcommand)]
        command: Option<commands::backup::BackupCommand>,
    },
    /// Undo one change by the code on its receipt, or list what can be undone.
    Undo {
        /// The code a receipt shows. Leave it out to list the changes that can still be undone.
        code: Option<String>,
        /// List only changes whose name or kind has this text.
        #[arg(long, value_name = "TEXT", conflicts_with = "code")]
        find: Option<String>,
        /// How many changes to list.
        #[arg(long, default_value_t = 20, value_name = "N", conflicts_with = "code")]
        limit: usize,
    },
    /// Ask your Claude Code (or Codex, where Claude Code isn't used) to fix a few words on one of your pages, as Fix now does in the app.
    Fix {
        /// The page's title, part of it, or its id.
        page: String,
        /// The exact words to fix, as they stand on the page.
        #[arg(long, value_name = "WORDS", allow_hyphen_values = true)]
        text: String,
        /// What is wrong with them, in your own words.
        #[arg(long, value_name = "NOTE", allow_hyphen_values = true)]
        note: String,
    },
    /// See what changed and what your AI tools read, today or over some days.
    Activity {
        /// How many days to show, counting today (1 to 90).
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=90))]
        days: u32,
        /// Show only one kind of item.
        #[arg(long, value_enum)]
        kind: Option<commands::activity::Kind>,
    },
    /// Start Wenlan if it is off, then open it.
    Open {
        /// Open page/<id>, memory/<id>, skill/<name>, rule/<key>, rule-change/<id>, review, search, capture, activity, memories, or skills (e.g. --target 'rule/shared-h:My rule', where 'My rule' is the rule's heading).
        #[arg(long, value_name = "TARGET")]
        target: Option<wenlan_core::browser_open::OpenTarget>,
        /// Choose where the menu bar icon opens Wenlan: auto, app or web.
        #[arg(long, value_name = "WHERE", conflicts_with = "target")]
        default: Option<commands::web::OpenInTarget>,
    },
    /// Set Wenlan up and connect the AI tools on this computer; optionally a local model or an Anthropic key.
    Setup {
        /// The same as no option: no model or API key is asked for, saved ones are kept.
        #[arg(long)]
        basic: bool,
        /// Download and select a local model, for example qwen3.5-4b.
        #[arg(long, value_name = "MODEL_ID")]
        model: Option<String>,
        /// Read an Anthropic key from this environment variable.
        #[arg(long = "anthropic-api-key-env", value_name = "ENV_VAR")]
        anthropic_api_key_env: Option<String>,
        /// Skip confirmation prompts where possible.
        #[arg(short = 'y', long)]
        yes: bool,
        /// Show the full Codex hooks preview and share details.
        #[arg(long)]
        details: bool,
        /// Keep numbered rule lines in their own tools during sharing.
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "N[,N]",
            conflicts_with = "config_only"
        )]
        keep_rule: Vec<usize>,
        /// Write the settings only: connect no AI tool and ask nothing.
        #[arg(long)]
        config_only: bool,
        /// Only what follows the settings; the installer runs it once Wenlan has started.
        #[arg(long, hide = true, conflicts_with_all = ["basic", "model", "anthropic_api_key_env", "config_only"])]
        finish: bool,
    },
    /// Set this repository up: a Space named after it, tied to it, and your AI tools connected.
    Init,
    /// Keep Wenlan running without opening anything (servers, login).
    Start {
        /// Start without the menu bar icon. It stays hidden until a plain `wenlan start`.
        #[arg(long)]
        no_menubar: bool,
    },
    /// Stop Wenlan and its menu bar icon.
    Stop,
    /// The earlier spelling of `start` (`background on`) and `stop` (`background off`).
    #[command(hide = true)]
    Background {
        #[command(subcommand)]
        command: commands::service::BackgroundCommand,
    },
    /// Remove the Windows login task an older version made for the icon.
    #[command(hide = true)]
    Icon {
        #[command(subcommand)]
        command: commands::icon::IconCommand,
    },
    /// Restart the Wenlan background process. Required after an update.
    Restart,
    /// Diagnose runtime, model, and API key setup.
    Doctor {
        /// Point older ~/.wenlan/bin copies at the app bundle. The previous file is renamed aside, not deleted.
        #[arg(long)]
        repair: bool,
    },
    /// Check the health of memories, pages, and the running Wenlan; report, then resolve findings safely.
    Lint {
        #[arg(long)]
        profile: Option<LintProfile>,
        /// Permit a deep semantic pass to use an already configured external provider.
        #[arg(long)]
        allow_external: bool,
        /// Return bounded high-recall semantic candidates for the calling agent.
        #[arg(long)]
        agent_assist: bool,
        /// Submit typed agent verdicts produced from a prior prepare report.
        #[arg(long, value_name = "JSON_FILE")]
        agent_submission: Option<PathBuf>,
    },
    /// Manage local models.
    Models {
        #[command(subcommand)]
        command: commands::setup::ModelCommand,
    },
    /// Manage provider API keys.
    Keys {
        #[command(subcommand)]
        command: commands::setup::KeyCommand,
    },
    /// Configure, inspect, or disable Steep, the optional background upkeep (model-backed).
    Steep {
        #[command(subcommand)]
        command: commands::setup::EnrichmentCommand,
    },
    /// Connect Wenlan to a supported agent or editor.
    Connect(commands::mcp::ConnectArgs),
    /// Find the memories and pages that match a query.
    #[command(visible_alias = "search")]
    Recall {
        /// Query to recall memories for.
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Max memories to return.
        #[arg(short, long, default_value_t = 10)]
        limit: usize,
    },
    /// Read and save working rules for a Space, or manage your personal AI-tool setup.
    Rules {
        #[command(subcommand)]
        command: Option<commands::skills::RulesCmd>,
    },
    /// Find, save, review and install skills your AI tools can use.
    Skills {
        #[command(subcommand)]
        command: Option<commands::skills::SkillsCmd>,
    },
    /// Read the current Space Brief, optionally with related context.
    Brief(commands::brief::BriefArgs),
    /// Hand off work through the Space Brief; keeps a project file if Wenlan is down.
    Handoff(commands::handoff::HandoffArgs),
    /// List pages or open one by title; read, write, rename, move, delete or restore one (read, write, rename, delete, move, history, restore, links, lock, unlock).
    #[command(args_conflicts_with_subcommands = true)]
    Pages {
        #[command(subcommand)]
        action: Option<commands::pages::PagesAction>,
        /// Title/filename substring. Omit (or say `list`) to list pages newest-first. For a page
        /// titled "list", add --print or --resolve-id.
        query: Option<String>,
        /// Max pages to list (newest-first). 0 = all. Ignored when a query opens a page.
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        /// Print the matched page's stable internal id instead of opening it.
        #[arg(long)]
        resolve_id: bool,
        /// Print the matched page's text and its sources instead of opening it.
        #[arg(long, requires = "query", conflicts_with = "resolve_id")]
        print: bool,
    },
    /// Manage folders and files Wenlan should learn from (add, save, read, remove), and what your AI tools remember (ai-memory).
    Sources {
        #[command(subcommand)]
        command: commands::ingest::SourcesCommand,
    },
    /// Capture a memory. Provide text positionally, or use --file, or pipe via stdin.
    Capture {
        /// Content text. If omitted and --file unset, read from stdin.
        #[arg(conflicts_with = "file")]
        text: Option<String>,
        /// Read content from a file.
        #[arg(short, long)]
        file: Option<std::path::PathBuf>,
        /// Memory type (e.g. fact, decision).
        #[arg(short = 't', long = "type")]
        memory_type: Option<String>,
    },
    /// List recent memories, or confirm, forget and review them (pending, confirm, forget, history).
    #[command(args_conflicts_with_subcommands = true)]
    Memories {
        #[command(subcommand)]
        action: Option<commands::page_tools::MemoryAction>,
        /// Max results.
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        /// Filter by memory type.
        #[arg(short = 't', long = "type")]
        memory_type: Option<String>,
        /// Only pending captures (not yet confirmed; what the MCP list_pending tool returns).
        #[arg(long)]
        pending: bool,
        /// Only memories on hold: an AI tool's note disagrees with them, so no AI tool is given them until you decide.
        #[arg(long)]
        held: bool,
        /// Only one project's memories, by the name --by-project shows.
        #[arg(long, value_name = "NAME")]
        project: Option<String>,
        /// List the topics --project is sorted into, and how many memories each has.
        #[arg(long, requires = "project", conflicts_with_all = ["limit", "memory_type", "pending", "held", "topic"])]
        topics: bool,
        /// Sort --project into topics now, with your AI, instead of waiting for Wenlan to do it. Topics need at least 20 memories.
        #[arg(long, requires = "project", conflicts_with_all = ["limit", "memory_type", "pending", "held", "topic", "topics"])]
        sort_topics: bool,
        /// Only one topic of --project, by the name --topics shows.
        #[arg(long, value_name = "NAME", requires = "project")]
        topic: Option<String>,
        /// List your projects and how many memories each has.
        #[arg(long, conflicts_with_all = ["limit", "memory_type", "pending", "held", "project"])]
        by_project: bool,
    },
    /// List changes waiting for review, or dismiss one. Accepting is done in the Wenlan app.
    Curate {
        #[command(subcommand)]
        action: Option<commands::curate::CurateAction>,
    },
    /// Read or change your About you page, the facts every AI tool of yours starts with.
    AboutYou {
        #[command(subcommand)]
        cmd: Option<commands::about_you::AboutYouCmd>,
    },
    /// Manage registered agents (list / show / edit).
    #[command(hide = true)]
    Agents {
        #[command(subcommand)]
        cmd: commands::agents::AgentsCmd,
    },
    /// Manage Spaces, the separate sets of pages Wenlan keeps (list, add, default, show, delete).
    Spaces {
        #[command(subcommand)]
        cmd: commands::space::SpaceCmd,
    },
    /// Connect an AI tool on this computer to a team with a short code you allow in a browser.
    Login(commands::login::LoginArgs),
    /// Work with a team: start one here, invite people, or join with an invite link.
    #[command(
        long_about = "Work with a team: start one here, invite people, or join with an invite link.\n\nPublication commands:\n  draft         Prepare a private publication draft.\n  publish       Review and publish a personal item.\n  withdraw      Withdraw a team item and its revisions.\n  create-space  Create a team Space for published pages.\n  grant         Set a member's team-library access."
    )]
    Team {
        #[command(subcommand)]
        cmd: commands::team::TeamCmd,
    },
    /// Show or send what was saved locally while Wenlan was not running.
    Outbox {
        #[command(subcommand)]
        command: commands::outbox::OutboxCommand,
    },
    /// List, archive, restore, merge, or alias knowledge-graph entities.
    Entities {
        #[command(subcommand)]
        cmd: commands::entities::EntitiesCmd,
    },
    /// Export pages to an external bundle format.
    Export {
        #[command(subcommand)]
        command: commands::export::ExportCommand,
    },
    /// Put this Space's code pages into its git repository as a pull request.
    #[command(name = "repo", alias = "wiki")]
    Wiki {
        #[command(subcommand)]
        command: commands::wiki::WikiCommand,
    },
    /// See your Wenlan account: how you sign in, your library and your
    /// computers.
    // Hidden with `github` until people can sign in (UX-SIGN-17).
    #[command(hide = true)]
    Account {
        #[command(subcommand)]
        command: Option<commands::account::AccountCommand>,
    },
    /// Keep your library or a notes folder in your own private GitHub
    /// repository.
    #[command(hide = true)]
    Github {
        #[command(subcommand)]
        command: Option<commands::github::GithubCommand>,
    },
    /// Make a page or a repo file follow a page, so it keeps up when that page changes.
    Follow(commands::follow::FollowArgs),
    /// Stop a page or a repo file following a page.
    Unfollow(commands::follow::UnfollowArgs),
    /// Show what follows which page, and what is waiting to catch up.
    Follows(commands::follow::FollowsArgs),
    /// Call any Wenlan tool an AI tool can call, by the same name (list, show, call).
    Tool {
        #[command(subcommand)]
        cmd: commands::tool::ToolCmd,
    },
    /// Force one bounded pass over every due ambient job now, instead of
    /// waiting for a quiet turn.
    #[command(hide = true)]
    Sweep,
}

/// Help groups for `wenlan --help`, in display order. Only names live here;
/// each description stays on its `Commands` doc comment. Hidden subcommands
/// (`sweep`, `agents`, and `account` and `github` until people can sign in) are
/// deliberately absent. The first `FIRST_PAGE_GROUPS`
/// groups are the short help; `wenlan help all` writes out every group.
const HELP_GROUPS: &[(&str, &[&str])] = &[
    (
        "Daily",
        &[
            "open", "capture", "recall", "brief", "handoff", "rules", "pages",
        ],
    ),
    ("Start", &["setup", "init", "status"]),
    ("Team", &["team", "login"]),
    ("You", &["about-you"]),
    ("Running", &["connect", "doctor"]),
    ("Background", &["start", "stop", "restart"]),
    (
        "More",
        &[
            "skills", "memories", "sources", "follow", "unfollow", "follows", "spaces", "repo",
            "undo", "backup", "fix", "activity", "curate", "lint", "models", "keys", "steep",
            "outbox", "export", "entities", "tool",
        ],
    ),
];

/// How many of `HELP_GROUPS` the short `wenlan --help` shows.
const FIRST_PAGE_GROUPS: usize = 3;

/// One short line per command on the short help, so the first page reads at a
/// glance. `wenlan help all` and `wenlan <command> --help` keep the full text.
const FIRST_PAGE_LINES: &[(&str, &str)] = &[
    ("open", "Start Wenlan if it is off, then open it"),
    ("capture", "Save something"),
    ("recall", "Find memories and pages"),
    ("brief", "Read the Space Brief"),
    ("handoff", "Hand off work to the next session"),
    ("rules", "Read the working rules"),
    ("pages", "List, read or write pages"),
    ("setup", "Set Wenlan up (once per computer)"),
    ("init", "Set this repository up (once per repo)"),
    ("status", "Is Wenlan running, and which Space is this"),
    ("team", "Start, invite, or join a team"),
    ("login", "Connect an AI tool here to a team with a code"),
];

/// Build a clap help template that lists the subcommands by `HELP_GROUPS`
/// instead of one flat `Commands:` block. Every line keeps clap's two-space
/// indent so help parsers that read the first word of indented lines still work.
fn grouped_help_template(cmd: &clap::Command, all: bool) -> String {
    let abouts: std::collections::BTreeMap<&str, String> = cmd
        .get_subcommands()
        .map(|sub| {
            (
                sub.get_name(),
                sub.get_about().map(ToString::to_string).unwrap_or_default(),
            )
        })
        .collect();
    let groups = if all {
        HELP_GROUPS
    } else {
        &HELP_GROUPS[..FIRST_PAGE_GROUPS]
    };
    let width = groups
        .iter()
        .flat_map(|(_, names)| names.iter())
        .map(|name| name.len())
        .max()
        .unwrap_or(0);
    let mut template =
        String::from("{before-help}{about-with-newline}\n{usage-heading} {usage}\n\n");
    for (heading, names) in groups {
        template.push_str(heading);
        template.push_str(":\n");
        for name in names.iter() {
            let short = FIRST_PAGE_LINES
                .iter()
                .find(|(command, _)| command == name)
                .map(|(_, line)| *line);
            let about = match short {
                Some(line) if !all => line,
                _ => abouts.get(name).map(String::as_str).unwrap_or(""),
            };
            template.push_str(&format!("  {name:<width$}  {about}"));
            if let Some(sub) = cmd.find_subcommand(name) {
                for alias in sub.get_visible_aliases() {
                    template.push_str(&format!(" [alias: {alias}]"));
                }
            }
            template.push('\n');
        }
        template.push('\n');
    }
    if all {
        template.push_str("Options:\n{options}{after-help}");
    } else {
        // Not indented: tools that read the first word of indented lines as a
        // command must not see this one.
        template.push_str("Everything else: wenlan help all\n{after-help}");
    }
    template
}

/// The "did you mean" tip never names a command that `--help` does not list.
fn without_hidden_tips(mut error: clap::Error, hidden: &[String]) -> clap::Error {
    use clap::error::{ContextKind, ContextValue};
    if let Some(ContextValue::Strings(names)) = error.get(ContextKind::SuggestedSubcommand) {
        let shown: Vec<String> = names
            .iter()
            .filter(|name| !hidden.contains(name))
            .cloned()
            .collect();
        if shown.is_empty() {
            error.remove(ContextKind::SuggestedSubcommand);
        } else {
            error.insert(
                ContextKind::SuggestedSubcommand,
                // Clap lists the closest name last.
                ContextValue::Strings(shown.into_iter().rev().collect()),
            );
        }
    }
    error
}

/// What to do instead of a command other tools have and Wenlan does not. A
/// similar spelling would send the person somewhere else ("update" is close
/// to "curate").
fn instead_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "update" | "upgrade" => {
            "to update Wenlan, run `npx -y wenlan setup`, or `brew upgrade 7xuanlu/tap/wenlan` and `wenlan restart` if Homebrew installed it. Your settings and library stay. The desktop app looks for updates while it is open."
        }
        "uninstall" => {
            "`wenlan stop` turns Wenlan off. Removing it for good: https://github.com/wenlan-app/wenlan/blob/main/docs/PRIVACY.md#data-deletion"
        }
        "logs" | "log" => "`wenlan doctor` shows what is wrong; `wenlan activity` shows what changed.",
        "version" => "run `wenlan --version`.",
        "config" | "settings" => {
            "`wenlan doctor` shows the settings; `wenlan setup`, `wenlan models`, `wenlan keys` and `wenlan steep` change them."
        }
        "list" | "ls" => "`wenlan pages` lists pages and `wenlan memories` lists memories.",
        "add" | "save" | "remember" | "store" => {
            "`wenlan capture \"…\"` saves a memory; `wenlan sources add <folder>` brings a folder in."
        }
        "delete" | "remove" | "rm" | "forget" => {
            "`wenlan pages delete <PAGE>` deletes a page; `wenlan memories forget <ID>` forgets a memory."
        }
        "disconnect" => {
            "remove the `wenlan` entry in that AI tool's own MCP settings, for example `claude mcp remove wenlan`."
        }
        _ => return None,
    })
}

/// The tip for a name in [`instead_of`], typed as the command itself.
fn with_tip_instead(mut error: clap::Error, commands: &clap::Command) -> clap::Error {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    // `wenlan pages show Trip`, or a title of several words with no quotes.
    let after_a_title = matches!(
        error.get(ContextKind::PriorArg),
        Some(ContextValue::String(prior)) if prior == "[QUERY]"
    );
    if error.kind() == ErrorKind::ArgumentConflict
        && after_a_title
        && error.get(ContextKind::InvalidSubcommand).is_some()
        // On Windows the usage names `wenlan.exe`.
        && error
            .to_string()
            .replace("wenlan.exe", "wenlan")
            .contains("Usage: wenlan pages")
    {
        error.insert(
            ContextKind::Suggested,
            ContextValue::StyledStrs(vec![
                "`wenlan pages <TITLE>` opens a page; put quotes around a title of several words."
                    .into(),
            ]),
        );
        return error;
    }
    let Some(ContextValue::String(name)) = error.get(ContextKind::InvalidSubcommand) else {
        return error;
    };
    let under = std::env::args()
        .skip(1)
        .take_while(|arg| arg != name)
        .find(|arg| commands.find_subcommand(arg).is_some());
    let tip = match under.as_deref() {
        None => instead_of(name).map(str::to_string),
        // These list with no further word.
        Some(command @ ("memories" | "rules" | "backup")) if matches!(name.as_str(), "list" | "ls") => {
            Some(format!("`wenlan {command}` lists them."))
        }
        Some("backup") => Some(
            "`wenlan backup` lists the daily backups; Wenlan makes them by itself. `wenlan backup restore <BACKUP>` goes back to one.".into(),
        ),
        Some(_) => None,
    };
    let Some(tip) = tip else {
        return error;
    };
    error.remove(ContextKind::SuggestedSubcommand);
    error.insert(
        ContextKind::Suggested,
        ContextValue::StyledStrs(vec![tip.into()]),
    );
    error
}

// Keep Clap parsing off the stack frame used to poll command dispatch.
fn parse_cli() -> anyhow::Result<Option<Cli>> {
    let cmd = Cli::command();
    // `wenlan help all`: every group, full descriptions and the options.
    let wants_all = std::env::args()
        .skip(1)
        .eq(["help", "all"].map(String::from));
    if wants_all {
        let template = grouped_help_template(&cmd, true);
        cmd.help_template(template).print_help()?;
        return Ok(None);
    }
    let template = grouped_help_template(&cmd, false);
    let hidden: Vec<String> = cmd
        .get_subcommands()
        .filter(|sub| sub.is_hide_set())
        .flat_map(|sub| std::iter::once(sub.get_name()).chain(sub.get_all_aliases()))
        .map(str::to_owned)
        .collect();
    let matches = cmd
        .clone()
        // One sentence of it: the short help fits a small window.
        .about("Tell one agent, and the others know it.")
        .help_template(template)
        .try_get_matches()
        .unwrap_or_else(|error| with_tip_instead(without_hidden_tips(error, &hidden), &cmd).exit());
    Ok(Some(
        Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit()),
    ))
}

/// The one Space `WENLAN_SPACE` limits this terminal to.
fn strict_space() -> Option<String> {
    std::env::var("WENLAN_SPACE")
        .ok()
        .map(|space| space.trim().to_string())
        .filter(|space| !space.is_empty())
}

/// `wenlan doctor | head` closes the pipe before everything is printed. That
/// is the reader having enough, not a crash to report.
fn stop_quietly_on_a_closed_pipe() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let said = panic.payload().downcast_ref::<String>();
        if said.is_some_and(|said| {
            said.starts_with("failed printing to stdout")
                // Unix, then the two Windows codes for a closed pipe.
                && ["(os error 32)", "(os error 109)", "(os error 232)"]
                    .iter()
                    .any(|code| said.contains(code))
        }) {
            // The code a shell gives a program the closed pipe ended.
            std::process::exit(141);
        }
        report(panic);
    }));
}

fn main() -> anyhow::Result<ExitCode> {
    wenlan_types::this_computer::is_reached_without_a_proxy();
    stop_quietly_on_a_closed_pipe();
    // Debug clap derive builders nest and grow with every subcommand
    // (measured 2026-11 on macOS debug: Commands::augment_subcommands 446 KB,
    // TeamCmd 315 KB, Cli::augment_args 61 KB; `--version` alone ~0.9 MiB).
    // The Windows main thread has only 1 MiB, so run on an 8 MiB thread.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(async {
                    match parse_cli()? {
                        Some(cli) => Box::pin(dispatch(cli)).await,
                        None => Ok(ExitCode::SUCCESS),
                    }
                })
                .or_else(|error| {
                    match client::plain_line(&error, &client::origin_host_from_env()) {
                        // Not running, or a full disk: one plain line, never
                        // the system's own error.
                        Some(line) => {
                            eprintln!("Error: {line}");
                            Ok(ExitCode::FAILURE)
                        }
                        None => Err(client::for_a_person(
                            error,
                            std::io::IsTerminal::is_terminal(&std::io::stderr()),
                        )),
                    }
                })
        })?
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

async fn dispatch(cli: Cli) -> anyhow::Result<ExitCode> {
    if cli.all_spaces && matches!(&cli.command, Commands::Brief(_)) {
        anyhow::bail!("Brief is owned by one Space; --all-spaces is not supported");
    }
    if matches!(&cli.command, Commands::Wiki { command } if command.is_offline()) {
        let (format, quiet) = (cli.format.resolve(), cli.quiet);
        if cli.space.is_some() || cli.all_spaces {
            anyhow::bail!("--space/--all-spaces are not supported by this command");
        }
        return match cli.command {
            Commands::Wiki {
                command: commands::wiki::WikiCommand::Refresh(args),
            } => Ok(if commands::wiki_refresh::refresh(args, format, quiet)? {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }),
            Commands::Wiki {
                command: commands::wiki::WikiCommand::Workflow(args),
            } => {
                commands::wiki_refresh::workflow(args, quiet)?;
                Ok(ExitCode::SUCCESS)
            }
            _ => unreachable!("only offline wiki commands get here"),
        };
    }
    let environment_agent = std::env::var("WENLAN_AGENT_NAME").ok();
    let agent_name = resolve_agent_name(cli.agent_name.as_deref(), environment_agent.as_deref());
    client::set_run_agent(agent_name.as_deref());
    client::set_run_session(
        wenlan_types::session_context::resolve_session_from_env(cli.session.as_deref()).session,
    );
    if let Commands::Rules {
        command: Some(commands::skills::RulesCmd::Personal(command)),
    } = &cli.command
    {
        if cli.space.is_some() || cli.all_spaces {
            anyhow::bail!("Personal rules do not take --space or --all-spaces");
        }
        commands::rulesync::run_personal_rules(
            command,
            matches!(cli.format, OutputFormat::Json),
            agent_name.as_deref(),
            cli.session.as_deref(),
        )
        .await?;
        return Ok(ExitCode::SUCCESS);
    }
    // A personal adoption preview reads only the tool files. It does not look
    // up a Space, build a daemon client or recover a stopped daemon.
    if let Commands::Rules {
        command: Some(commands::skills::RulesCmd::Setup(command)),
    } = &cli.command
    {
        if cli.space.is_some() || cli.all_spaces {
            anyhow::bail!("Personal rules setup does not take --space or --all-spaces");
        }
        if std::env::var_os("WENLAN_SPACE")
            .is_some_and(|space| !space.to_string_lossy().trim().is_empty())
        {
            anyhow::bail!("WENLAN_SPACE limits this terminal to one Space. Run personal rules setup without WENLAN_SPACE.");
        }
        commands::rulesync::run(
            command,
            cli.format.resolve(),
            cli.quiet,
            agent_name.as_deref(),
            cli.session.as_deref(),
        )
        .await?;
        return Ok(ExitCode::SUCCESS);
    }
    // The person's own `wenlan memories confirm` in their terminal is their
    // yes, as on the memory's card in the Wenlan app. Through the
    // `confirm_memory` tool it would be an AI tool's confirm and be refused.
    // With no AI tool named and the Wenlan on this computer, the only thing
    // missing can be the terminal; a refusal then says so.
    let mut confirm_found_no_terminal = false;
    if let Commands::Memories {
        action: Some(commands::page_tools::MemoryAction::Confirm { id }),
        ..
    } = &cli.command
    {
        use std::io::IsTerminal;
        let session =
            wenlan_types::session_context::resolve_session_from_env(cli.session.as_deref());
        let has_ai_identity = agent_name.is_some()
            || session.session.is_some()
            || commands::page_tools::in_an_ai_tools_shell();
        // A daemon on another computer has no person key to check, so the
        // command stays an AI tool's confirm there.
        let local = client::WenlanClient::for_local_rules_with_identity(None, None).ok();
        if let Some(client) = local.filter(|_| !has_ai_identity) {
            if commands::page_tools::confirm_is_the_persons(
                has_ai_identity,
                std::io::stdin().is_terminal(),
                std::io::stdout().is_terminal(),
            ) {
                let result = commands::page_tools::confirm_memory_as_person(
                    &client,
                    id,
                    &mut std::io::stdin().lock(),
                    &mut std::io::stdout(),
                )
                .await?;
                commands::page_tools::show_person_confirm(
                    cli.format.resolve(),
                    cli.quiet,
                    id,
                    &result,
                    &mut std::io::stdout(),
                    &mut std::io::stderr(),
                )?;
                return Ok(if result.confirmed {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                });
            }
            confirm_found_no_terminal = true;
        }
    }
    // The person's own `wenlan pages delete` and `delete-folder` may archive
    // pages they wrote; an AI tool's, through the tool below, may not. Nor may `--yes`:
    // it asks nobody, so it is not the person's yes.
    if let Commands::Pages {
        action:
            Some(commands::pages::PagesAction::Tool(
                action @ (commands::page_tools::PageToolAction::DeleteFolder { yes, .. }
                | commands::page_tools::PageToolAction::Delete { yes, .. }),
            )),
        ..
    } = &cli.command
    {
        use std::io::IsTerminal;
        let session =
            wenlan_types::session_context::resolve_session_from_env(cli.session.as_deref());
        let person = commands::page_tools::confirm_is_the_persons(
            agent_name.is_some() || session.session.is_some(),
            std::io::stdin().is_terminal(),
            std::io::stdout().is_terminal(),
        );
        if let Some(client) = client::WenlanClient::for_local_rules_with_identity(None, None)
            .ok()
            .filter(|_| {
                person
                    && !*yes
                    && cli.space.is_none()
                    && !cli.all_spaces
                    && strict_space().is_none()
            })
        {
            commands::page_tools::delete_as_person(
                &client,
                action,
                cli.format.resolve(),
                cli.quiet,
            )
            .await?;
            return Ok(ExitCode::SUCCESS);
        }
    }
    // Fix now from the terminal is the person's own act: the Wenlan on this
    // computer, no Space, no AI tool, no AI session, and a terminal they type
    // in, so an AI tool's shell that names no tool is refused too.
    if let Commands::Fix { page, text, note } = &cli.command {
        use std::io::IsTerminal;
        if !client::WenlanClient::from_env().is_local() {
            anyhow::bail!("`wenlan fix` works only with the Wenlan on this computer. Run it there, or clear WENLAN_HOST.");
        }
        if cli.space.is_some() || cli.all_spaces || strict_space().is_some() {
            anyhow::bail!("`wenlan fix` works on your own pages, not one Space's. Run it without --space or WENLAN_SPACE.");
        }
        let session =
            wenlan_types::session_context::resolve_session_from_env(cli.session.as_deref()).session;
        let ai = agent_name.is_some()
            || session.is_some()
            || commands::page_tools::in_an_ai_tools_shell();
        if !commands::page_tools::confirm_is_the_persons(
            ai,
            std::io::stdin().is_terminal(),
            std::io::stdout().is_terminal(),
        ) {
            anyhow::bail!(if ai {
                format!(
                    "{}{}",
                    commands::fix::NOT_THE_PERSON,
                    commands::page_tools::opened_by_an_ai_tool()
                )
            } else {
                commands::fix::NOT_A_TERMINAL.to_string()
            });
        }
        let client = client::WenlanClient::for_local_rules_with_identity(None, None)?;
        let said = commands::fix::run(&client, page, text, note, cli.format.resolve()).await?;
        if !cli.quiet {
            println!("{said}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    // Forgetting a memory the daemon does not know is said before any question.
    if let Commands::Memories {
        action: Some(commands::page_tools::MemoryAction::Forget { id, .. }),
        ..
    } = &cli.command
    {
        let has_ai_identity = agent_name.is_some();
        if let Some(client) = client::WenlanClient::for_local_rules_with_identity(None, None)
            .ok()
            .filter(|_| !has_ai_identity)
        {
            if !commands::page_tools::memory_is_known(&client, id).await {
                eprintln!("Memory {id} not found. `wenlan memories` lists the ids.");
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    let resolved_session =
        wenlan_types::session_context::resolve_session_from_env(cli.session.as_deref());
    for warning in &resolved_session.warnings {
        eprintln!("wenlan: {warning}");
    }
    let session = resolved_session.session;
    // Commands that are an MCP tool under a CLI name go through `wenlan-mcp`,
    // not the daemon client below, so they behave as they do in an AI tool.
    let tool_backed = matches!(
        &cli.command,
        Commands::Tool { .. }
            | Commands::Follow(_)
            | Commands::Unfollow(_)
            | Commands::Follows(_)
            | Commands::Pages {
                action: Some(commands::pages::PagesAction::Tool(_)),
                ..
            }
            | Commands::Memories {
                action: Some(_),
                ..
            }
            | Commands::Sources {
                command: commands::ingest::SourcesCommand::Read(_)
            }
    );
    if tool_backed
        && !matches!(
            &cli.command,
            Commands::Memories {
                action: Some(commands::page_tools::MemoryAction::Decide),
                ..
            }
        )
    {
        if cli.all_spaces {
            anyhow::bail!(
                "--all-spaces is not supported by this command; name one Space with --space"
            );
        }
        let caller = commands::tool::Caller {
            host: std::env::var("WENLAN_HOST")
                .ok()
                .filter(|host| !host.is_empty()),
            agent_name,
            space: cli.space.clone(),
            session,
        };
        let (format, quiet) = (cli.format.resolve(), cli.quiet);
        let ok = match cli.command {
            Commands::Tool { cmd } => commands::tool::run(cmd, &caller, format, quiet)?,
            Commands::Follow(args) => {
                commands::follow::run_follow(args, &caller, format, quiet)?;
                true
            }
            Commands::Unfollow(args) => {
                commands::follow::run_unfollow(args, &caller, format, quiet)?;
                true
            }
            Commands::Follows(args) => {
                commands::follow::run_follows(args, &caller, format, quiet)?;
                true
            }
            Commands::Pages {
                action: Some(commands::pages::PagesAction::Tool(action)),
                ..
            } => {
                commands::page_tools::run_pages(action, &caller, format, quiet)?;
                true
            }
            Commands::Memories {
                action: Some(action),
                ..
            } => {
                let confirms = matches!(action, commands::page_tools::MemoryAction::Confirm { .. });
                commands::page_tools::run_memories(action, &caller, format, quiet).map_err(
                    |error| {
                        let opened = commands::page_tools::opened_by_an_ai_tool();
                        if confirms
                            && !opened.is_empty()
                            && error.to_string().contains("confirm_needs_person")
                        {
                            return anyhow::anyhow!("{error:#}{opened}");
                        }
                        if confirm_found_no_terminal {
                            commands::page_tools::no_terminal_note(error)
                        } else {
                            error
                        }
                    },
                )?;
                true
            }
            Commands::Sources {
                command: commands::ingest::SourcesCommand::Read(args),
            } => {
                commands::page_tools::run_read_source(args, &caller, format, quiet)?;
                true
            }
            _ => unreachable!("matched above"),
        };
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    let recovery_enabled = !matches!(
        &cli.command,
        Commands::Status
            | Commands::Start { .. }
            | Commands::Stop
            | Commands::Open { .. }
            | Commands::Background { .. }
            | Commands::Icon { .. }
            | Commands::Restart
            | Commands::Backup { .. }
            | Commands::Connect(_)
            | Commands::Login(_)
    );
    let project_rules = match &cli.command {
        Commands::Wiki { command } if command.is_project_rules() => Some(command),
        _ => None,
    };
    let rules_checkout = project_rules.is_some_and(commands::wiki::WikiCommand::is_rules_checkout);
    let base_client = if let Some(command) = project_rules {
        if cli.all_spaces {
            anyhow::bail!("Repository rule proposals belong to one Space. Use --space <Space>.");
        }
        if rules_checkout
            && (cli.space.is_some()
                || std::env::var_os("WENLAN_SPACE")
                    .is_some_and(|space| !space.to_string_lossy().trim().is_empty()))
        {
            anyhow::bail!("The checkout selects its own readable project layers. Run without --space or WENLAN_SPACE.");
        }
        command.require_project_rules_caller(agent_name.is_some() || session.is_some())?;
        client::WenlanClient::for_local_rules()?
    } else if let Commands::Team {
        cmd: commands::team::TeamCmd::Rules { command },
    } = &cli.command
    {
        // `propose`, `share`, `unshare` and `offer --space` name the Rules
        // page itself; no other team Rules command reads or writes one Space.
        if cli.all_spaces || (cli.space.is_some() && !command.names_a_space()) {
            anyhow::bail!("--space/--all-spaces are not supported by this command");
        }
        if std::env::var_os("WENLAN_SPACE")
            .is_some_and(|space| !space.to_string_lossy().trim().is_empty())
        {
            anyhow::bail!(
                "The team's Rules are reviewed outside one Space. Run without WENLAN_SPACE."
            );
        }
        command.require_person(
            agent_name.is_some()
                || session.is_some()
                || (!command.changes_nothing_yet() && commands::page_tools::in_an_ai_tools_shell()),
        )?;
        if command.open_to_ai_tools() {
            // An AI tool's offer goes as their AI tool, never as the person.
            client::WenlanClient::for_local_rules_with_identity(
                agent_name.as_deref(),
                session.as_ref(),
            )?
        } else {
            client::WenlanClient::for_local_rules()?
        }
    } else if let Commands::Team {
        cmd: commands::team::TeamCmd::Skills { command },
    } = &cli.command
    {
        // Only `share --space NAME` names a team Space.
        let names_a_space = matches!(
            command,
            commands::team::skills::TeamSkillsCmd::Share { space: Some(_), .. }
        );
        if cli.all_spaces || (cli.space.is_some() && !names_a_space) {
            anyhow::bail!("--space/--all-spaces are not supported by this command");
        }
        if std::env::var_os("WENLAN_SPACE")
            .is_some_and(|space| !space.to_string_lossy().trim().is_empty())
        {
            anyhow::bail!(
                "The team's skills are shared outside one Space. Run without WENLAN_SPACE."
            );
        }
        command.require_person(
            agent_name.is_some()
                || session.is_some()
                || (!command.changes_nothing_yet() && commands::page_tools::in_an_ai_tools_shell()),
        )?;
        if command.open_to_ai_tools() {
            // An AI tool's offer goes as their AI tool, never as the person.
            client::WenlanClient::for_local_rules_with_identity(
                agent_name.as_deref(),
                session.as_ref(),
            )?
        } else {
            client::WenlanClient::for_local_rules()?
        }
    } else {
        client::WenlanClient::from_env_with_context(agent_name.as_deref(), None)?
            .with_session(session.clone())?
            .with_recovery(recovery_enabled)
    };
    let is_brief_update = matches!(
        &cli.command,
        Commands::Brief(args) if args.is_update()
    ) || matches!(&cli.command, Commands::Handoff(_));
    let is_outbox = matches!(&cli.command, Commands::Outbox { .. });
    // A rule for every Space, and the removal of a rule by its id, are not
    // for the Space this folder or the default points at: they carry a
    // Space only when `WENLAN_SPACE` limits this terminal to one, and then
    // the daemon holds them to it (UX-SKILL-14).
    let is_rule_beyond_one_space = matches!(
        &cli.command,
        Commands::Rules {
            command: Some(
                commands::skills::RulesCmd::Add {
                    every_space: true,
                    ..
                } | commands::skills::RulesCmd::Remove { .. }
            ),
        }
    );
    let operation = match &cli.command {
        Commands::Wiki { .. } if rules_checkout => None,
        Commands::Rules { .. } if is_rule_beyond_one_space => None,
        Commands::Recall { .. } | Commands::Memories { .. } | Commands::Rules { .. } => {
            Some(CliSpaceOperation::Read)
        }
        Commands::Brief(args) if !args.is_update() => Some(CliSpaceOperation::Read),
        Commands::Capture { .. } | Commands::Wiki { .. } => Some(CliSpaceOperation::Write),
        _ => None,
    };
    let is_lint = matches!(&cli.command, Commands::Lint { .. });
    let is_export = matches!(&cli.command, Commands::Export { .. });
    // `sources add` (a folder, a file or an OKF bundle) and `sources save`
    // each write into one Space.
    let writes_one_space = matches!(
        &cli.command,
        Commands::Sources {
            command: commands::ingest::SourcesCommand::Add { .. }
                | commands::ingest::SourcesCommand::Save { .. }
        }
    );
    if let Commands::Memories {
        project: Some(_), ..
    }
    | Commands::Memories {
        by_project: true, ..
    } = &cli.command
    {
        let strict_space =
            std::env::var("WENLAN_SPACE").is_ok_and(|space| !space.trim().is_empty());
        if cli.space.is_some() || strict_space {
            anyhow::bail!(
                "Projects are read across every Space. Run without --space or WENLAN_SPACE."
            );
        }
        if agent_name.is_some() || session.is_some() {
            anyhow::bail!("Only you can read memories by project. Run this in your own terminal, outside an AI tool.");
        }
        if !base_client.is_local() {
            anyhow::bail!("WENLAN_HOST points at another computer, and projects can only be read on the computer Wenlan runs on. Run this there, or clear WENLAN_HOST to read the ones on this computer.");
        }
    }
    let mut effective_cli_space = cli.space.clone();
    // What the folder says about the Space, for `capture` and `recall`.
    let mut folder = commands::store::Folder::Settled;
    let client = if is_outbox {
        if cli.space.is_some() || cli.all_spaces {
            anyhow::bail!("--space/--all-spaces are not supported by outbox commands");
        }
        effective_cli_space = None;
        base_client
    } else if is_rule_beyond_one_space {
        let strict_space = std::env::var("WENLAN_SPACE")
            .ok()
            .map(|space| space.trim().to_string())
            .filter(|space| !space.is_empty());
        let every_space = matches!(
            &cli.command,
            Commands::Rules {
                command: Some(commands::skills::RulesCmd::Add { .. })
            }
        );
        commands::skills::refuse_rule_beyond_one_space(
            every_space,
            strict_space.as_deref(),
            cli.space.as_deref(),
            cli.all_spaces,
        )?;
        effective_cli_space = strict_space;
        client::WenlanClient::from_env_with_context(
            agent_name.as_deref(),
            effective_cli_space.as_deref(),
        )?
        .with_session(session.clone())?
        .with_recovery(recovery_enabled)
    } else if let Some(operation) = operation {
        let context = match base_client.list_spaces().await {
            Ok(spaces) => {
                let registered = spaces.into_iter().map(|space| space.name).collect();
                let context = resolve_cli_space(
                    cli.space.clone(),
                    cli.all_spaces,
                    std::env::current_dir().ok(),
                    operation,
                    &registered,
                )?;
                match context.source {
                    CliSpaceSource::Unscoped => folder = commands::store::Folder::NoSpace,
                    CliSpaceSource::CwdConfig | CliSpaceSource::CwdRepo => {
                        folder = commands::store::Folder::Picked
                    }
                    _ => {}
                }
                context
            }
            Err(error)
                if matches!(&cli.command, Commands::Capture { .. })
                    && base_client.is_local()
                    && wenlan_cli::outbox::is_daemon_unreachable(&error) =>
            {
                if cli.all_spaces {
                    anyhow::bail!("--all-spaces is valid only for read commands");
                }
                let context = resolve_cli_space_offline(
                    cli.space.clone(),
                    cli.all_spaces,
                    std::env::current_dir().ok(),
                    operation,
                )?;
                if context.source == CliSpaceSource::CwdRepo {
                    folder = commands::store::Folder::Unchecked;
                } else if let Some(space) = context.space.as_deref() {
                    let mapped = context.source == CliSpaceSource::CwdConfig;
                    if mapped {
                        folder = commands::store::Folder::Picked;
                    }
                    // A preference does not go to the folder's Space.
                    let to_none = mapped
                        && matches!(&cli.command, Commands::Capture { memory_type, .. } if wenlan_types::memory::about_the_person(memory_type.as_deref()));
                    if !to_none {
                        eprintln!(
                        "wenlan: Wenlan is not running; saved locally for Space '{space}' and will sync when it starts"
                    );
                    }
                }
                context
            }
            Err(error) => return Err(error),
        };
        effective_cli_space = context.space.clone();
        if project_rules.is_some() {
            // These person-only requests identify the Space in the path. Keep
            // the direct local connection and leave daemon recovery disabled.
            base_client
        } else {
            client::WenlanClient::from_env_with_context(
                agent_name.as_deref(),
                context.space.as_deref(),
            )?
            .with_session(session.clone())?
            .with_recovery(recovery_enabled)
        }
    } else if is_brief_update {
        let strict_space = std::env::var("WENLAN_SPACE").ok();
        effective_cli_space =
            resolve_native_read_space(strict_space.as_deref(), cli.space.as_deref(), false)?;
        client::WenlanClient::from_env_with_context(
            agent_name.as_deref(),
            effective_cli_space.as_deref(),
        )?
        .with_session(session.clone())?
        .with_recovery(recovery_enabled)
    } else if is_export || matches!(&cli.command, Commands::Pages { action: None, .. }) {
        // Native file reads default to the whole library. A strict pin wins
        // over any flag, including on the page and source requests for --print.
        let strict_space = std::env::var("WENLAN_SPACE").ok();
        effective_cli_space = resolve_native_read_space(
            strict_space.as_deref(),
            cli.space.as_deref(),
            cli.all_spaces,
        )?;
        client::WenlanClient::from_env_with_context(
            agent_name.as_deref(),
            effective_cli_space.as_deref(),
        )?
        .with_session(session.clone())?
        .with_recovery(recovery_enabled)
    } else if writes_one_space {
        // An added or saved source writes into one Space: `--space X` or a
        // strict `WENLAN_SPACE` pin picks it. Otherwise an OKF bundle or a
        // saved document goes to the daemon's default Space and a folder's
        // pages stay unfiled.
        if cli.all_spaces {
            anyhow::bail!("--all-spaces is valid only for read commands");
        }
        let strict_space = std::env::var("WENLAN_SPACE").ok();
        effective_cli_space =
            resolve_native_read_space(strict_space.as_deref(), cli.space.as_deref(), false)?;
        // `sources save` names a `--space` in its request, so that only
        // `WENLAN_SPACE` limits what it may replace.
        let save_with_space_flag = strict_space.is_none_or(|space| space.trim().is_empty())
            && matches!(
                &cli.command,
                Commands::Sources {
                    command: commands::ingest::SourcesCommand::Save { .. }
                }
            );
        client::WenlanClient::from_env_with_context(
            agent_name.as_deref(),
            effective_cli_space
                .as_deref()
                .filter(|_| !save_with_space_flag),
        )?
        .with_session(session.clone())?
        .with_recovery(recovery_enabled)
    } else if is_lint {
        let strict_space = std::env::var("WENLAN_SPACE").ok();
        effective_cli_space = resolve_native_read_space(
            strict_space.as_deref(),
            cli.space.as_deref(),
            cli.all_spaces,
        )?;
        base_client
    } else {
        let team_rules = matches!(
            &cli.command,
            Commands::Team {
                cmd: commands::team::TeamCmd::Rules { .. } | commands::team::TeamCmd::Skills { .. }
            }
        );
        if !team_rules && (cli.space.is_some() || cli.all_spaces) {
            anyhow::bail!("--space/--all-spaces are not supported by this command");
        }
        match (strict_space(), &cli.command) {
            // These read rules, skills and pages of every Space at once.
            (Some(_), Commands::Activity { .. } | Commands::Undo { .. }) => anyhow::bail!(
                "WENLAN_SPACE limits this terminal to one Space. Run `wenlan activity` and `wenlan undo` without WENLAN_SPACE."
            ),
            // The daemon holds these requests to the Space they carry.
            (
                Some(space),
                Commands::Curate { .. }
                | Commands::Entities { .. }
                | Commands::Pages { .. }
                | Commands::Sources {
                    command: commands::ingest::SourcesCommand::List
                        | commands::ingest::SourcesCommand::Remove { .. },
                },
            ) => client::WenlanClient::from_env_with_context(agent_name.as_deref(), Some(&space))?
                .with_session(session.clone())?
                .with_recovery(recovery_enabled),
            _ => base_client,
        }
    };
    if matches!(
        &cli.command,
        Commands::Memories {
            action: Some(commands::page_tools::MemoryAction::Decide),
            ..
        }
    ) {
        use std::io::IsTerminal;
        let person = commands::page_tools::confirm_is_the_persons(
            agent_name.is_some() || session.is_some(),
            std::io::stdin().is_terminal(),
            std::io::stdout().is_terminal(),
        );
        if person && !client.is_local() {
            anyhow::bail!("Decide from your own terminal on this computer.");
        }
        commands::page_tools::decide_memories(
            &client,
            person,
            &mut std::io::stdin().lock(),
            &mut std::io::stdout(),
        )
        .await?;
        return Ok(ExitCode::SUCCESS);
    }
    // Resolve Auto once based on stdout TTY state. Subcommands receive Json or Table only.
    let format = cli.format.resolve();
    match cli.command {
        Commands::Status => return commands::status::run(&client, format, cli.quiet).await,
        Commands::Undo { code, find, limit } => {
            let caller = commands::tool::Caller {
                host: std::env::var("WENLAN_HOST")
                    .ok()
                    .filter(|host| !host.is_empty()),
                agent_name,
                space: None,
                session: session.clone(),
            };
            commands::undo::run(
                &client,
                &caller,
                session.as_ref(),
                code.as_deref(),
                find.as_deref(),
                limit,
                format,
                cli.quiet,
            )
            .await?
        }
        Commands::Activity { days, kind } => {
            commands::activity::run(
                &client,
                agent_name.as_deref(),
                session.as_ref(),
                days,
                kind,
                format,
                cli.quiet,
            )
            .await?
        }
        Commands::Open {
            target,
            default: Some(default),
        } => {
            debug_assert!(target.is_none(), "clap keeps --default and --target apart");
            commands::web::run_default(&client, default, format, cli.quiet).await?
        }
        Commands::Open {
            target,
            default: None,
        } => commands::web::run(&client, target.as_ref()).await?,
        Commands::Setup {
            basic,
            model,
            anthropic_api_key_env,
            yes,
            details,
            keep_rule,
            config_only,
            finish,
        } => {
            commands::setup::run_setup(
                &client,
                commands::setup::SetupArgs {
                    basic,
                    model,
                    anthropic_api_key_env,
                    yes,
                    details,
                    keep_rule,
                    person: agent_name.is_none()
                        && session.is_none()
                        && !commands::page_tools::in_an_ai_tools_shell(),
                    config_only,
                    finish,
                    quiet: cli.quiet,
                    agent_name: agent_name.clone(),
                    explicit_session: cli.session.clone(),
                    // Setup talks in sentences, also when an AI tool reads it
                    // through a pipe; JSON only when asked for.
                    format: match cli.format {
                        OutputFormat::Auto => crate::output::ResolvedFormat::Table,
                        _ => format,
                    },
                },
            )
            .await?
        }
        Commands::Init => {
            commands::init::run(
                &client,
                format,
                cli.quiet,
                agent_name.as_deref(),
                cli.session.as_deref(),
            )
            .await?
        }
        Commands::Account { command } => {
            commands::account::run(&client, command, format, cli.quiet).await?
        }
        Commands::Github { command } => {
            commands::github::run(&client, command, format, cli.quiet).await?
        }
        Commands::Backup { command } => commands::backup::run(command, format, cli.quiet).await?,
        Commands::Start { no_menubar } => commands::service::start(no_menubar, cli.quiet).await?,
        Commands::Stop => {
            commands::service::run_background(commands::service::BackgroundCommand::Off, cli.quiet)
                .await?
        }
        Commands::Background { command } => {
            commands::service::run_background(command, cli.quiet).await?
        }
        Commands::Icon { command } => commands::icon::run_icon(command)?,
        Commands::Restart => commands::service::restart().await?,
        Commands::Tool { .. }
        | Commands::Follow(_)
        | Commands::Unfollow(_)
        | Commands::Follows(_)
        | Commands::Fix { .. } => {
            unreachable!("tool commands and fix return before a daemon client is made")
        }
        Commands::Doctor { repair } => commands::setup::run_doctor(repair).await?,
        Commands::Lint {
            profile,
            allow_external,
            agent_assist,
            agent_submission,
        } => {
            return Ok(commands::lint::run(
                &client,
                format,
                cli.quiet,
                profile,
                effective_cli_space,
                allow_external,
                agent_assist,
                agent_submission,
            )
            .await)
        }
        Commands::Models { command } => commands::setup::run_model(command).await?,
        Commands::Keys { command } => commands::setup::run_key(command).await?,
        Commands::Steep { command } => {
            commands::setup::run_enrichment(&client, command, format).await?
        }
        Commands::Connect(args) => {
            if let Err(error) = commands::mcp::run_connect(
                &client,
                args,
                cli.quiet,
                !cli.quiet,
                agent_name.as_deref(),
                cli.session.as_deref(),
            )
            .await
            {
                // A missing tool is one plain line, not an error chain.
                if let Some(missing) = error.downcast_ref::<commands::mcp::ToolNotFound>() {
                    eprintln!("wenlan: {missing}");
                    return Ok(ExitCode::FAILURE);
                }
                return Err(error);
            }
        }
        Commands::Recall { query, limit } => {
            let folder_picked = folder == commands::store::Folder::Picked;
            commands::recall::run(
                &client,
                format,
                cli.quiet,
                query.join(" "),
                limit,
                folder_picked,
            )
            .await?
        }
        Commands::Rules { command } => {
            commands::skills::run_rules(&client, format, cli.quiet, command).await?
        }
        Commands::Skills { command } => {
            commands::skills::run_skills(&client, format, cli.quiet, command).await?
        }
        Commands::Brief(args) => {
            commands::brief::run(
                &client,
                format,
                cli.quiet,
                args,
                effective_cli_space,
                agent_name.as_deref(),
            )
            .await?
        }
        Commands::Handoff(args) => {
            commands::handoff::run(
                &client,
                format,
                cli.quiet,
                args,
                effective_cli_space.as_deref(),
            )
            .await?
        }
        Commands::Pages {
            action: Some(action),
            ..
        } => commands::pages::run_action(&client, format, cli.quiet, action).await?,
        Commands::Pages {
            action: None,
            query,
            limit,
            resolve_id,
            print,
        } => {
            commands::pages::run(&client, format, cli.quiet, query, limit, resolve_id, print)
                .await?
        }
        Commands::Sources { command } => {
            // `--space` says where a new source goes. Only `WENLAN_SPACE` is a
            // limit, so without it a source added before is found and read in
            // whichever Space it is.
            let registered = match strict_space() {
                Some(_) => None,
                None => Some(
                    client::WenlanClient::from_env_with_context(agent_name.as_deref(), None)?
                        .with_session(session.clone())?
                        .with_recovery(recovery_enabled),
                ),
            };
            commands::ingest::run_sources(
                &client,
                registered.as_ref().unwrap_or(&client),
                format,
                cli.quiet,
                command,
                effective_cli_space.as_deref(),
            )
            .await?
        }
        Commands::Capture {
            text,
            file,
            memory_type,
        } => {
            commands::store::run(
                &client,
                format,
                cli.quiet,
                text,
                file,
                memory_type,
                effective_cli_space,
                agent_name.as_deref(),
                folder,
            )
            .await?
        }
        Commands::Memories {
            by_project: true, ..
        } => commands::list::run_by_project(&client, format, cli.quiet).await?,
        Commands::Memories {
            topics: true,
            project: Some(project),
            ..
        } => commands::list::run_topics(&client, format, cli.quiet, &project).await?,
        Commands::Memories {
            sort_topics: true,
            project: Some(project),
            ..
        } => commands::list::run_sort_topics(&client, format, cli.quiet, &project).await?,
        Commands::Memories {
            action: _,
            limit,
            memory_type,
            pending,
            held,
            project,
            topic,
            topics: _,
            sort_topics: _,
            by_project: false,
        } => {
            commands::list::run(
                &client,
                format,
                cli.quiet,
                limit,
                memory_type,
                pending,
                held,
                project,
                topic,
            )
            .await?
        }
        Commands::Curate { action } => {
            commands::curate::run(&client, format, cli.quiet, action).await?
        }
        Commands::AboutYou { cmd } => {
            commands::about_you::run(&client, format, cli.quiet, cmd).await?
        }
        Commands::Agents { cmd } => commands::agents::run(&client, format, cli.quiet, cmd).await?,
        Commands::Spaces { cmd } => {
            commands::space::run(&client, format, cli.quiet, strict_space().as_deref(), cmd).await?
        }
        Commands::Team { cmd } => commands::team::run(&client, format, cli.quiet, cmd).await?,
        Commands::Login(args) => commands::login::run(args, cli.quiet).await?,
        Commands::Outbox { command } => {
            commands::outbox::run(&client, format, cli.quiet, command).await?
        }
        Commands::Entities { cmd } => {
            commands::entities::run(&client, format, cli.quiet, cmd).await?
        }
        Commands::Wiki { command } => {
            commands::wiki::run(
                &client,
                format,
                cli.quiet,
                effective_cli_space.as_deref(),
                agent_name.as_deref(),
                cli.session.as_deref(),
                command,
            )
            .await?
        }
        Commands::Export { command } => {
            commands::export::run(&client, format, cli.quiet, command).await?
        }
        Commands::Sweep => commands::sweep::run(&client, format, cli.quiet).await?,
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod cli_reference;

#[cfg(test)]
mod catalog_tests {
    use super::Cli;
    use clap::CommandFactory;
    use std::collections::BTreeSet;

    #[test]
    fn open_target_is_validated_by_clap() {
        use crate::Commands;
        use clap::Parser;
        use wenlan_core::browser_open::OpenTarget;
        let cli = Cli::try_parse_from(["wenlan", "open", "--target", "page/abc-1"]).unwrap();
        assert!(
            matches!(cli.command, Commands::Open { target: Some(OpenTarget::Page(ref id)), default: None } if id == "abc-1")
        );
        let cli = Cli::try_parse_from(["wenlan", "open", "--target", "rule/my rule"]).unwrap();
        assert!(
            matches!(cli.command, Commands::Open { target: Some(OpenTarget::Rule(ref key)), default: None } if key == "my rule")
        );
        for invalid in ["page/", "page/a/b", "unknown"] {
            assert!(Cli::try_parse_from(["wenlan", "open", "--target", invalid]).is_err());
        }
        assert!(matches!(
            Cli::try_parse_from(["wenlan", "open"]).unwrap().command,
            Commands::Open {
                target: None,
                default: None
            }
        ));
    }

    /// `wenlan open --default <where>` only saves the setting, so it cannot be
    /// combined with a page to open.
    #[test]
    fn open_default_takes_a_place_and_refuses_a_target() {
        use crate::commands::web::OpenInTarget;
        use crate::Commands;
        use clap::Parser;
        for (word, want) in [
            ("web", OpenInTarget::Web),
            ("app", OpenInTarget::App),
            ("auto", OpenInTarget::Auto),
        ] {
            let cli = Cli::try_parse_from(["wenlan", "open", "--default", word]).unwrap();
            assert!(
                matches!(cli.command, Commands::Open { target: None, default: Some(got) } if got == want)
            );
        }
        assert!(Cli::try_parse_from(["wenlan", "open", "--default", "elsewhere"]).is_err());
        assert!(
            Cli::try_parse_from(["wenlan", "open", "--default", "web", "--target", "review"])
                .is_err()
        );
    }

    #[test]
    fn windows_uninstaller_cleanup_arguments_match_the_real_cli() {
        use clap::Parser;

        let hook = include_str!("../../../app/windows/installer-hooks.nsh");
        assert!(hook.contains(
            r#"ExecWait '"$INSTDIR\wenlan.exe" icon cleanup "$INSTDIR\wenlan-tray.exe"' $0"#
        ));

        let cli = Cli::try_parse_from([
            "wenlan.exe",
            "icon",
            "cleanup",
            r"C:\Program Files\Wenlan\wenlan-tray.exe",
        ])
        .expect("the installer command's quoted executable must parse as cleanup's path");
        assert!(matches!(
            cli.command,
            super::Commands::Icon {
                command: super::commands::icon::IconCommand::Cleanup { executable }
            } if executable == std::path::Path::new(r"C:\Program Files\Wenlan\wenlan-tray.exe")
        ));

        assert!(Cli::try_parse_from([
            "wenlan.exe",
            "icon",
            "cleanup",
            "--executable",
            r"C:\Program Files\Wenlan\wenlan-tray.exe",
        ])
        .is_err());
    }

    #[test]
    fn ux_skill_25_rulesync_action_hints_parse_with_the_real_cli() {
        use super::commands::{
            rulesync::{ReviewAction, RulesSetupCmd},
            skills::RulesCmd,
        };
        use clap::Parser;
        use wenlan_types::rulesync::{
            BRING_IN_COMMAND, RESTORE_COMMAND, STATUS_COMMAND, SYNC_COMMAND, TO_REVIEW_COMMAND,
        };
        use wenlan_types::rulesync_skill::PENDING_SKILLS_COMMAND;

        let parse = |hint: &str| {
            let cli = Cli::try_parse_from(hint.split_ascii_whitespace()).unwrap();
            let super::Commands::Rules {
                command: Some(RulesCmd::Setup(action)),
            } = cli.command
            else {
                panic!("invalid setup hint {hint}");
            };
            action
        };
        assert!(matches!(
            parse(BRING_IN_COMMAND),
            RulesSetupCmd::Adopt { dry_run: false, .. }
        ));
        assert!(matches!(
            parse("wenlan rules adopt --dry-run"),
            RulesSetupCmd::Adopt { dry_run: true, .. }
        ));
        assert!(matches!(
            parse("wenlan rules share --dry-run"),
            RulesSetupCmd::Share { dry_run: true, .. }
        ));
        assert!(matches!(
            parse("wenlan rules share --confirm 0123456789ab"),
            RulesSetupCmd::Share {
                confirm: Some(_),
                ..
            }
        ));
        assert!(matches!(
            parse(STATUS_COMMAND),
            RulesSetupCmd::Status { sync: false }
        ));
        assert!(matches!(
            parse(SYNC_COMMAND),
            RulesSetupCmd::Status { sync: true }
        ));
        assert!(matches!(parse(RESTORE_COMMAND), RulesSetupCmd::Restore));
        // The command a kept tool's status row names.
        assert!(matches!(
            parse("wenlan rules use-shared-again claude-code --dry-run"),
            RulesSetupCmd::UseSharedAgain { dry_run: true, ref tool } if tool == "claude-code"
        ));
        for hint in [TO_REVIEW_COMMAND, PENDING_SKILLS_COMMAND] {
            assert!(matches!(
                parse(hint),
                RulesSetupCmd::Review { id: None, .. }
            ));
        }
        for answer in ["tool-only", "all-tools", "revert"] {
            assert!(matches!(
                parse(&format!("{TO_REVIEW_COMMAND} card {answer} --file example")),
                RulesSetupCmd::Review {
                    id: Some(_),
                    answer: Some(_),
                    file: Some(_)
                },
            ));
        }
        assert!(matches!(
            parse("wenlan rules review card dismiss"),
            RulesSetupCmd::Review {
                answer: Some(ReviewAction::Dismiss),
                ..
            }
        ));
        assert!(matches!(parse("wenlan rules sync"), RulesSetupCmd::Sync));
        assert!(matches!(
            parse("wenlan rules skill-updates"),
            RulesSetupCmd::SkillUpdates
        ));
        assert!(matches!(
            parse("wenlan rules settings source --dry-run"),
            RulesSetupCmd::Settings { dry_run: true, .. }
        ));
        let command = Cli::command();
        let rules = command.find_subcommand("rules").unwrap();
        for alias in ["sync", "skill-updates", "settings"] {
            assert!(rules.find_subcommand(alias).unwrap().is_hide_set());
        }
        let skills = command.find_subcommand("skills").unwrap();
        assert!(skills.find_subcommand("pending").unwrap().is_hide_set());
        assert!(!skills.find_subcommand("review").unwrap().is_hide_set());
    }

    #[test]
    fn personal_rules_cli_exposes_shared_tool_and_history_and_requires_named_edits() {
        use super::commands;
        use super::commands::skills::RulesCmd;
        use clap::Parser;

        let shared = Cli::try_parse_from([
            "wenlan",
            "rules",
            "shared",
            "propose",
            "--edit",
            "shared=shared.md",
            "--edit",
            "tool:claude=claude.md",
        ])
        .unwrap();
        assert!(matches!(
            shared.command,
            super::Commands::Rules {
                command: Some(RulesCmd::Personal(
                    commands::rulesync::PersonalRulesCmd::Shared {
                        command: commands::rulesync::PersonalRulesAction::Propose { edits }
                    }
                ))
            } if edits.len() == 2
        ));

        assert!(Cli::try_parse_from(["wenlan", "rules", "shared", "propose"]).is_err());
        assert!(Cli::try_parse_from(["wenlan", "rules", "shared", "source", "off"]).is_err());
        assert!(Cli::try_parse_from(["wenlan", "rules", "tool", "claude", "show"]).is_ok());
        assert!(Cli::try_parse_from(["wenlan", "rules", "tool", "codex", "show"]).is_ok());
        assert!(Cli::try_parse_from(["wenlan", "rules", "history", "list"]).is_ok());
        assert!(Cli::try_parse_from(["wenlan", "rules", "read-when-needed", "list"]).is_ok());
        assert!(Cli::try_parse_from([
            "wenlan",
            "rules",
            "read-when-needed",
            "item",
            "pr-proof",
            "propose",
            "--file",
            "x.md"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "wenlan",
            "rules",
            "read-when-needed",
            "item",
            "pr-proof",
            "remove"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "wenlan",
            "rules",
            "read-when-needed",
            "item",
            "pr-proof",
            "propose"
        ])
        .is_err());
        assert!(Cli::try_parse_from(["wenlan", "rules", "merge-pages"]).is_ok());
        assert!(Cli::try_parse_from(["wenlan", "rules", "merge-pages", "--yes"]).is_err());
    }

    #[test]
    fn project_rule_commands_take_one_space_and_no_yes_flag() {
        use super::commands::wiki::{ProjectRulesAction, WikiCommand};
        use super::Commands;
        use clap::Parser;

        let list = Cli::try_parse_from(["wenlan", "--space", "Clinic", "wiki", "rules-proposals"])
            .unwrap();
        assert_eq!(list.space.as_deref(), Some("Clinic"));
        assert!(matches!(
            list.command,
            Commands::Wiki {
                command: WikiCommand::RulesProposals
            }
        ));

        let review = Cli::try_parse_from([
            "wenlan",
            "wiki",
            "rules-review",
            "card",
            "accept",
            "--space",
            "Clinic",
        ])
        .unwrap();
        assert_eq!(review.space.as_deref(), Some("Clinic"));
        assert!(matches!(
            review.command,
            Commands::Wiki {
                command: WikiCommand::RulesReview {
                    action: ProjectRulesAction::Accept,
                    ..
                }
            }
        ));
        assert!(Cli::try_parse_from([
            "wenlan",
            "wiki",
            "rules-review",
            "card",
            "dismiss",
            "--yes"
        ])
        .is_err());
    }

    /// Every top-level clap subcommand must have a row in the M5 truth
    /// manifest, and the manifest must not list a command that no longer
    /// exists. Clap is the source of truth; the manifest is the catalog.
    #[test]
    fn truth_manifest_cli_rows_match_clap_subcommands() {
        let clap_names: BTreeSet<String> = Cli::command()
            .get_subcommands()
            .map(|c| format!("wenlan {}", c.get_name()))
            // `icon cleanup` is the Windows uninstaller's hook, not a reader.
            .filter(|name| name != "wenlan help" && name != "wenlan icon")
            .collect();
        let manifest: BTreeSet<String> = wenlan_core::truth_manifest::CLI_READERS
            .iter()
            .map(|r| r.subcommand.to_string())
            .collect();
        assert_eq!(
            clap_names, manifest,
            "CLI_READERS in wenlan-core/src/truth_manifest.rs drifted from the clap `Commands` enum"
        );
    }

    /// `wenlan --help` is rendered from `HELP_GROUPS`, so every visible
    /// subcommand must be listed exactly once, and no hidden one may leak in.
    #[test]
    fn help_groups_cover_every_visible_subcommand() {
        let mut grouped: Vec<&str> = super::HELP_GROUPS
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();
        let unique: BTreeSet<&str> = grouped.iter().copied().collect();
        assert_eq!(unique.len(), grouped.len(), "duplicate name in HELP_GROUPS");
        grouped.sort_unstable();
        let visible: BTreeSet<String> = Cli::command()
            .get_subcommands()
            .filter(|sub| !sub.is_hide_set())
            .map(|sub| sub.get_name().to_string())
            .filter(|name| name != "help")
            .collect();
        assert_eq!(
            unique
                .iter()
                .map(ToString::to_string)
                .collect::<BTreeSet<_>>(),
            visible,
            "HELP_GROUPS in main.rs drifted from the visible clap subcommands"
        );
    }

    /// UX-CLI-3: turning Wenlan on and off uses the plain words, each one
    /// listed in the short help, and the earlier `background on|off` still
    /// parses.
    #[test]
    fn ux_cli_3_start_stop_and_restart_are_plain_top_level_words() {
        use super::Commands;
        use clap::Parser;

        let start = Cli::try_parse_from(["wenlan", "start"]).expect("start");
        assert!(matches!(
            start.command,
            Commands::Start { no_menubar: false }
        ));
        let hidden = Cli::try_parse_from(["wenlan", "start", "--no-menubar"]).expect("start");
        assert!(matches!(
            hidden.command,
            Commands::Start { no_menubar: true }
        ));
        let stop = Cli::try_parse_from(["wenlan", "stop"]).expect("stop");
        assert!(matches!(stop.command, Commands::Stop));
        let restart = Cli::try_parse_from(["wenlan", "restart"]).expect("restart");
        assert!(matches!(restart.command, Commands::Restart));

        let listed: BTreeSet<&str> = super::HELP_GROUPS
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();
        for word in ["start", "stop", "restart"] {
            assert!(listed.contains(word), "{word} left the short help");
        }

        Cli::try_parse_from(["wenlan", "background", "on"]).expect("background on");
        Cli::try_parse_from(["wenlan", "background", "off"]).expect("background off");
    }

    /// `wenlan pages lock|unlock <id>` parse as the review-lock actions, and
    /// a plain query (or no argument) still browses pages as before.
    #[test]
    fn ux_sign_17_no_help_names_signing_in_before_accounts_work() {
        let cmd = Cli::command();
        for name in ["account", "github"] {
            assert!(cmd.find_subcommand(name).unwrap().is_hide_set(), "{name}");
        }
        let help = super::grouped_help_template(&cmd, true).to_lowercase();
        for word in ["github", "your account"] {
            assert!(!help.contains(word), "{word}: {help}");
        }
    }

    #[test]
    fn a_typo_tip_never_names_a_hidden_command() {
        let hidden: Vec<String> = Cli::command()
            .get_subcommands()
            .filter(|sub| sub.is_hide_set())
            .map(|sub| sub.get_name().to_owned())
            .collect();
        assert!(hidden.iter().any(|name| name == "agents"));
        let error = Cli::command()
            .try_get_matches_from(["wenlan", "agent"])
            .unwrap_err();
        let text = super::without_hidden_tips(error, &hidden).to_string();
        assert!(text.contains("'pages'"), "{text}");
        assert!(!text.contains("'agents'"), "{text}");
    }

    #[test]
    fn pages_lock_unlock_and_query_parse() {
        use super::commands::pages::PagesAction;
        use super::Commands;
        use clap::Parser;

        let lock = Cli::try_parse_from(["wenlan", "pages", "lock", "page_abc"]).expect("lock");
        let Commands::Pages {
            action: Some(PagesAction::Lock { page_id }),
            query: None,
            ..
        } = lock.command
        else {
            panic!("expected pages lock");
        };
        assert_eq!(page_id, "page_abc");

        let unlock =
            Cli::try_parse_from(["wenlan", "pages", "unlock", "page_abc"]).expect("unlock");
        let Commands::Pages {
            action: Some(PagesAction::Unlock { page_id }),
            ..
        } = unlock.command
        else {
            panic!("expected pages unlock");
        };
        assert_eq!(page_id, "page_abc");

        let browse = Cli::try_parse_from(["wenlan", "pages", "daemon", "--print"]).expect("query");
        let Commands::Pages {
            action: None,
            query: Some(query),
            print: true,
            ..
        } = browse.command
        else {
            panic!("expected a page query");
        };
        assert_eq!(query, "daemon");

        let list = Cli::try_parse_from(["wenlan", "pages"]).expect("list");
        assert!(matches!(
            list.command,
            Commands::Pages {
                action: None,
                query: None,
                ..
            }
        ));

        assert!(
            Cli::try_parse_from(["wenlan", "pages", "lock"]).is_err(),
            "lock needs a page id"
        );
    }

    #[test]
    fn brief_history_and_show_parse_beside_topic_and_update() {
        use super::commands::brief::BriefCommand;
        use super::Commands;
        use clap::Parser;

        let parse = |args: &[&str]| match Cli::try_parse_from(args).unwrap().command {
            Commands::Brief(brief) => brief,
            _ => panic!("expected brief"),
        };

        let plain = parse(&["wenlan", "brief"]);
        assert!(plain.command.is_none() && plain.topic.is_none());
        let topic = parse(&["wenlan", "brief", "release gate"]);
        assert_eq!(topic.topic.as_deref(), Some("release gate"));
        assert!(!topic.is_update());

        let default_limit = parse(&["wenlan", "brief", "history"]);
        assert!(matches!(
            default_limit.command,
            Some(BriefCommand::History { limit: 20 })
        ));
        let short = parse(&["wenlan", "brief", "history", "-l", "5"]);
        assert!(matches!(
            short.command,
            Some(BriefCommand::History { limit: 5 })
        ));
        let long = parse(&["wenlan", "brief", "history", "--limit", "7"]);
        assert!(matches!(
            long.command,
            Some(BriefCommand::History { limit: 7 })
        ));
        let show = parse(&["wenlan", "brief", "show", "--version", "3"]);
        assert!(matches!(
            show.command,
            Some(BriefCommand::Show { version: 3 })
        ));
        assert!(Cli::try_parse_from(["wenlan", "brief", "show"]).is_err());
        assert!(parse(&["wenlan", "brief", "update", "--file", "x.json"]).is_update());
    }

    #[test]
    fn entities_list_archive_restore_parse() {
        use super::commands::entities::EntitiesCmd;
        use super::Commands;
        use clap::Parser;
        use wenlan_types::entities::EntityStatus;

        let list = Cli::try_parse_from([
            "wenlan", "entities", "list", "--type", "person", "--status", "archived", "--limit",
            "5", "--offset", "10", "--query", "ali",
        ])
        .expect("list parses");
        let Commands::Entities {
            cmd:
                EntitiesCmd::List {
                    entity_type,
                    status,
                    query,
                    limit,
                    offset,
                },
        } = list.command
        else {
            panic!("expected entities list");
        };
        assert_eq!(entity_type.as_deref(), Some("person"));
        assert_eq!(status, Some(EntityStatus::Archived));
        assert_eq!(query.as_deref(), Some("ali"));
        assert_eq!((limit, offset), (5, 10));

        let archive = Cli::try_parse_from(["wenlan", "entities", "archive", "a", "b", "--dry-run"])
            .expect("archive parses");
        let Commands::Entities {
            cmd: EntitiesCmd::Archive { ids, dry_run },
        } = archive.command
        else {
            panic!("expected entities archive");
        };
        assert_eq!(ids, ["a", "b"]);
        assert!(dry_run);

        assert!(Cli::try_parse_from(["wenlan", "entities", "restore"]).is_err());
        assert!(Cli::try_parse_from(["wenlan", "entities", "list", "--status", "x"]).is_err());
    }
}
