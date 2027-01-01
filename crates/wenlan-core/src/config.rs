// SPDX-License-Identifier: Apache-2.0
use crate::error::WenlanError;
use crate::sources::{Source, SourceType, SyncStatus};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use wenlan_types::places::Place;
use wenlan_types::sources::AiChanges;

fn default_true() -> bool {
    true
}

fn default_skip_apps() -> Vec<String> {
    vec![
        "Window Server".into(),
        "Dock".into(),
        "SystemUIServer".into(),
        "Control Center".into(),
        "Notification Center".into(),
        "loginwindow".into(),
        "Spotlight".into(),
        "Wenlan".into(),
        "1Password".into(),
        "Keychain Access".into(),
        "LastPass".into(),
        "Bitwarden".into(),
        "Dashlane".into(),
        "KeePass".into(),
    ]
}

fn default_skip_title_patterns() -> Vec<String> {
    vec![]
}

/// Typed interpretation of the link-opening preference stored in config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenIn {
    App,
    Web,
}

impl OpenIn {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Web => "web",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "app" => Some(Self::App),
            "web" => Some(Self::Web),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    /// Legacy field — kept for backward compat with old config files.
    /// Use `sources` instead. Migrated to Source structs by `migrate()`.
    #[serde(default)]
    pub watch_paths: Vec<PathBuf>,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub knowledge_path: Option<PathBuf>,
    #[serde(default)]
    pub clipboard_enabled: bool,
    #[serde(default = "default_skip_apps")]
    pub skip_apps: Vec<String>,
    #[serde(default = "default_skip_title_patterns")]
    pub skip_title_patterns: Vec<String>,
    #[serde(default = "default_true")]
    pub private_browsing_detection: bool,
    #[serde(default)]
    pub setup_completed: bool,
    #[serde(default)]
    pub anthropic_api_key: Option<String>,
    #[serde(default)]
    pub routine_model: Option<String>,
    #[serde(default)]
    pub synthesis_model: Option<String>,
    #[serde(default)]
    pub screen_capture_enabled: bool,
    #[serde(default)]
    pub on_device_model: Option<String>,
    #[serde(default)]
    pub external_llm_endpoint: Option<String>,
    #[serde(default)]
    pub external_llm_model: Option<String>,
    /// Bearer key for the external OpenAI-compatible endpoint. Never returned
    /// by any API response — see the key-lifecycle contract in the design spec.
    #[serde(default)]
    pub external_llm_api_key: Option<String>,
    /// Persistent cross-encoder reranker mode (`off`/`lite`/`full`). Daemon-read
    /// at startup via `reranker_mode_resolved`; the `WENLAN_RERANKER_MODE` env
    /// var overrides it. Set with `wenlan models reranker <mode>`.
    #[serde(default)]
    pub reranker_mode: Option<String>,
    /// Optional per-job routing pin for everyday work (recap, extraction, bulk
    /// enrich): `"anthropic"` | `"external"` | `"on_device"`. Selects the SOURCE
    /// only; the model comes from that source's own knobs. Absent disables
    /// model-backed background work for this job class.
    #[serde(default)]
    pub everyday_source: Option<String>,
    /// Optional per-job routing pin for synthesis (page distillation):
    /// `"anthropic"` | `"external"` | `"on_device"`. Selects the SOURCE only.
    /// Absent disables model-backed background work for this job class.
    #[serde(default)]
    pub synthesis_source: Option<String>,
    /// Explicit background-AI preference. Missing in an existing config keeps
    /// its previous routing behavior; a new config is initialized to Off.
    #[serde(default)]
    pub background_ai_enabled: Option<bool>,
    /// With no background AI, the person's next Claude Code or Codex
    /// conversation works on their pages (UX-HAND-9). On unless turned off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_in_chat: Option<bool>,
    /// The same while the background works but does not correct sentences
    /// (UX-HAND-10). Off unless turned on: page text then goes to Anthropic or
    /// OpenAI, which someone with a model of their own may not want.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_in_chat_beside_model: Option<bool>,
    /// The chat that saves a changed decision checks its pages before it
    /// answers (UX-HAND-17). Off until the update test on unseen pages passes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_fixes_pages_in_chat: Option<bool>,
    /// The app's language (`en`, `zh-Hans`, `zh-Hant`…), as the app last
    /// said. Titles Wenlan writes about conversations follow it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_language: Option<String>,
    /// Gates ONLY the proactive Page-Map suggestion phase in the refinery
    /// scheduler (`Phase::PageMaps`). The explicit `POST /api/pages/{id}/map/improve`
    /// route is NEVER gated by this flag.
    ///
    /// DEFAULT FALSE since 2026-07-19: a Canvas that fills itself with a dozen
    /// `suggested` boxes before the user has drawn anything reads as clutter to
    /// triage, not as help — the user asked to start from blank and reach for
    /// suggestions deliberately via the Improve button. Opt back in by setting
    /// `page_map_auto_suggest: true` in config.json (or via `PUT /api/config`).
    #[serde(default)]
    pub page_map_auto_suggest: bool,
    /// "Remind me in chat when an AI reply goes against an earlier
    /// decision" (the in-chat check, `POST /api/check` and the decisions
    /// of `/api/check/context`; the remembered facts that route also hands
    /// out, UX-MEM-8, do not depend on it). A Beta setting: the need is not confirmed yet,
    /// so it is off unless the person turns it on, for existing and new
    /// installs alike, and any screen offering it labels it Beta.
    #[serde(default)]
    pub chat_check_enabled: bool,
    /// Suggest and maintain approved Space working rules, and suggest edits to
    /// the person's existing skills. On by default (Qi-Xuan 2026-11-15, after
    /// one real night); nothing is accepted until the one library-wide ask.
    #[serde(default = "default_true")]
    pub skills_from_library: bool,
    /// The person answered the one library-wide "let AI tools follow how you
    /// work?" ask (UX-SKILL-1). After a yes, every non-private Space is
    /// accepted without asking again; after a no, `skills_from_library` is
    /// turned off and nothing asks again.
    #[serde(default)]
    pub skills_answered: bool,
    /// "Learn from the week" (UX-SKILL-54): once a week, at night, Wenlan
    /// turns what the person told their tools more than once, and tool
    /// problems and lessons that came back, into rules, and tells them
    /// after with Undo. On by default since its walk on a copy of the
    /// maintainer's real setup (2026-12-10). Stored as `weekly_rules`: the
    /// earlier off-by-default key from before that walk is not read, so
    /// nobody keeps an off they never chose.
    #[serde(rename = "weekly_rules", default = "default_true")]
    pub weekly_rules_enabled: bool,
    /// Each Space's pages in a folder of its own (`space_folders`). `None`:
    /// not asked yet; `Some(false)`: the person said no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_folders: Option<bool>,
    /// A pages folder the person picked, moved into at the next daemon start
    /// by `pages_folder::apply_pending_move`, which then sets
    /// `knowledge_path` and clears this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_knowledge_path: Option<PathBuf>,
    /// Obsidian vaults linked into the Wiki: each note is also a page, kept
    /// in a folder of the pages folder (see `linked_vault`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_vaults: Vec<crate::linked_vault::LinkedVault>,
    /// Why the last pages folder move stopped, for the app to say. Cleared by
    /// the next move that succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_folder_move_error: Option<String>,
    /// Per vault source id: whether AI may change the person's own notes,
    /// keyed by vault-relative path (`""` = the whole vault, `dir/` = a
    /// folder, `dir/note.md` = one file). Stored here, never in the notes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub note_ai_changes: BTreeMap<String, BTreeMap<String, AiChanges>>,
    /// Preferred surface for opening Wenlan links. Unknown stored values are
    /// treated as unset by [`Config::open_in`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<String>,
}

/// Generate a source ID slug from a directory path (last component, lowercased, sanitized).
fn slug_from_path(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "dir".to_string())
        .replace(|c: char| !c.is_alphanumeric() && c != '-', "-")
}

impl Config {
    /// Parse the stored link-opening preference, ignoring unknown legacy values.
    pub fn open_in(&self) -> Option<OpenIn> {
        self.open_in.as_deref().and_then(OpenIn::parse)
    }

    pub fn pages_in_chat(&self) -> bool {
        self.pages_in_chat.unwrap_or(true)
    }

    /// Whether the background works without correcting sentences: the model
    /// chosen for pages may not ([`crate::llm_provider::LlmProvider::corrects_sentences`]),
    /// or none is chosen.
    pub fn page_model_leaves_sentences(&self) -> bool {
        self.background_ai_enabled() && self.synthesis_source.as_deref() != Some("anthropic")
    }

    pub fn decision_fixes_pages_in_chat(&self) -> bool {
        self.decision_fixes_pages_in_chat.unwrap_or(false)
    }

    pub fn pages_in_chat_beside_model(&self) -> bool {
        self.pages_in_chat_beside_model.unwrap_or(false)
    }

    pub fn background_ai_enabled(&self) -> bool {
        self.background_ai_enabled.unwrap_or(true)
    }

    /// Migrate legacy `watch_paths` entries into `sources` vec.
    /// Idempotent — only converts paths not already represented in `sources`.
    pub fn migrate(&mut self) {
        if self.watch_paths.is_empty() {
            return;
        }
        let mut existing_paths: std::collections::HashSet<PathBuf> = self
            .sources
            .iter()
            .map(|s| std::fs::canonicalize(&s.path).unwrap_or_else(|_| s.path.clone()))
            .collect();

        for path in &self.watch_paths {
            if !existing_paths.insert(std::fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
            {
                continue;
            }
            let slug = slug_from_path(path);
            self.sources.push(Source {
                display_name: None,
                id: {
                    use sha2::{Digest, Sha256};
                    format!(
                        "dir-{}-{:x}",
                        slug,
                        Sha256::digest(path.as_os_str().as_encoded_bytes())
                    )
                },
                source_type: SourceType::Directory,
                path: path.clone(),
                status: SyncStatus::Active,
                last_sync: None,
                file_count: 0,
                memory_count: 0,
                last_sync_errors: 0,
                last_sync_error_detail: None,
                space: None,
                queued_files: 0,
                waiting_files: 0,
                is_file: false,
            });
        }
        // Clear legacy field so it doesn't re-migrate on next load
        self.watch_paths.clear();
    }

    /// Returns the configured pages path, or [`default_pages_root`].
    /// Field name remains `knowledge_path` for back-compat with existing
    /// config files; the default folder is rebranded to `pages/` to match
    /// the user-facing `Page` concept and the consolidated `~/.wenlan/`
    /// data layout.
    pub fn knowledge_path_or_default(&self) -> PathBuf {
        self.knowledge_path
            .clone()
            .unwrap_or_else(default_pages_root)
    }

    /// Returns paths for all active Directory-type sources (for indexer compat).
    pub fn directory_source_paths(&self) -> Vec<PathBuf> {
        self.sources
            .iter()
            .filter(|s| s.source_type == SourceType::Directory)
            .filter(|s| matches!(s.status, SyncStatus::Active))
            .map(|s| s.path.clone())
            .collect()
    }
}

/// The real config root: the platform data dir.
#[cfg(not(any(test, feature = "scratch-config")))]
fn default_config_root() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wenlan")
}

/// A disposable per-process root, used when the crate is compiled for tests.
///
/// ~25 tests call `save_config`, and what keeps them off the developer's real
/// `config.json` today is a *process-global env var*: seven hand-rolled copies
/// of a `DataDirGuard` set `WENLAN_DATA_DIR` to a tempdir and remove it on drop.
/// That is a race, not a guarantee — the guard's `remove_var` on one thread can
/// land between another thread's `set_var` and its `save_config`, and then the
/// write goes to the real file. `Config::default()` carries no API key and no
/// reranker mode, so losing that race wipes both. One hole is still open:
/// `spaces.rs` sets the same var raw, which `temp_env`'s lock does not see.
///
/// Redirecting the *default* root closes it at the one place that resolves it,
/// so the env guards become a convenience rather than the safety mechanism.
/// `WENLAN_DATA_DIR` still wins when set; the rest share one temp dir per
/// process, which is the same save-then-load semantics they had before.
#[cfg(any(test, feature = "scratch-config"))]
fn default_config_root() -> PathBuf {
    static WARNED: std::sync::Once = std::sync::Once::new();
    WARNED.call_once(|| {
        // Under `cfg(test)` this is the point. Reached from a *binary*, it means
        // the binary was built with the dev-dependency feature on (`cargo test`
        // leaves such a `target/debug/wenlan-server` behind), so say so loudly:
        // the config it reads is empty, not lost.
        #[cfg(not(test))]
        eprintln!(
            "[wenlan] WARNING: built with wenlan-core/scratch-config — config \
             reads and writes go to a temporary directory, not the real data \
             dir. This is a test-only feature; rebuild without it."
        );
    });
    scratch_root()
}

/// The per-process scratch root behind `default_config_root` in test builds.
#[cfg(any(test, feature = "scratch-config"))]
pub(crate) fn scratch_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let root =
            std::env::temp_dir().join(format!("wenlan-scratch-config-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        root
    })
    .clone()
}

fn config_path() -> PathBuf {
    config_root().join("config.json")
}

/// The folder that holds `config.json`, and small state kept beside it.
pub(crate) fn config_root() -> PathBuf {
    // Honor the `WENLAN_DATA_DIR` override so a scratch daemon (e.g.
    // `wenlan-server --data-dir /tmp/wenlan-demo`) reads and writes its own
    // config file rather than clobbering the user's real one.
    crate::env_compat::var_compat("WENLAN_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(default_config_root)
}

/// Resolve the shared Wenlan data root used by the daemon and CLI durable
/// workflow artifacts.
pub fn data_root() -> PathBuf {
    crate::env_compat::var_compat("WENLAN_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(default_data_root)
}

#[cfg(any(test, feature = "scratch-config"))]
fn default_data_root() -> PathBuf {
    // Integration tests link wenlan-core without cfg(test). The scratch-config
    // feature must cover rulesync manifests too, not just config.json.
    default_config_root()
}

#[cfg(not(any(test, feature = "scratch-config")))]
fn default_data_root() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wenlan")
}

/// Stable instance identity for lifecycle requests, including symlink aliases.
pub fn data_root_identity(root: &std::path::Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let root = std::fs::canonicalize(root)?;
    Ok(format!(
        "{:x}",
        Sha256::digest(root.as_os_str().as_encoded_bytes())
    ))
}

/// Where pages go when the config names no folder: `~/.wenlan/pages`, or
/// `<data root>/pages` for an isolated run (see [`isolated_data_root`]).
///
/// An isolated run used to share the home default. A scratch daemon whose own
/// `config.json` had no `knowledge_path` (written after the first start, or
/// under a different `TMPDIR` than the one the daemon was given) then
/// projected into the user's real `~/.wenlan/pages` and rewrote its
/// `index.md` during startup reconcile.
pub fn default_pages_root() -> PathBuf {
    match isolated_data_root() {
        Some(root) => root.join("pages"),
        None => home_pages_root(),
    }
}

/// Wenlan's own folder: `~/.wenlan`, or the data root of an isolated run. It
/// stays put when the pages folder is moved elsewhere.
pub fn wenlan_home() -> PathBuf {
    isolated_data_root().unwrap_or_else(real_wenlan_home)
}

/// Every folder Wenlan keeps for itself: the one with the page about the
/// person and the one with its data. Two on an installed Wenlan, one in an
/// isolated run.
pub fn own_folders() -> [PathBuf; 2] {
    [wenlan_home(), data_root()]
}

#[cfg(not(any(test, feature = "scratch-config")))]
fn real_wenlan_home() -> PathBuf {
    Place::Whole.under(&dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
}

/// A test build never resolves the person's real `~/.wenlan`.
#[cfg(any(test, feature = "scratch-config"))]
fn real_wenlan_home() -> PathBuf {
    default_config_root().join("wenlan-home")
}

/// Whether this run may write into the person's own AI-tool files
/// (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`). Only the installed app's
/// own run does: a dev, test or demo run on other data must never put that
/// data's rules into the person's real tools.
pub fn may_write_tool_files() -> bool {
    !cfg!(any(test, feature = "scratch-config")) && isolated_data_root().is_none()
}

fn home_pages_root() -> PathBuf {
    Place::Pages.under(&dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
}

/// The real pages folders in the home folder `home`: today's, the one the
/// desktop app picks when nothing is chosen, and every part of the visible
/// library.
fn real_page_roots(home: &std::path::Path) -> Vec<PathBuf> {
    let mut roots = vec![Place::Pages.under(home), home.join("Wenlan/knowledge")];
    roots.extend(wenlan_types::places::library_parts(home));
    roots
}

/// The installed app's own data roots, the ones an isolated run is not.
fn production_data_roots() -> Vec<PathBuf> {
    dirs::data_local_dir()
        .map(|base| vec![base.join("wenlan"), base.join("origin")])
        .unwrap_or_default()
}

/// `WENLAN_DATA_DIR` when it names a root other than the installed app's own:
/// a dev, test or demo run that must keep to itself. Being set is not enough,
/// because the desktop app's LaunchAgent sets it to the production root.
pub fn isolated_data_root() -> Option<PathBuf> {
    let root = PathBuf::from(crate::env_compat::var_compat("WENLAN_DATA_DIR")?);
    isolated_root_among(root, &production_data_roots())
}

fn isolated_root_among(root: PathBuf, production: &[PathBuf]) -> Option<PathBuf> {
    let is_production = production
        .iter()
        .any(|candidate| same_path(&root, candidate));
    (!is_production).then_some(root)
}

/// `path` with every link on the way followed, also when its last folders are
/// not there yet.
fn resolved(path: &std::path::Path) -> PathBuf {
    for there in path.ancestors() {
        if let Ok(real) = std::fs::canonicalize(there) {
            return match path.strip_prefix(there) {
                Ok(rest) if rest.as_os_str().is_empty() => real,
                Ok(rest) => real.join(rest),
                Err(_) => break,
            };
        }
    }
    path.to_path_buf()
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b || resolved(a) == resolved(b)
}

/// Capitals never tell two folders apart here: on most Macs and on Windows
/// they are one.
fn overlaps(a: &std::path::Path, b: &std::path::Path) -> bool {
    let small = |path: &std::path::Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let (ra, rb) = (small(&resolved(a)), small(&resolved(b)));
    let (a, b) = (small(a), small(b));
    a.starts_with(&b) || b.starts_with(&a) || ra.starts_with(&rb) || rb.starts_with(&ra)
}

/// Refuse an isolated run whose pages folder overlaps the user's real one.
///
/// The default can no longer land there, but an explicit `knowledge_path` can,
/// for example in a scratch config copied from the real one. Startup reconcile
/// would then repair the real folder against the scratch database. Production
/// runs are not checked.
pub fn ensure_isolated_page_root(page_root: &std::path::Path) -> Result<(), String> {
    let Some(data_root) = isolated_data_root() else {
        return Ok(());
    };
    // Read-only: the real configs are consulted only for a custom pages folder.
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let mut protected = real_page_roots(&home);
    for root in production_data_roots() {
        let custom = std::fs::read_to_string(root.join("config.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Config>(&text).ok())
            .and_then(|config| config.knowledge_path);
        protected.extend(custom);
    }
    check_isolated_page_root(&data_root, page_root, &protected)
}

fn check_isolated_page_root(
    data_root: &std::path::Path,
    page_root: &std::path::Path,
    protected: &[PathBuf],
) -> Result<(), String> {
    match protected.iter().find(|real| overlaps(page_root, real)) {
        Some(real) => Err(format!(
            "refusing to start: this daemon uses the isolated data root {} but its pages \
             folder {} overlaps the real pages folder {}. Remove `knowledge_path` from {} \
             (the default is {}) or point it at a scratch folder.",
            data_root.display(),
            page_root.display(),
            real.display(),
            data_root.join("config.json").display(),
            data_root.join("pages").display(),
        )),
        None => Ok(()),
    }
}

/// Directory containing durable CLI writes waiting for daemon replay.
pub fn outbox_dir() -> PathBuf {
    data_root().join("outbox")
}

/// The last reported configuration failure (path and parse error), so a
/// corrupt file is logged once rather than on every request and scheduler
/// tick. It is reported again when the error changes or after a successful
/// parse in between.
static LAST_CONFIG_WARNING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Record the current parse outcome; true when a failure is new.
fn note_config_parse(failure: Option<&str>) -> bool {
    let mut last = LAST_CONFIG_WARNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let is_new = failure.is_some() && last.as_deref() != failure;
    *last = failure.map(str::to_owned);
    is_new
}

pub fn load_config() -> Config {
    let path = config_path();
    let mut config = match std::fs::read_to_string(&path) {
        Ok(contents) => match serde_json::from_str(&contents) {
            Ok(config) => {
                note_config_parse(None);
                config
            }
            Err(error) => {
                if note_config_parse(Some(&format!("{}|{error}", path.display()))) {
                    log::warn!(
                        "[config] {} is not valid JSON ({error}); using defaults until it is fixed",
                        path.display()
                    );
                }
                new_install_config()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => new_install_config(),
        Err(_) => new_install_config(),
    };
    config.migrate();
    config
}

pub(crate) fn new_install_config() -> Config {
    Config {
        background_ai_enabled: Some(false),
        skills_from_library: true,
        weekly_rules_enabled: true,
        ..Config::default()
    }
}

/// True when the config holds any credential — used to tighten file perms.
#[cfg_attr(not(unix), allow(dead_code))]
fn stores_secret(config: &Config) -> bool {
    config.anthropic_api_key.is_some() || config.external_llm_api_key.is_some()
}

/// Save ordinary settings without changing the latest persisted AI consent.
/// A source/key/model operation may hold a snapshot across an await; it must
/// never undo a later explicit On/Off decision.
pub fn save_config(config: &Config) -> Result<(), WenlanError> {
    save_config_inner(&config_path(), config, None).map(|_| ())
}

/// Persist an explicit user decision together with its settings. Returns the
/// committed snapshot, including the preference used by subsequent workers.
pub fn save_config_with_background_ai(
    config: &Config,
    enabled: bool,
) -> Result<Config, WenlanError> {
    save_config_inner(&config_path(), config, Some(enabled))
}

/// Read, change and save config.json as one step under the writer lock.
///
/// `load_config` followed by `save_config` is not safe when two writers run
/// at once: each loads the file, changes its own field, and the later save
/// puts back the earlier writer's stale copy. A source added while a
/// scheduled sync was finishing vanished from the list that way. `change`
/// sees the file as it is now, after every earlier writer; an error from it
/// leaves the file untouched. AI consent changes only if `change` sets it.
///
/// A config.json that does not parse is never overwritten: the call fails.
pub fn update_config<R>(
    change: impl FnOnce(&mut Config) -> Result<R, WenlanError>,
) -> Result<R, WenlanError> {
    update_config_at(&config_path(), change)
}

/// What names a Space outside the library follows its new name: the sources
/// that file into it, the skills kept for it, and the folders and repositories
/// on this computer that are tied to it. Each is tried, whatever happens to
/// the others.
pub fn follow_renamed_space(from: &str, to: &str) -> Result<(), WenlanError> {
    if from == to {
        return Ok(());
    }
    let tools = if may_write_tool_files() {
        let (home, config) = (dirs::home_dir(), dirs::config_dir());
        crate::skill_registry::actions::tool_skill_dirs(home.as_deref(), config.as_deref())
    } else {
        Vec::new()
    };
    let on_this_computer = follow_in(&wenlan_home(), &data_root(), &tools, from, to);
    rename_source_space(from, to).and(on_this_computer)
}

fn follow_in(
    home: &std::path::Path,
    data: &std::path::Path,
    tools: &[PathBuf],
    from: &str,
    to: &str,
) -> Result<(), WenlanError> {
    let skills = crate::skill_registry::follow_renamed_space(home, tools, from, to)
        .map(|_| ())
        .map_err(|error| WenlanError::Validation(format!("skills: {error}")));
    let folders = rename_in_spaces_file(&home.join("spaces.toml"), from, to);
    let repositories = crate::repo_wiki::follow_renamed_space_in(data, from, to);
    skills.and(folders).and(repositories)
}

/// The person's own `spaces.toml`, written in one step where it really is.
fn rename_in_spaces_file(file: &std::path::Path, from: &str, to: &str) -> Result<(), WenlanError> {
    let Ok(file) = std::fs::canonicalize(file) else {
        return Ok(());
    };
    let body = std::fs::read_to_string(&file)?;
    let Some(renamed) = wenlan_types::folder_space::with_renamed_space(&body, from, to) else {
        return Ok(());
    };
    if to.contains('"') {
        return Err(WenlanError::Validation(format!(
            "spaces.toml can't hold the name {to}, so its folders still name {from}"
        )));
    }
    let folder = file.parent().unwrap_or(&file);
    let mut staged = tempfile::NamedTempFile::new_in(folder)?;
    std::io::Write::write_all(&mut staged, renamed.as_bytes())?;
    std::fs::set_permissions(staged.path(), std::fs::metadata(&file)?.permissions())?;
    staged.persist(&file).map_err(|error| error.error)?;
    Ok(())
}

/// Sources name the Space they file into; a renamed Space takes them along.
fn rename_source_space(from: &str, to: &str) -> Result<(), WenlanError> {
    let names_it = |source: &crate::sources::Source| source.space.as_deref() == Some(from);
    if from == to || !load_config().sources.iter().any(names_it) {
        return Ok(());
    }
    update_config(|config| {
        for source in config.sources.iter_mut().filter(|s| names_it(s)) {
            source.space = Some(to.to_string());
        }
        Ok(())
    })
}

fn update_config_at<R>(
    path: &std::path::Path,
    change: impl FnOnce(&mut Config) -> Result<R, WenlanError>,
) -> Result<R, WenlanError> {
    let _lock = lock_config(path)?;
    let current = read_config_file(path)?;
    let mut config = current.clone().unwrap_or_else(new_install_config);
    config.migrate();
    let out = change(&mut config)?;
    // `config` started from the file read under this lock, so its consent is
    // the one on disk unless `change` made a decision.
    let consent = config.background_ai_enabled;
    write_config_locked(path, &config, consent)?;
    Ok(out)
}

/// Take the writer lock. A separate, stable inode serializes daemon and CLI
/// writers even though config.json itself is replaced atomically. Dropping
/// the file releases it.
fn lock_config(path: &std::path::Path) -> Result<std::fs::File, WenlanError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    Ok(lock)
}

fn broken_settings(path: &std::path::Path, error: &serde_json::Error) -> String {
    format!(
        "Wenlan's settings file {} is damaged ({error}). Fix it, or rename it to start with new settings; your pages and memories are not in it.",
        path.display()
    )
}

/// What is wrong with the settings file, when it cannot be read as one.
/// [`load_config`] goes on with new settings then, so nothing else says it.
pub fn settings_problem() -> Option<String> {
    let path = config_path();
    let contents = std::fs::read_to_string(&path).ok()?;
    let error = serde_json::from_str::<Config>(&contents).err()?;
    Some(broken_settings(&path, &error))
}

fn read_config_file(path: &std::path::Path) -> Result<Option<Config>, WenlanError> {
    match std::fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str::<Config>(&contents)
            .map(Some)
            .map_err(|error| WenlanError::Generic(broken_settings(path, &error))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn save_config_inner(
    path: &std::path::Path,
    config: &Config,
    consent: Option<bool>,
) -> Result<Config, WenlanError> {
    let _lock = lock_config(path)?;
    let current = read_config_file(path)?;
    let consent = match consent {
        Some(enabled) => Some(enabled),
        None => current
            .map(|cfg| cfg.background_ai_enabled)
            .unwrap_or(config.background_ai_enabled.or(Some(false))),
    };
    write_config_locked(path, config, consent)
}

/// Write `config` with the AI consent `background_ai_enabled` while the
/// caller holds the writer lock.
fn write_config_locked(
    path: &std::path::Path,
    config: &Config,
    background_ai_enabled: Option<bool>,
) -> Result<Config, WenlanError> {
    use std::io::Write;

    let mut saved = config.clone();
    saved.background_ai_enabled = background_ai_enabled;
    let mut temporary = tempfile::NamedTempFile::new_in(
        path.parent().unwrap_or_else(|| std::path::Path::new(".")),
    )?;
    // Set private permissions before any credential bytes reach disk.
    #[cfg(unix)]
    if stores_secret(&saved) {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    temporary.write_all(serde_json::to_string_pretty(&saved)?.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All three kinds follow in the one call every rename makes, and one that
    /// can't holds up none of the others.
    #[test]
    fn ux_space_6_everything_that_names_a_renamed_space_follows_in_one_call() {
        use crate::skill_registry::{import_local_fully_shown, list_installed, set_scope};
        use wenlan_types::skill_registry::Scope;
        let scratch = tempfile::tempdir().unwrap();
        let [home, data, skill] = ["home", "data", "pack"].map(|name| scratch.path().join(name));
        for dir in [&home, &data, &skill] {
            std::fs::create_dir(dir).unwrap();
        }
        let text = "---\nname: pack\ndescription: Words.\n---\n\nDo it.\n";
        std::fs::write(skill.join("SKILL.md"), text).unwrap();
        import_local_fully_shown(&home, &skill, 1).unwrap();
        let kept_for = |name: &str| Scope::Space { name: name.into() };
        set_scope(&home, "pack", kept_for("Trips")).unwrap();
        let folders = home.join("spaces.toml");
        let tied = |name: &str| format!("[[mapping]]\nprefix = \"~/t\"\nspace = \"{name}\"\n");
        std::fs::write(&folders, tied("Trips")).unwrap();
        let store = data.join("repo-wiki.json");
        let repository = r#"{"bindings":[{"space":"Trips","repo_root":"/r","folder":"wiki"}]}"#;
        std::fs::write(&store, repository).unwrap();
        let repository_of = |space: &str| crate::repo_wiki::binding_at(&store, space).unwrap();

        follow_in(&home, &data, &[], "Trips", "Journeys").unwrap();
        assert_eq!(list_installed(&home)[0].scope, kept_for("Journeys"));
        assert_eq!(std::fs::read_to_string(&folders).unwrap(), tied("Journeys"));
        assert!(repository_of("Journeys").is_some());

        // A folder of that name is in the way of the skill.
        std::fs::create_dir_all(home.join("spaces/Walks/skills/pack")).unwrap();
        follow_in(&home, &data, &[], "Journeys", "Walks").unwrap_err();
        assert_eq!(list_installed(&home)[0].scope, kept_for("Journeys"));
        assert_eq!(std::fs::read_to_string(&folders).unwrap(), tied("Walks"));
        assert!(repository_of("Walks").is_some());
    }

    #[test]
    fn ux_skill_56_test_data_root_uses_the_same_scratch_root_as_config() {
        assert_eq!(default_data_root(), default_config_root());
        assert!(default_data_root().starts_with(std::env::temp_dir()));
    }

    #[test]
    fn open_in_reads_known_values_and_ignores_invalid_stored_values() {
        let app: Config = serde_json::from_str(r#"{"open_in":"app"}"#).unwrap();
        let web: Config = serde_json::from_str(r#"{"open_in":"web"}"#).unwrap();
        let invalid: Config = serde_json::from_str(r#"{"open_in":"unsupported"}"#).unwrap();
        assert_eq!(app.open_in(), Some(OpenIn::App));
        assert_eq!(web.open_in(), Some(OpenIn::Web));
        assert_eq!(invalid.open_in(), None);
    }

    /// UX-SKILL-54: "Learn from the week" is on by default, for a new
    /// install and for a saved config that never chose; the off written by
    /// the build before its walk is not read; an off the person chose stays.
    #[test]
    fn learn_from_the_week_is_on_unless_the_person_turned_it_off() {
        assert!(new_install_config().weekly_rules_enabled);
        let never_chose: Config = serde_json::from_str("{}").unwrap();
        assert!(never_chose.weekly_rules_enabled);
        let before_walk: Config =
            serde_json::from_str(r#"{"weekly_rules_enabled":false}"#).unwrap();
        assert!(before_walk.weekly_rules_enabled);
        let chose_off: Config = serde_json::from_str(r#"{"weekly_rules":false}"#).unwrap();
        assert!(!chose_off.weekly_rules_enabled);
        let saved = serde_json::to_value(&chose_off).unwrap();
        assert_eq!(saved["weekly_rules"], false);
    }

    #[test]
    fn new_install_is_off_but_old_config_keeps_legacy_behavior() {
        assert_eq!(new_install_config().background_ai_enabled, Some(false));
        assert!(!new_install_config().background_ai_enabled());
        let legacy: Config = serde_json::from_str(r#"{"everyday_source":"anthropic"}"#).unwrap();
        assert_eq!(legacy.background_ai_enabled, None);
        assert!(legacy.background_ai_enabled());
        let opted_out: Config = serde_json::from_str(r#"{"background_ai_enabled":false}"#).unwrap();
        assert!(!opted_out.background_ai_enabled());
    }

    #[test]
    fn stale_settings_save_cannot_undo_explicit_background_ai_decision() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.json");
        for enabled in [true, false] {
            let old = save_config_inner(&path, &Config::default(), Some(!enabled)).unwrap();
            let mut delayed_settings = old.clone();
            delayed_settings.clipboard_enabled = true;
            delayed_settings.anthropic_api_key = Some("test-only-key".into());
            save_config_inner(&path, &old, Some(enabled)).unwrap();
            let committed = save_config_inner(&path, &delayed_settings, None).unwrap();
            let disk: Config = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(committed.background_ai_enabled, Some(enabled));
            assert_eq!(disk.background_ai_enabled, Some(enabled));
            assert!(disk.clipboard_enabled);
        }
    }

    #[test]
    fn ordinary_save_preserves_legacy_consent_but_new_file_starts_off() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.json");
        assert!(!save_config_inner(&path, &Config::default(), None)
            .unwrap()
            .background_ai_enabled());
        std::fs::write(&path, r#"{"everyday_source":"anthropic"}"#).unwrap();
        let saved = save_config_inner(&path, &Config::default(), None).unwrap();
        assert_eq!(saved.background_ai_enabled, None);
        assert!(saved.background_ai_enabled());
    }

    #[test]
    fn concurrent_updates_keep_every_writers_change() {
        // Each writer adds its own source. With load-then-save outside the
        // lock, a writer that loaded before another saved would put back a
        // list without the other's source.
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.json");
        save_config_inner(&path, &Config::default(), None).unwrap();
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let path = path.clone();
                std::thread::spawn(move || {
                    update_config_at(&path, |config| {
                        let source = Source {
                            display_name: None,
                            id: format!("directory-{n}"),
                            source_type: SourceType::Directory,
                            path: PathBuf::from(format!("/tmp/src-{n}")),
                            status: SyncStatus::Active,
                            last_sync: None,
                            file_count: 0,
                            memory_count: 0,
                            last_sync_errors: 0,
                            last_sync_error_detail: None,
                            space: None,
                            queued_files: 0,
                            waiting_files: 0,
                            is_file: false,
                        };
                        // Widen the window a racing writer would need.
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        config.sources.push(source);
                        Ok(())
                    })
                    .unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let disk: Config = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(disk.sources.len(), 8);
    }

    #[test]
    fn failed_update_leaves_the_file_alone() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.json");
        let config = Config {
            clipboard_enabled: true,
            ..Default::default()
        };
        save_config_inner(&path, &config, Some(true)).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let result: Result<(), _> = update_config_at(&path, |config| {
            config.clipboard_enabled = false;
            Err(WenlanError::Validation("no".into()))
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        std::fs::write(&path, "{broken").unwrap();
        assert!(update_config_at(&path, |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
    }

    #[test]
    fn malformed_config_is_not_overwritten_by_settings_or_consent_save() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.json");
        std::fs::write(&path, "{broken").unwrap();
        for consent in [None, Some(true), Some(false)] {
            assert!(save_config_inner(&path, &Config::default(), consent).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        }
    }

    #[test]
    fn unreadable_or_malformed_config_keeps_background_ai_off() {
        let temp = tempfile::tempdir().unwrap();
        temp_env::with_var("WENLAN_DATA_DIR", Some(temp.path()), || {
            let path = config_path();
            std::fs::write(&path, "{broken").unwrap();
            assert!(!load_config().background_ai_enabled());
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
            assert!(!load_config().background_ai_enabled());
        });
    }

    /// A test binary may never resolve the developer's real `config.json`.
    /// ~25 test call sites reach `save_config`, which writes `Config::default()`
    /// — no API key, no reranker mode — so a test that lost the env-var race
    /// described on `default_config_root` wiped both. Unsets the legacy
    /// `ORIGIN_DATA_DIR` too: `var_compat` falls back to it, so leaving it set
    /// would mask the real default.
    #[test]
    fn config_path_never_resolves_the_real_data_dir_in_tests() {
        temp_env::with_vars(
            [
                ("WENLAN_DATA_DIR", None::<&str>),
                ("ORIGIN_DATA_DIR", None::<&str>),
            ],
            || {
                let real = dirs::data_local_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("wenlan")
                    .join("config.json");
                assert_ne!(
                    config_path(),
                    real,
                    "test builds must not read or write the real config"
                );
            },
        );
    }

    #[test]
    fn test_config_default_values() {
        let config = Config::default();
        assert!(config.watch_paths.is_empty());
        assert!(!config.clipboard_enabled);
    }

    #[test]
    fn test_config_roundtrip_serde() {
        let mut config = Config {
            clipboard_enabled: true,
            skip_apps: vec!["TestApp".into()],
            skip_title_patterns: vec!["secret*".into()],
            private_browsing_detection: false,
            setup_completed: false,
            anthropic_api_key: None,
            screen_capture_enabled: false,
            ..Config::default()
        };
        config.watch_paths = vec![PathBuf::from("/tmp/test")];
        let json = serde_json::to_string(&config).unwrap();
        let restored: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.watch_paths, config.watch_paths);
        assert!(restored.clipboard_enabled);
        assert_eq!(restored.skip_apps, vec!["TestApp".to_string()]);
        assert!(!restored.private_browsing_detection);
    }

    #[test]
    fn test_config_deserialize_missing_fields_uses_defaults() {
        let json = r#"{"watch_paths": ["/tmp/a"]}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(config.watch_paths, vec![PathBuf::from("/tmp/a")]);
        assert!(config.private_browsing_detection);
        assert!(!config.skip_apps.is_empty());
    }

    #[test]
    fn test_config_deserialize_empty_json() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert!(config.watch_paths.is_empty());
    }

    #[test]
    fn test_save_load_config_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let config_file = tmp.path().join("config.json");
        let mut config = Config {
            clipboard_enabled: true,
            ..Config::default()
        };
        config.watch_paths = vec![PathBuf::from("/test/path")];
        let json = serde_json::to_string_pretty(&config).unwrap();
        std::fs::write(&config_file, &json).unwrap();
        let contents = std::fs::read_to_string(&config_file).unwrap();
        let restored: Config = serde_json::from_str(&contents).unwrap();
        assert_eq!(restored.watch_paths, vec![PathBuf::from("/test/path")]);
        assert!(restored.clipboard_enabled);
    }

    #[test]
    fn test_dwell_enabled_alias() {
        // dwell_enabled was removed with ambient capture; verify unknown fields are ignored
        let json = r#"{"dwell_enabled": true}"#;
        let _config: Config = serde_json::from_str(json).unwrap();
    }

    #[test]
    fn test_setup_completed_defaults_to_false() {
        let config = Config::default();
        assert!(!config.setup_completed);
    }

    #[test]
    fn test_setup_completed_roundtrip() {
        let config = Config {
            setup_completed: true,
            ..Config::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let restored: Config = serde_json::from_str(&json).unwrap();
        assert!(restored.setup_completed);
    }

    #[test]
    fn test_setup_completed_missing_in_json_defaults_false() {
        let json = r#"{"clipboard_enabled": true}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert!(!config.setup_completed);
    }

    #[test]
    fn legacy_config_preserves_other_settings() {
        let config: Config = serde_json::from_str(
            r#"{"remote_access_enabled":true,"clipboard_enabled":true,"skip_apps":["Example"]}"#,
        )
        .unwrap();
        let saved = serde_json::to_value(&config).unwrap();
        let expected: Config =
            serde_json::from_str(r#"{"clipboard_enabled":true,"skip_apps":["Example"]}"#).unwrap();
        assert_eq!(saved, serde_json::to_value(expected).unwrap());
        assert!(saved.get("remote_access_enabled").is_none());
    }

    #[test]
    fn test_screen_capture_enabled_defaults_to_false() {
        let config = Config::default();
        assert!(!config.screen_capture_enabled);
    }

    #[test]
    fn test_screen_capture_enabled_roundtrip() {
        let config = Config {
            screen_capture_enabled: true,
            ..Config::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let restored: Config = serde_json::from_str(&json).unwrap();
        assert!(restored.screen_capture_enabled);
    }

    #[test]
    fn test_screen_capture_enabled_missing_in_json_defaults_false() {
        let json = r#"{"clipboard_enabled": true}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert!(!config.screen_capture_enabled);
    }

    #[test]
    fn config_model_choice_defaults_none() {
        let config = Config::default();
        assert!(config.routine_model.is_none());
        assert!(config.synthesis_model.is_none());
    }

    #[test]
    fn config_model_choice_roundtrip() {
        let json = r#"{
            "anthropic_api_key": "sk-test",
            "routine_model": "claude-haiku-4-5-20251001",
            "synthesis_model": "claude-opus-4-6"
        }"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(
            config.routine_model.as_deref(),
            Some("claude-haiku-4-5-20251001")
        );
        assert_eq!(config.synthesis_model.as_deref(), Some("claude-opus-4-6"));
    }

    #[test]
    fn config_backward_compat_without_model_fields() {
        let json = r#"{"anthropic_api_key": "sk-test"}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert!(config.routine_model.is_none());
        assert!(config.synthesis_model.is_none());
    }

    #[test]
    fn config_reranker_mode_roundtrip_and_default_none() {
        // Persisted reranker_mode survives a serialize -> deserialize round-trip,
        // and an old config file without the field deserializes to None (serde default).
        let cfg = Config {
            reranker_mode: Some("full".to_string()),
            ..Default::default()
        };
        let back: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back.reranker_mode.as_deref(), Some("full"));

        let old: Config = serde_json::from_str(r#"{"anthropic_api_key": "sk-test"}"#).unwrap();
        assert_eq!(old.reranker_mode, None);
    }

    #[test]
    fn page_map_auto_suggest_defaults_false_on_missing_field() {
        // A config file without the field deserializes to false — a Canvas the
        // user has not asked to populate stays blank. This is the teeth on the
        // start-from-blank decision; flipping the serde default back to true
        // fails here.
        let config: Config = serde_json::from_str(r#"{"clipboard_enabled": true}"#).unwrap();
        assert!(!config.page_map_auto_suggest);
    }

    #[test]
    fn page_map_auto_suggest_roundtrip_true() {
        // Opting back in survives a serialize/deserialize cycle, so a user who
        // turns proactive suggestions on keeps them.
        let config = Config {
            page_map_auto_suggest: true,
            ..Config::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let restored: Config = serde_json::from_str(&json).unwrap();
        assert!(restored.page_map_auto_suggest);
    }

    #[test]
    fn page_map_auto_suggest_tolerates_unknown_fields() {
        // Unknown/adjacent fields don't disturb the flag's serde default.
        let json = r#"{"page_map_auto_suggest": false, "some_future_field": 42}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert!(!config.page_map_auto_suggest);
    }

    // --- New sources/knowledge_path tests ---

    #[test]
    fn same_named_legacy_roots_have_stable_unique_ids() {
        let paths = vec![
            PathBuf::from("a/Notes"),
            PathBuf::from("b/Notes"),
            PathBuf::from("a/Notes"),
        ];
        let mut first = Config {
            watch_paths: paths.clone(),
            ..Config::default()
        };
        let mut second = Config {
            watch_paths: paths,
            ..Config::default()
        };
        first.migrate();
        second.migrate();
        assert_eq!(first.sources.len(), 2);
        assert_ne!(first.sources[0].id, first.sources[1].id);
        assert_eq!(
            first
                .sources
                .iter()
                .map(|source| &source.id)
                .collect::<Vec<_>>(),
            second
                .sources
                .iter()
                .map(|source| &source.id)
                .collect::<Vec<_>>()
        );
        first.migrate();
        assert_eq!(first.sources.len(), 2);
    }

    #[test]
    fn test_config_defaults_empty_sources() {
        let config: Config = serde_json::from_str("{}").unwrap();
        let mut config = config;
        config.migrate();
        assert!(config.sources.is_empty());
        assert!(config.knowledge_path.is_none());
    }

    #[test]
    fn test_config_watch_paths_migration() {
        let old_json = r#"{
            "watch_paths": ["/Users/x/docs", "/Users/x/notes"],
            "clipboard_enabled": false
        }"#;
        let mut config: Config = serde_json::from_str(old_json).unwrap();
        config.migrate();
        assert_eq!(config.sources.len(), 2);
        assert_eq!(config.sources[0].source_type, SourceType::Directory);
        assert_eq!(config.sources[0].path, PathBuf::from("/Users/x/docs"));
        assert_eq!(config.sources[1].path, PathBuf::from("/Users/x/notes"));
    }

    #[test]
    fn test_config_knowledge_path_default() {
        temp_env::with_vars(
            [
                ("WENLAN_DATA_DIR", None::<&str>),
                ("ORIGIN_DATA_DIR", None::<&str>),
            ],
            || {
                let config: Config = serde_json::from_str("{}").unwrap();
                let default_path = dirs::home_dir().unwrap().join(".wenlan/pages");
                assert_eq!(config.knowledge_path_or_default(), default_path);
            },
        );
    }

    /// The four Mac test runs of 2026-10-20: a scratch daemon with no
    /// `knowledge_path` in its own config used the real `~/.wenlan/pages`.
    #[test]
    fn isolated_data_root_keeps_default_pages_inside_it() {
        let scratch = tempfile::tempdir().unwrap();
        temp_env::with_vars(
            [
                ("WENLAN_DATA_DIR", Some(scratch.path())),
                ("ORIGIN_DATA_DIR", None),
            ],
            || {
                let config: Config = serde_json::from_str("{}").unwrap();
                assert_eq!(
                    config.knowledge_path_or_default(),
                    scratch.path().join("pages")
                );
                assert_eq!(isolated_data_root().as_deref(), Some(scratch.path()));
            },
        );
    }

    #[test]
    fn the_production_root_named_explicitly_is_not_isolated() {
        let base = tempfile::tempdir().unwrap();
        let production = vec![base.path().join("wenlan"), base.path().join("origin")];
        for root in &production {
            assert_eq!(isolated_root_among(root.clone(), &production), None);
        }
        let mut with_slash = production[0].clone().into_os_string();
        with_slash.push("/");
        assert_eq!(
            isolated_root_among(PathBuf::from(with_slash), &production),
            None
        );
        let scratch = base.path().join("scratch");
        assert_eq!(
            isolated_root_among(scratch.clone(), &production),
            Some(scratch)
        );
    }

    #[test]
    fn isolated_page_root_may_not_overlap_the_real_pages_folder() {
        let home = tempfile::tempdir().unwrap();
        let real = home.path().join(".wenlan/pages");
        std::fs::create_dir_all(&real).unwrap();
        let scratch = home.path().join("scratch");
        let protected = vec![real.clone()];

        for page_root in [real.clone(), real.join("sub"), home.path().join(".wenlan")] {
            let error = check_isolated_page_root(&scratch, &page_root, &protected).unwrap_err();
            assert!(error.contains(&real.display().to_string()), "{error}");
        }
        assert!(check_isolated_page_root(&scratch, &scratch.join("pages"), &protected).is_ok());
        assert!(check_isolated_page_root(
            &scratch,
            &home.path().join(".wenlan/pages-copy"),
            &protected
        )
        .is_ok());
    }

    #[test]
    fn ux_anywhere_25_an_isolated_run_keeps_out_of_the_visible_library_too() {
        let home = tempfile::tempdir().unwrap();
        let scratch = home.path().join("scratch");
        let protected = real_page_roots(home.path());
        let library = home.path().join("Wenlan");
        for page_root in [
            library.clone(),
            library.join("pages"),
            library.join("spaces/Work/pages"),
            library.join("memories"),
            library.join("knowledge"),
            home.path().join(".wenlan/pages"),
            // The same folder on most Macs and on Windows, and not there yet.
            home.path().join("wenlan/SPACES/Work/pages"),
        ] {
            check_isolated_page_root(&scratch, &page_root, &protected).unwrap_err();
        }
        // A checkout of this repository there can still hold its own scratch data.
        let checkout = library.join("target/tmp/pages");
        check_isolated_page_root(&scratch, &checkout, &protected).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_the_library_is_seen_before_the_folder_behind_it_is_there() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("Wenlan/spaces")).unwrap();
        let link = home.path().join("link");
        std::os::unix::fs::symlink(home.path().join("Wenlan/spaces"), &link).unwrap();
        check_isolated_page_root(
            &home.path().join("scratch"),
            &link.join("Work/pages"),
            &real_page_roots(home.path()),
        )
        .unwrap_err();
    }

    #[test]
    fn test_config_knowledge_path_custom() {
        let json = r#"{"knowledge_path": "/my/custom/path"}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(
            config.knowledge_path_or_default(),
            PathBuf::from("/my/custom/path")
        );
    }

    #[test]
    fn test_directory_source_paths() {
        let json = r#"{"sources": [
            {"id": "d1", "source_type": "directory", "path": "/a", "status": "Active", "last_sync": null, "file_count": 0, "memory_count": 0},
            {"id": "o1", "source_type": "obsidian", "path": "/b", "status": "Active", "last_sync": null, "file_count": 0, "memory_count": 0}
        ]}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        let paths = config.directory_source_paths();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0], PathBuf::from("/a"));
    }

    #[test]
    fn test_external_llm_api_key_roundtrip_and_default() {
        let cfg: Config = serde_json::from_str("{}").unwrap();
        assert!(cfg.external_llm_api_key.is_none());
        let cfg = Config {
            external_llm_api_key: Some("sk-test".into()),
            ..Config::default()
        };
        let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(restored.external_llm_api_key.as_deref(), Some("sk-test"));
    }

    #[test]
    fn test_stores_secret_covers_both_keys() {
        assert!(!stores_secret(&Config::default()));
        assert!(stores_secret(&Config {
            anthropic_api_key: Some("k".into()),
            ..Config::default()
        }));
        assert!(stores_secret(&Config {
            external_llm_api_key: Some("k".into()),
            ..Config::default()
        }));
    }
}
