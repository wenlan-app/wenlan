// SPDX-License-Identifier: Apache-2.0
//! HTTP client for talking to the origin daemon.
//!
//! Mirrors the relevant slice of `app/src/api.rs::WenlanClient` but uses
//! `anyhow::Result` (this is a CLI binary, not a Tauri command surface),
//! and reads `WENLAN_HOST` (full URL) instead of `WENLAN_PORT` so users can
//! point the CLI at a remote daemon over a tunnel.
//!
//! The methods exposed here are the subset the CLI subcommands need:
//! status, ping, search, recall, brief, store, list, agents.

use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderValue};

use crate::commands::page_tools::{in_an_ai_tools_shell, opened_by_an_ai_tool};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use wenlan_types::sidebar_order::SidebarOrder;
use wenlan_types::{
    repo_wiki::ProjectRuleProposal,
    requests::{
        AddEntityAliasRequest, ArchiveEntitiesRequest, EntitySelection, ExportFormat,
        ExportPagesRequest, ListEntitiesRequest, ListMemoriesRequest, MemoryProject,
        MergeEntityRequest, RestoreEntitiesRequest, SearchMemoryRequest, SetDefaultSpaceRequest,
        StoreMemoryRequest, UpdateAgentRequest,
    },
    responses::{
        AgentResponse, DefaultSpaceResponse, EntityAliasesResponse, EntityBulkResponse,
        ExportStats, HealthResponse, KnowledgePathResponse, ListEntitiesResponse,
        ListMemoriesResponse, MemoryDetailResponse, MergeEntityResponse, PageReadResponse,
        PendingRevisionItem, RevisionDismissResponse, SearchMemoryResponse, StoreMemoryResponse,
    },
    rulesync::{
        AdoptPreviewRequest, AdoptRequest, AdoptionPlan, PullbackDecision, PullbackPreview,
        RulesSyncReport, SharingPlan,
    },
    sources::Source,
    BriefHistoryResponse, BriefReadRequest, BriefReadResponse, BriefUpdateReceipt,
    BriefUpdateRequest, BriefVersionResponse, EntityDetail, OutboxDrainReport,
    PageSourceWithMemory, SessionRef, SESSION_HEADER,
};

/// The most pages the daemon lists as changed lately.
pub(crate) const RECENT_PAGES: usize = 100;

mod lint;
pub(crate) mod recovery;
pub use lint::origin_host_from_env;
pub use recovery::{
    connect_failure_line, for_a_person, is_another_program, is_connect_failure, plain_line,
};

pub(crate) const DEFAULT_HOST: &str = "http://127.0.0.1:7878";

/// Local mirror of the daemon's `SyncStatsResponse` (defined in `wenlan-server`,
/// which the CLI must not depend on). Typed so envelope drift fails loud rather
/// than silently deserializing into `serde_json::Value`. The trailing optional
/// fields carry `#[serde(default)]` so older/leaner daemon responses parse.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStats {
    pub files_found: usize,
    pub ingested: usize,
    pub skipped: usize,
    pub errors: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<String>,
    /// OKF sources only: queued files not yet prepared after this sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_files: Option<u64>,
    /// OKF sources only: files not yet handed to the queue after this sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_files: Option<u64>,
    /// Files and folders this sync stored nothing from, each with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_files: Vec<wenlan_types::responses::SkippedSourceFile>,
    /// How many files of a folder were left out for their kind or size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<u64>,
}

/// Local mirror of the daemon's `AmbientSweepReport`/`AmbientJobSweepResult`
/// (defined in `wenlan-server`, which the CLI must not depend on). Typed so
/// envelope drift fails loud rather than silently deserializing into
/// `serde_json::Value`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbientSweepReport {
    pub phases: Vec<AmbientJobSweepResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbientJobSweepResult {
    pub job: String,
    pub attempted: bool,
    pub selected: bool,
    pub llm_calls: usize,
    pub panicked: bool,
    pub elapsed_ms: u128,
}

/// The AI session this run of `wenlan` belongs to. `main` sets it once, so
/// every client sends it, the ones built to act as the person included.
static RUN_SESSION: std::sync::OnceLock<SessionRef> = std::sync::OnceLock::new();

pub fn set_run_session(session: Option<SessionRef>) {
    if let Some(session) = session {
        let _ = RUN_SESSION.set(session);
    }
}

/// The AI tool this run of `wenlan` was named as, set like [`RUN_SESSION`].
static RUN_AGENT: std::sync::OnceLock<HeaderValue> = std::sync::OnceLock::new();

pub fn set_run_agent(name: Option<&str>) {
    if let Some(name) = name.and_then(|name| HeaderValue::from_str(name).ok()) {
        let _ = RUN_AGENT.set(name);
    }
}

/// The HTTP client for a command that asks the daemon without a
/// [`WenlanClient`]: its requests name the run's AI tool and session too.
pub fn run_http_client() -> reqwest::Client {
    let mut headers = HeaderMap::new();
    if let Some(name) = RUN_AGENT.get() {
        headers.insert("x-agent-name", name.clone());
    }
    if let Some(value) = RUN_SESSION
        .get()
        .and_then(|session| HeaderValue::from_str(&session.to_string()).ok())
    {
        headers.insert(SESSION_HEADER, value);
    }
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .expect("building Wenlan HTTP client")
}

pub struct WenlanClient {
    base_url: String,
    http: reqwest::Client,
    headers: HeaderMap,
    recovery_enabled: bool,
    /// The AI session this process writes for, sent as `x-wenlan-session`.
    session: Option<SessionRef>,
    /// Set once the daemon has been told where the session ran.
    session_announced: tokio::sync::OnceCell<()>,
    /// Where the person key is read; `None` is the data root this command
    /// uses (`wenlan_core::config::data_root`).
    person_key_root: Option<std::path::PathBuf>,
    /// The person key found through the daemon's data root, so one command
    /// asks for it once however many page requests it makes.
    page_key: tokio::sync::OnceCell<String>,
}

/// The icon destination saved in daemon config. `None` means automatic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconOpenInPreference {
    App,
    Web,
}

/// Typed mirror of the relevant `/api/config` fields. The CLI does not depend
/// on the server crate, so unknown config fields are intentionally ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconOpenInConfig {
    #[serde(default)]
    pub open_in: Option<IconOpenInPreference>,
}

/// The one `/api/config` field `wenlan rules weekly` reads and writes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct WeeklyRulesConfig {
    #[serde(default)]
    weekly_rules_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IconOpenInSelection {
    App,
    Web,
    Auto,
}

impl WenlanClient {
    /// Create a client using `WENLAN_HOST` env var, or default to `http://127.0.0.1:7878`.
    pub fn from_env() -> Self {
        Self::from_env_with_context(None, None)
            .expect("empty Wenlan client context always builds valid headers")
    }

    /// Create a client that consistently identifies the caller and supplies
    /// client-local Space context through the common request headers.
    pub fn from_env_with_context(agent_name: Option<&str>, space: Option<&str>) -> Result<Self> {
        Self::from_env_with_options(agent_name, space, false)
    }

    /// Personal setup and project proposals require a direct connection to
    /// the local daemon. Its key lookup must never start the daemon.
    pub fn for_local_rules() -> Result<Self> {
        Self::from_env_with_options(None, None, true)
    }

    pub fn for_local_rules_with_identity(
        agent_name: Option<&str>,
        session: Option<&SessionRef>,
    ) -> Result<Self> {
        let mut client = Self::from_env_with_options(agent_name, None, true)?;
        if let Some(session) = session {
            client.headers.insert(
                SESSION_HEADER,
                HeaderValue::from_str(&session.to_string()).context("invalid session value")?,
            );
            client.http = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .default_headers(client.headers.clone())
                .build()
                .context("building Wenlan HTTP client")?;
        }
        Ok(client)
    }

    fn from_env_with_options(
        agent_name: Option<&str>,
        space: Option<&str>,
        local_rules: bool,
    ) -> Result<Self> {
        let base_url = origin_host_from_env();
        let mut http = reqwest::Client::builder();
        if local_rules {
            anyhow::ensure!(
                recovery::is_local_daemon_url(&base_url),
                "Use the Wenlan daemon on this computer for this rules command."
            );
            http = http.no_proxy().redirect(reqwest::redirect::Policy::none());
        }
        let mut headers = HeaderMap::new();
        if let Some(session) = RUN_SESSION.get() {
            headers.insert(
                SESSION_HEADER,
                HeaderValue::from_str(&session.to_string()).context("invalid session value")?,
            );
        }
        if let Some(agent_name) = agent_name {
            headers.insert(
                "x-agent-name",
                HeaderValue::from_str(agent_name).context("invalid --agent-name header value")?,
            );
        }
        if let Some(space) = space {
            headers.insert(
                "x-wenlan-space",
                HeaderValue::from_str(space).context("invalid Space header value")?,
            );
        }
        Ok(Self {
            base_url,
            http: http
                .default_headers(headers.clone())
                .build()
                .context("building Wenlan HTTP client")?,
            headers,
            recovery_enabled: !local_rules,
            session: None,
            session_announced: tokio::sync::OnceCell::new(),
            person_key_root: None,
            page_key: tokio::sync::OnceCell::new(),
        })
    }

    /// The same client writing to and reading from `space`.
    pub fn in_space(&self, space: Option<&str>) -> Result<Self> {
        let mut headers = self.headers.clone();
        headers.remove("x-wenlan-space");
        if let Some(space) = space {
            headers.insert(
                "x-wenlan-space",
                HeaderValue::from_str(space).context("invalid Space header value")?,
            );
        }
        Ok(Self {
            base_url: self.base_url.clone(),
            http: reqwest::Client::builder()
                .default_headers(headers.clone())
                .build()
                .context("building Wenlan HTTP client")?,
            headers,
            recovery_enabled: self.recovery_enabled,
            session: self.session.clone(),
            session_announced: tokio::sync::OnceCell::new(),
            person_key_root: self.person_key_root.clone(),
            page_key: self.page_key.clone(),
        })
    }

    /// A client for `base_url` with no identity headers, for tests in other
    /// modules that must never reach the real daemon.
    #[cfg(test)]
    pub(crate) fn for_test(base_url: &str) -> Self {
        Self {
            base_url: base_url.to_string(),
            http: reqwest::Client::new(),
            headers: HeaderMap::new(),
            recovery_enabled: false,
            session: None,
            session_announced: tokio::sync::OnceCell::new(),
            person_key_root: None,
            page_key: tokio::sync::OnceCell::new(),
        }
    }

    /// Read the person key from `root` instead of the data root, for tests.
    #[cfg(test)]
    pub(crate) fn with_person_key_root(mut self, root: &std::path::Path) -> Self {
        self.person_key_root = Some(root.to_path_buf());
        self
    }

    /// Attribute this client's writes to an AI session by sending
    /// `x-wenlan-session` on every request (the daemon reads it on writes and on
    /// the lookups the session card lists: search, recall, Brief and note reads).
    pub fn with_session(mut self, session: Option<SessionRef>) -> Result<Self> {
        if let Some(session) = &session {
            self.headers.insert(
                SESSION_HEADER,
                HeaderValue::from_str(&session.to_string()).context("invalid session value")?,
            );
            self.http = reqwest::Client::builder()
                .default_headers(self.headers.clone())
                .build()
                .context("building Wenlan HTTP client")?;
        }
        self.session = session;
        Ok(self)
    }

    /// A client for a request made as the person: of the default headers only
    /// the session goes with it.
    fn own_client(&self) -> reqwest::ClientBuilder {
        let mut headers = HeaderMap::new();
        if let Some(session) = self.headers.get(SESSION_HEADER) {
            headers.insert(SESSION_HEADER, session.clone());
        }
        reqwest::Client::builder().default_headers(headers)
    }

    /// The session this client writes for, if any.
    pub fn session(&self) -> Option<&SessionRef> {
        self.session.as_ref()
    }

    /// Tell the daemon where the session ran, once per process, before the
    /// first write. Best effort and short: failure never fails the write, and
    /// the daemon creates the session from the write's header regardless.
    async fn announce_session(&self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let _ = self
            .session_announced
            .get_or_try_init(|| async {
                let session = session.clone();
                let request = tokio::task::spawn_blocking(move || {
                    wenlan_types::session_context::build_upsert_request(
                        &session,
                        wenlan_types::session_context::process_work_context(),
                        &wenlan_types::session_context::TranscriptRoots::from_env(dirs::home_dir()),
                    )
                })
                .await
                .map_err(|_| ())?;
                let url = format!("{}/api/sessions", self.base_url);
                match self
                    .http
                    .post(&url)
                    .json(&request)
                    .timeout(std::time::Duration::from_secs(3))
                    .send()
                    .await
                {
                    // Any answer means the daemon was reachable; a connect
                    // failure stays retryable by a later write.
                    Ok(_) => Ok(()),
                    Err(_) => Err(()),
                }
            })
            .await;
    }

    /// Enable or disable recovery by starting the registered daemon service
    /// after a connection failure. Environment opt-out still applies when
    /// recovery is enabled here.
    pub fn with_recovery(mut self, enabled: bool) -> Self {
        self.recovery_enabled = enabled;
        self
    }

    /// True when this client's base URL is a loopback daemon. Callers must
    /// gate offline fallbacks (outbox queueing, offline Space resolution) on
    /// this — a connect failure against a remote host is a real error, never
    /// grounds to queue locally or guess a Space.
    pub fn is_local(&self) -> bool {
        recovery::is_local_daemon_url(&self.base_url)
    }

    /// The daemon URL this client talks to (from `WENLAN_HOST`, else the default).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// True when this client talks to the default local daemon, i.e. `WENLAN_HOST`
    /// does not select another one.
    pub fn is_default_host(&self) -> bool {
        self.base_url == DEFAULT_HOST
    }

    async fn send(&self, req: reqwest::RequestBuilder, what: &str) -> Result<reqwest::Response> {
        let retry = if recovery::autostart_allowed_from_env(self.recovery_enabled)
            && recovery::is_local_daemon_url(&self.base_url)
        {
            req.try_clone()
        } else {
            None
        };
        let response = req.send().await;
        match response {
            Ok(response) => {
                // Wenlan answers a request it took in JSON. Anything else can
                // be another program on its port, so ask before trusting it.
                if !answered_in_json(&response) {
                    if let Some(another) = recovery::another_program_at(&self.base_url).await {
                        return Err(another.into());
                    }
                }
                Ok(response)
            }
            Err(error) if error.is_connect() => {
                let Some(retry) = retry else {
                    return Err(error)
                        .with_context(|| what.to_owned())
                        .with_context(|| recovery::connect_failure_hint(&self.base_url));
                };
                let original = anyhow::Error::new(error).context(what.to_owned());
                if let Err(recovery_error) = recovery::recover(&self.base_url).await {
                    let said = original.context(format!("{recovery_error:#}"));
                    // Off or never set up already says the one command to run.
                    return Err(if recovery_error.is::<recovery::NotStarted>() {
                        said
                    } else {
                        said.context(
                            "the daemon did not come up on its own — run `wenlan doctor` to see why",
                        )
                    });
                }
                retry
                    .send()
                    .await
                    .with_context(|| what.to_owned())
                    .with_context(|| {
                        format!(
                            "the daemon was started but {} still does not answer — run `wenlan doctor`",
                            self.base_url
                        )
                    })
            }
            Err(error) => {
                if !error.is_timeout() {
                    if let Some(another) = recovery::another_program_at(&self.base_url).await {
                        return Err(another.into());
                    }
                    if self.is_local() && error.is_request() {
                        return Err(recovery::StoppedMidway {
                            // A search is a POST that changes nothing.
                            reading: what.starts_with("GET ") || what.contains("/search "),
                        }
                        .into());
                    }
                }
                Err(error).with_context(|| what.to_owned())
            }
        }
    }

    // ===== Generic request helpers =====
    //
    // Every endpoint below is build-url / send / error_for_status / deserialize,
    // differing only in verb, path, request body, and response type. These
    // helpers hold that sequence once; each public method is a path expression
    // plus one delegating call. `hint_daemon_running` on `get_json` preserves
    // the "(is the daemon running?)" hint that health/list_sources/
    // list_pending_revisions/get_memory_detail carried before this existed —
    // the other GETs did not have it and still don't. The `.context("parsing
    // ... response")` text below is now generic ("parsing {path} response")
    // rather than each endpoint's previous literal wording; nothing in
    // crates/wenlan-cli/tests asserts the old text.

    pub(crate) async fn run_page_get(path: &str) -> Result<reqwest::RequestBuilder> {
        let agent = RUN_AGENT.get().and_then(|name| name.to_str().ok());
        Self::from_env_with_context(agent, None)?
            .page_request(reqwest::Method::GET, path)
            .await
    }

    async fn page_request(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder> {
        let url = format!("{}{path}", self.base_url);
        // A terminal too, as every other step of the person's own: an AI tool
        // whose shell is not known by name runs this with none.
        if self.is_the_persons_command()
            && (cfg!(test) || crate::commands::person_way::in_a_terminal())
            && RUN_AGENT.get().is_none()
            && !self.headers.contains_key(SESSION_HEADER)
            && self.is_local()
        {
            let key = match self.page_key.get() {
                Some(key) => Some(key.clone()),
                None => self.person_key().await,
            };
            if let Some(key) = key {
                let http = reqwest::Client::builder()
                    .default_headers(self.headers.clone())
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()?;
                return Ok(http
                    .request(method, url)
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(wenlan_types::requests::PERSON_KEY_HEADER, key));
            }
        }
        Ok(self.http.request(method, url))
    }

    /// Send a request about a page, as the person when they typed the command.
    pub(crate) async fn page_json<B: Serialize, R: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<R> {
        let url = format!("{}{path}", self.base_url);
        let what = format!("{method} {url} failed (is the daemon running?)");
        let mut request = self.page_request(method, path).await?;
        if let Some(body) = body {
            request = request.json(body);
        }
        let resp = ensure_ok(self.send(request, &what).await?, &url).await?;
        self.answer_of(resp, path).await
    }

    /// A change that can touch a page, asked as the person's when they typed it.
    async fn typed_json<R: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<R> {
        if cfg!(test) || crate::commands::person_way::in_a_terminal() {
            return self.page_json(method, path, None::<&()>).await;
        }
        let url = format!("{}{path}", self.base_url);
        let what = format!("{method} {url} failed (is the daemon running?)");
        let resp = self.send(self.http.request(method, &url), &what).await?;
        self.answer_of(ensure_ok(resp, &url).await?, path).await
    }

    /// GET `path` (e.g. "/api/health") and deserialize the JSON response.
    pub(crate) async fn get_json<R: DeserializeOwned>(
        &self,
        path: &str,
        hint_daemon_running: bool,
    ) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        let what = if hint_daemon_running {
            format!("GET {} failed (is the daemon running?)", url)
        } else {
            format!("GET {} failed", url)
        };
        let request = if path.starts_with("/api/pages")
            || path.starts_with("/api/activities?")
            || path.starts_with("/api/steep/new?")
            || path.starts_with("/api/memory/pending-revisions?")
        {
            self.page_request(reqwest::Method::GET, path).await?
        } else {
            self.http.get(&url)
        };
        let resp = self.send(request, &what).await?;
        let resp = ensure_ok(resp, &url).await?;
        self.answer_of(resp, path).await
    }

    /// The JSON answer to `path`. One this command cannot read can come from
    /// another program on Wenlan's port that says yes to everything.
    async fn answer_of<R: DeserializeOwned>(
        &self,
        resp: reqwest::Response,
        path: &str,
    ) -> Result<R> {
        match resp.json().await {
            Ok(answer) => Ok(answer),
            Err(error) => {
                if let Some(another) = recovery::another_program_at(&self.base_url).await {
                    return Err(another.into());
                }
                Err(error).with_context(|| format!("parsing {path} response"))
            }
        }
    }

    /// POST `path` with a JSON `body` and deserialize the JSON response.
    async fn post_json<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        let request = if path == "/api/brief" {
            self.page_request(reqwest::Method::POST, path).await?
        } else {
            self.http.post(&url)
        };
        let resp = self
            .send(request.json(body), &format!("POST {} failed", url))
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        self.answer_of(resp, path).await
    }

    /// POST `path` with no body and deserialize the JSON response.
    async fn post_empty_json<R: DeserializeOwned>(&self, path: &str) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send(self.http.post(&url), &format!("POST {} failed", url))
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        self.answer_of(resp, path).await
    }

    /// PUT `path` with a JSON `body` and deserialize the JSON response.
    async fn put_json<B: Serialize, R: DeserializeOwned>(&self, path: &str, body: &B) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        let request = if path.starts_with("/api/pages/") {
            self.page_request(reqwest::Method::PUT, path).await?
        } else {
            self.http.put(&url)
        };
        let resp = self
            .send(request.json(body), &format!("PUT {} failed", url))
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        self.answer_of(resp, path).await
    }

    /// PATCH `path` with a JSON `body` and deserialize the JSON response.
    async fn patch_json<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send(
                self.http.patch(&url).json(body),
                &format!("PATCH {} failed", url),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        self.answer_of(resp, path).await
    }

    /// POST `path` with a JSON `body`, treating any 2xx as success and
    /// discarding the response body.
    async fn post_ok<B: Serialize>(&self, path: &str, body: &B) -> Result<()> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send(
                self.http.post(&url).json(body),
                &format!("POST {} failed", url),
            )
            .await?;
        ensure_ok(resp, &url).await?;
        Ok(())
    }

    /// DELETE `path`, treating any 2xx as success and discarding the response body.
    async fn delete_ok(&self, path: &str) -> Result<()> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send(self.http.delete(&url), &format!("DELETE {} failed", url))
            .await?;
        ensure_ok(resp, &url).await?;
        Ok(())
    }

    /// GET /api/health — daemon liveness + version.
    pub async fn health(&self) -> Result<HealthResponse> {
        self.get_json("/api/health", true).await
    }

    /// GET `/api/config`'s icon destination preference (`null` means auto).
    pub async fn icon_open_in(&self) -> Result<IconOpenInConfig> {
        self.get_json("/api/config", true).await
    }

    /// PUT the icon destination preference. `auto` is stored as JSON null by
    /// the daemon, matching the GET representation.
    pub async fn set_icon_open_in(&self, open_in: IconOpenInSelection) -> Result<IconOpenInConfig> {
        #[derive(Serialize)]
        struct Request {
            open_in: IconOpenInSelection,
        }
        self.put_json("/api/config", &Request { open_in }).await
    }

    /// Whether "Learn from the week" (UX-SKILL-54) is on.
    pub async fn weekly_rules(&self) -> Result<bool> {
        let config: WeeklyRulesConfig = self.get_json("/api/config", true).await?;
        Ok(config.weekly_rules_enabled)
    }

    /// Turn "Learn from the week" on or off, and say what the daemon kept.
    pub async fn set_weekly_rules(&self, on: bool) -> Result<()> {
        #[derive(Serialize)]
        struct Request {
            weekly_rules_enabled: bool,
        }
        let saved: WeeklyRulesConfig = self
            .put_json(
                "/api/config",
                &Request {
                    weekly_rules_enabled: on,
                },
            )
            .await?;
        anyhow::ensure!(
            saved.weekly_rules_enabled == on,
            "The running Wenlan does not support this yet. Update it first."
        );
        Ok(())
    }

    /// POST /api/memory/search — semantic recall for one query. With no AI
    /// tool or session named it goes with the person key, so the daemon returns
    /// the person's pages too; without a key it still finds memories.
    pub async fn recall(&self, query: String, limit: usize) -> Result<SearchMemoryResponse> {
        let request = SearchMemoryRequest {
            query,
            limit,
            memory_type: None,
            space: None,
            source_agent: None,
            rerank: false,
        };
        self.announce_session().await;
        let path = "/api/memory/search";
        let url = format!("{}{path}", self.base_url);
        let post = self
            .page_request(reqwest::Method::POST, path)
            .await?
            .json(&request);
        let resp = self.send(post, &format!("POST {url} failed")).await?;
        self.answer_of(ensure_ok(resp, &url).await?, path).await
    }

    /// Whether this client reads one Space (it sends `x-wenlan-space`).
    pub fn is_space_scoped(&self) -> bool {
        self.headers.contains_key("x-wenlan-space")
    }

    /// The same recall with no Space (an empty `x-wenlan-space` reads as none),
    /// to say whether other Spaces hold matches when this one holds none.
    pub async fn recall_outside_space(
        &self,
        query: String,
        limit: usize,
    ) -> Result<SearchMemoryResponse> {
        let request = SearchMemoryRequest {
            query,
            limit,
            memory_type: None,
            space: None,
            source_agent: None,
            rerank: false,
        };
        let url = format!("{}/api/memory/search", self.base_url);
        let resp = self
            .send(
                self.page_request(reqwest::Method::POST, "/api/memory/search")
                    .await?
                    .header("x-wenlan-space", "")
                    .json(&request),
                &format!("POST {url} failed"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/memory/search response")
    }

    /// POST /api/brief — complete Brief plus optional same-Space recall.
    pub async fn brief(&self, request: &BriefReadRequest) -> Result<BriefReadResponse> {
        self.announce_session().await;
        self.post_json("/api/brief", request).await
    }

    /// PATCH /api/brief — item-level handoff deltas.
    pub async fn update_brief(&self, request: &BriefUpdateRequest) -> Result<BriefUpdateReceipt> {
        self.announce_session().await;
        self.patch_json("/api/brief", request).await
    }

    /// POST /api/handoff — the canonical handoff write contract.
    pub async fn handoff(
        &self,
        request: &wenlan_types::HandoffRequest,
        session: Option<&SessionRef>,
    ) -> Result<wenlan_types::HandoffReceipt> {
        if session == self.session.as_ref() {
            self.announce_session().await;
        } else if self.session.is_some() && session.is_some() {
            // The file's session replaces the caller's header below, so the
            // daemon is asked as the caller before anything is sent.
            self.health().await?;
        }
        let url = format!("{}/api/handoff", self.base_url);
        let mut builder = self.http.post(&url).json(request);
        if let Some(session) = session {
            builder = builder.header(SESSION_HEADER, session.to_string());
        }
        let response = self.send(builder, &format!("POST {url} failed")).await?;
        ensure_ok(response, &url)
            .await?
            .json()
            .await
            .context("parsing /api/handoff response")
    }

    /// GET /api/brief/plain — the plain lines the web shows for the Brief.
    pub async fn brief_plain(&self) -> Result<wenlan_types::BriefPlainView> {
        self.get_json("/api/brief/plain", true).await
    }

    /// GET /api/brief/history — past Brief updates, newest first.
    pub async fn brief_history(&self, limit: usize) -> Result<BriefHistoryResponse> {
        self.get_json(&format!("/api/brief/history?limit={limit}"), true)
            .await
    }

    /// GET /api/brief/history/{version} — the Brief as of one past update.
    pub async fn brief_version(&self, version: i64) -> Result<BriefVersionResponse> {
        self.get_json(&format!("/api/brief/history/{version}"), true)
            .await
    }

    /// POST /api/memory/store — write a memory.
    pub async fn store(
        &self,
        content: String,
        memory_type: Option<String>,
    ) -> Result<StoreMemoryResponse> {
        let req = Self::store_request(content, memory_type);
        self.announce_session().await;
        self.post_json("/api/memory/store", &req).await
    }

    pub fn store_request(content: String, memory_type: Option<String>) -> StoreMemoryRequest {
        StoreMemoryRequest {
            content,
            memory_type,
            space: (None).into(),
            source_agent: None,
            title: None,
            confidence: None,
            supersedes: None,
            entity: None,
            entity_type: None,
            entity_id: None,
            structured_fields: None,
            retrieval_cue: None,
            said: None,
        }
    }

    /// POST /api/outbox/drain — ask the daemon to replay queued envelopes.
    pub async fn drain_outbox(&self) -> Result<OutboxDrainReport> {
        self.post_empty_json("/api/outbox/drain").await
    }

    /// POST /api/ambient/sweep — force one bounded pass over every ambient
    /// job type, bypassing the idle/resource gate (each job's own per-call
    /// slice bound is unchanged). Document and Citation phases can call the
    /// on-device LLM, so a full lap can legitimately take minutes; this
    /// request gets its own generous timeout rather than the client's
    /// default, which is sized for ordinary sub-second daemon calls.
    pub async fn sweep_ambient(&self) -> Result<AmbientSweepReport> {
        const SWEEP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
        let url = format!("{}/api/ambient/sweep", self.base_url);
        let resp = self
            .send(
                self.http.post(&url).timeout(SWEEP_TIMEOUT),
                &format!("POST {url} failed"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/ambient/sweep response")
    }

    /// POST /api/steep — run every Steep phase once now, page writing
    /// included, with the models chosen in `wenlan steep configure`. A full
    /// pass on an on-device model can take many minutes (the daemon's own
    /// deadline for it is 20), so the request waits longer than that.
    pub async fn run_steep(&self) -> Result<wenlan_types::responses::SteepResponse> {
        const STEEP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25 * 60);
        let url = format!("{}/api/steep", self.base_url);
        let resp = self
            .send(
                self.http.post(&url).timeout(STEEP_TIMEOUT),
                &format!("POST {url} failed"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json().await.context("parsing /api/steep response")
    }

    /// GET /api/sources — list registered sources.
    pub async fn list_sources(&self) -> Result<Vec<Source>> {
        self.get_json("/api/sources", true).await
    }

    /// GET /api/sources/{id}/unreadable-files — its files that were not read,
    /// or have no page yet, with why.
    pub async fn unreadable_files(
        &self,
        id: &str,
    ) -> Result<Vec<wenlan_types::sources::UnreadableFile>> {
        self.get_json(&format!("/api/sources/{id}/unreadable-files"), true)
            .await
    }

    /// GET /api/github/sign-in, as the person: who is signed in to GitHub.
    pub async fn github_sign_in(&self) -> Result<wenlan_types::github_sign_in::GithubSignInStatus> {
        self.get_local_as_person("/api/github/sign-in").await
    }

    /// POST /api/github/sign-in/start: a short code to type on GitHub.
    pub async fn github_sign_in_start(
        &self,
    ) -> Result<wenlan_types::github_sign_in::GithubSignInStatus> {
        self.post_json_as_person(
            "/api/github/sign-in/start",
            &serde_json::json!({}),
            None,
            true,
        )
        .await
    }

    /// POST /api/github/sign-in/check: whether the code was used.
    pub async fn github_sign_in_check(
        &self,
    ) -> Result<wenlan_types::github_sign_in::GithubSignInStatus> {
        self.post_json_as_person(
            "/api/github/sign-in/check",
            &serde_json::json!({}),
            None,
            true,
        )
        .await
    }

    /// POST /api/github/sign-out.
    pub async fn github_sign_out(
        &self,
    ) -> Result<wenlan_types::github_sign_in::GithubSignInStatus> {
        self.post_json_as_person("/api/github/sign-out", &serde_json::json!({}), None, true)
            .await
    }

    /// POST /api/linked-vaults: make a folder's notes pages.
    pub async fn link_vault(
        &self,
        path: &str,
    ) -> Result<wenlan_types::responses::LinkedVaultsResponse> {
        let request = wenlan_types::requests::LinkVaultRequest {
            path: path.to_owned(),
        };
        self.post_json_as_person("/api/linked-vaults", &request, None, true)
            .await
    }

    /// POST /api/linked-vaults/github: connect a linked folder, or stop.
    pub async fn connect_folder_to_github(
        &self,
        path: &str,
        on: bool,
    ) -> Result<wenlan_types::responses::LinkedVaultsResponse> {
        let request = wenlan_types::github_folder::ConnectFolderRequest {
            path: path.to_owned(),
            on,
        };
        self.post_json_as_person("/api/linked-vaults/github", &request, None, true)
            .await
    }

    /// POST /api/linked-vaults/github/sync: look at a connected folder now.
    /// The first time can take as long as sending all of it.
    pub async fn sync_folder_with_github(
        &self,
        path: &str,
        may_delete: wenlan_types::github_folder::MayDelete,
    ) -> Result<wenlan_types::responses::LinkedVaultsResponse> {
        let request = wenlan_types::github_folder::SyncFolderRequest {
            path: path.to_owned(),
            may_delete,
        };
        self.post_json_as_person("/api/linked-vaults/github/sync", &request, None, true)
            .await
    }

    /// GET /api/library/github: whether the library is kept on GitHub.
    pub async fn library_on_github(&self) -> Result<wenlan_types::github_folder::LibraryOnGithub> {
        self.get_local_as_person("/api/library/github").await
    }

    /// POST /api/library/github: keep the library in this repository. The
    /// first time can take as long as sending all of it.
    pub async fn keep_library_on_github(
        &self,
        repository: &str,
        bring_together: Option<String>,
    ) -> Result<wenlan_types::github_folder::LibraryOnGithub> {
        let request = wenlan_types::github_folder::ConnectLibraryRequest {
            repository: Some(repository.to_owned()),
            bring_together,
        };
        self.post_json_as_person("/api/library/github", &request, None, true)
            .await
    }

    /// POST /api/library/github/sync: bring both sides together now.
    pub async fn sync_library_with_github(
        &self,
        may_delete: wenlan_types::github_folder::MayDelete,
    ) -> Result<wenlan_types::github_folder::LibraryOnGithub> {
        let request = wenlan_types::github_folder::SyncLibraryRequest { may_delete };
        self.post_json_as_person("/api/library/github/sync", &request, None, true)
            .await
    }

    /// DELETE /api/library/shared: stop syncing the library from here.
    pub async fn stop_syncing_library(&self) -> Result<()> {
        let path = "/api/library/shared";
        let nothing = None::<&()>;
        let _: wenlan_types::responses::SuccessResponse = self
            .local_as_person(reqwest::Method::DELETE, path, nothing)
            .await?;
        Ok(())
    }

    /// GET /api/account: the person's Wenlan account.
    pub async fn account(&self) -> Result<wenlan_types::account::AccountStatus> {
        self.get_local_as_person("/api/account").await
    }

    /// POST /api/account: sign in to it again, with the GitHub sign-in there is.
    pub async fn sign_in_to_account(&self) -> Result<wenlan_types::account::AccountStatus> {
        self.local_as_person(reqwest::Method::POST, "/api/account", None::<&()>)
            .await
    }

    /// DELETE /api/account/computers/{id}: sign that computer out.
    pub async fn remove_account_computer(
        &self,
        id: &str,
    ) -> Result<wenlan_types::account::AccountStatus> {
        // The service gave it, but it goes into an address.
        anyhow::ensure!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "that is not a computer's id"
        );
        let path = format!("/api/account/computers/{id}");
        self.local_as_person(reqwest::Method::DELETE, &path, None::<&()>)
            .await
    }

    /// DELETE /api/account: delete the account and sign out here.
    pub async fn delete_account(&self) -> Result<wenlan_types::account::AccountStatus> {
        self.local_as_person(reqwest::Method::DELETE, "/api/account", None::<&()>)
            .await
    }

    /// GET /api/linked-vaults — the linked vaults, and what each one keeps.
    pub async fn linked_vaults(&self) -> Result<wenlan_types::responses::LinkedVaultsResponse> {
        self.get_json("/api/linked-vaults", true).await
    }

    /// POST /api/sources — register a source. Returns the created `Source`.
    pub async fn add_source(&self, source_type: &str, path: &str) -> Result<Source> {
        let req = serde_json::json!({ "source_type": source_type, "path": path });
        self.post_json("/api/sources", &req).await
    }

    /// POST /api/ingest/webpage (or `/create`) — save a document under its link.
    pub async fn save_source(
        &self,
        req: &wenlan_types::requests::IngestWebpageRequest,
    ) -> Result<wenlan_types::responses::IngestResponse> {
        let path = if req.create_only {
            "/api/ingest/webpage/create"
        } else {
            "/api/ingest/webpage"
        };
        self.post_json(path, req).await
    }

    /// GET /api/steep/new — how many items of material in the caller's scope
    /// no page uses yet.
    pub async fn new_material_total(&self) -> Result<u32> {
        let list: wenlan_types::SteepNewListResponse =
            self.get_json("/api/steep/new?limit=1", false).await?;
        Ok(list.total)
    }

    /// POST /api/import/chat-export — bring in a ChatGPT or Claude export ZIP.
    pub async fn import_chat_export(
        &self,
        path: &str,
    ) -> Result<wenlan_types::import::ImportChatExportResponse> {
        self.post_json(
            "/api/import/chat-export",
            &wenlan_types::import::ImportChatExportRequest { path: path.into() },
        )
        .await
    }

    /// POST /api/sources/{id}/sync — sync a registered source, returning stats.
    pub async fn sync_source(&self, id: &str) -> Result<SyncStats> {
        self.post_empty_json(&format!("/api/sources/{}/sync", id))
            .await
    }

    /// POST /api/memory/list — list memories with optional filters.
    pub async fn list(
        &self,
        limit: Option<usize>,
        memory_type: Option<String>,
        confirmed: Option<bool>,
        held: bool,
    ) -> Result<ListMemoriesResponse> {
        let req = build_list_request(limit, memory_type, confirmed, held);
        self.post_json("/api/memory/list", &req).await
    }

    /// The memories of one project, as the person.
    pub async fn list_project(
        &self,
        mut req: ListMemoriesRequest,
        project: MemoryProject,
    ) -> Result<ListMemoriesResponse> {
        req.project = Some(project);
        self.post_json_as_person("/api/memory/list", &req, None, true)
            .await
    }

    /// POST /api/memory/sort-topics: start sorting one project, as the person.
    pub async fn sort_topics(
        &self,
        project: MemoryProject,
    ) -> Result<wenlan_types::ai_memory_import::MemoryTopicSort> {
        let req = wenlan_types::ai_memory_import::SortTopicsRequest { project };
        self.post_json_as_person("/api/memory/sort-topics", &req, None, true)
            .await
    }

    /// GET /api/memory/noted-by: every memory by AI tool and by project, as
    /// the person.
    pub async fn memory_sources(&self) -> Result<wenlan_types::ai_memory_import::AiMemorySources> {
        self.get_local_as_person("/api/memory/noted-by").await
    }

    /// GET /api/import/ai-memory — what AI tools remember on this computer,
    /// and following, with what came in from each tool. Counts only.
    pub async fn ai_memory_status(
        &self,
    ) -> Result<wenlan_types::ai_memory_import::AiMemoryImportStatus> {
        self.get_json("/api/import/ai-memory", true).await
    }

    /// POST /api/import/ai-memory — the person starts following (or reads
    /// the tools now).
    pub async fn ai_memory_start(
        &self,
    ) -> Result<wenlan_types::ai_memory_import::AiMemoryImportSummary> {
        self.post_json_as_person("/api/import/ai-memory", &serde_json::json!({}), None, true)
            .await
    }

    /// POST /api/import/ai-memory/undo — the person stops following.
    pub async fn ai_memory_stop(
        &self,
    ) -> Result<wenlan_types::ai_memory_import::AiMemoryImportUndo> {
        self.post_json_as_person(
            "/api/import/ai-memory/undo",
            &serde_json::json!({}),
            None,
            true,
        )
        .await
    }

    /// POST /api/import/ai-memory/undo-tool — the person takes back what
    /// following brought in from one tool.
    pub async fn ai_memory_undo_tool(
        &self,
        tool: &str,
    ) -> Result<wenlan_types::ai_memory_import::AiMemoryToolUndo> {
        self.post_json_as_person(
            "/api/import/ai-memory/undo-tool",
            &wenlan_types::ai_memory_import::AiMemoryToolRequest { tool: tool.into() },
            None,
            true,
        )
        .await
    }

    /// POST /api/import/ai-memory/follow-tool — the person follows a tool
    /// again.
    pub async fn ai_memory_follow_tool(
        &self,
        tool: &str,
    ) -> Result<wenlan_types::ai_memory_import::AiMemoryImportSummary> {
        self.post_json_as_person(
            "/api/import/ai-memory/follow-tool",
            &wenlan_types::ai_memory_import::AiMemoryToolRequest { tool: tool.into() },
            None,
            true,
        )
        .await
    }

    /// POST /api/import/ai-memory/told — asks whether this is the surface
    /// that tells the person, once, that following brought something in.
    /// The notice comes back only to the one call that marks it told.
    pub async fn ai_memory_told(&self) -> Result<wenlan_types::ai_memory_import::AiMemoryTold> {
        self.post_json("/api/import/ai-memory/told", &serde_json::json!({}))
            .await
    }

    /// `GET /api/about-you`
    pub async fn about_you(&self) -> Result<wenlan_types::about_you::AboutYou> {
        self.get_json("/api/about-you", false).await
    }

    /// `POST /api/about-you/change`
    pub async fn change_about_you(
        &self,
        request: &wenlan_types::about_you::AboutYouChangeRequest,
    ) -> Result<wenlan_types::about_you::AboutYouChanged> {
        self.post_json("/api/about-you/change", request).await
    }

    /// `POST /api/about-you/undo`
    pub async fn undo_about_you(
        &self,
        request: &wenlan_types::about_you::AboutYouUndoRequest,
    ) -> Result<wenlan_types::about_you::AboutYouChanged> {
        self.post_json("/api/about-you/undo", request).await
    }

    /// GET /api/agents — list registered agents.
    pub async fn list_agents(&self) -> Result<Vec<AgentResponse>> {
        self.get_json("/api/agents", false).await
    }

    /// GET /api/agents/{name} — fetch a single agent.
    pub async fn get_agent(&self, name: &str) -> Result<AgentResponse> {
        self.get_json(&format!("/api/agents/{}", name), false).await
    }

    /// POST /api/spaces — register a new space.
    pub async fn create_space(&self, name: &str) -> Result<()> {
        self.post_ok("/api/spaces", &serde_json::json!({"name": name}))
            .await
    }

    /// The Space the person's repository uses, made now when it has none.
    pub async fn project_space(
        &self,
        project: wenlan_types::folder_space::Project,
    ) -> Result<wenlan_types::responses::CreatedSpace> {
        let request = wenlan_types::requests::CreateSpaceRequest::for_project(project);
        self.post_json("/api/spaces", &request).await
    }

    /// DELETE /api/spaces/{name} — remove the Space. Its pages and memories stay, unfiled.
    pub async fn delete_space(&self, name: &str) -> Result<()> {
        let url = self.team_url(&["api", "spaces", name], &[])?;
        let path = self.path_of(&url)?;
        let _: serde_json::Value = self.typed_json(reqwest::Method::DELETE, path).await?;
        Ok(())
    }

    /// [`Self::delete_space`] for a Space this computer hosts for a team: its
    /// members lose access, so only the person may.
    pub async fn delete_team_space(&self, name: &str) -> Result<()> {
        let url = self.team_url(&["api", "spaces", name], &[])?;
        let _: serde_json::Value = self
            .team_call_as_person(reqwest::Method::DELETE, url, None)
            .await?;
        Ok(())
    }

    /// DELETE /api/sources/{id} — stop reading a source. What it already
    /// brought in stays.
    pub async fn remove_source(&self, id: &str) -> Result<()> {
        self.delete_segments(&["api", "sources", id]).await
    }

    /// GET /api/indexed-files — everything Wenlan has taken in, saved links
    /// included.
    pub async fn list_indexed_files(&self) -> Result<Vec<wenlan_types::IndexedFileInfo>> {
        let response: wenlan_types::responses::IndexedFilesResponse =
            self.get_json("/api/indexed-files", true).await?;
        Ok(response.files)
    }

    /// DELETE /api/documents/{source}/{source_id} — delete Wenlan's saved copy
    /// of one document (a saved link is `webpage`, keyed by its link).
    pub async fn delete_document(&self, source: &str, source_id: &str) -> Result<()> {
        self.delete_segments(&["api", "documents", source, source_id])
            .await
    }

    /// DELETE the URL made of `segments` (each one escaped), treating any 2xx as success.
    async fn delete_segments(&self, segments: &[&str]) -> Result<()> {
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(segments.iter().copied());
        let url = String::from(url);
        let resp = self
            .send(self.http.delete(&url), &format!("DELETE {url} failed"))
            .await?;
        ensure_ok(resp, &url).await?;
        Ok(())
    }

    /// POST /api/spaces/{from}/move-to/{to} — bulk reassign memories from one space to another.
    pub async fn move_space(&self, from: &str, to: &str) -> Result<usize> {
        let path = format!("/api/spaces/{from}/move-to/{to}");
        let json: serde_json::Value = self.typed_json(reqwest::Method::POST, &path).await?;
        Ok(json["affected"].as_u64().unwrap_or(0) as usize)
    }

    /// GET /api/spaces — fetch a single space by name (filters from list).
    pub async fn get_space(&self, name: &str) -> Result<wenlan_types::Space> {
        let spaces = self.list_spaces().await?;
        spaces
            .into_iter()
            .find(|s| s.name == name)
            .ok_or_else(|| anyhow::anyhow!("space '{}' not found", name))
    }

    /// GET /api/spaces — list all spaces.
    pub async fn list_spaces(&self) -> Result<Vec<wenlan_types::Space>> {
        self.get_json("/api/spaces", false).await
    }

    /// GET /api/spaces/default — fetch the daemon-owned default save Space.
    pub async fn get_default_space(&self) -> Result<DefaultSpaceResponse> {
        self.get_json("/api/spaces/default", false).await
    }

    /// PUT /api/spaces/default — replace the daemon-owned default save Space.
    pub async fn set_default_space(&self, space_id: String) -> Result<DefaultSpaceResponse> {
        self.put_json("/api/spaces/default", &SetDefaultSpaceRequest { space_id })
            .await
    }

    /// DELETE /api/spaces/default — clear the daemon-owned default save Space.
    pub async fn clear_default_space(&self) -> Result<()> {
        self.delete_ok("/api/spaces/default").await
    }

    /// GET /api/sidebar/order — the person's own order of Spaces and folders.
    pub async fn get_sidebar_order(&self) -> Result<SidebarOrder> {
        self.get_json("/api/sidebar/order", false).await
    }

    /// PUT /api/sidebar/order — replace that order.
    pub async fn set_sidebar_order(&self, order: &SidebarOrder) -> Result<SidebarOrder> {
        self.put_json("/api/sidebar/order", order).await
    }

    /// GET /api/knowledge/folders — every folder pages are kept in.
    pub async fn list_folders(&self) -> Result<wenlan_types::responses::KnowledgeFoldersResponse> {
        self.get_json("/api/knowledge/folders", false).await
    }

    /// PUT /api/pages/{id}/review-required — set or clear a page's review
    /// lock. While set, every machine write to the page is staged as a
    /// revision card; your own edits are unaffected.
    pub async fn set_page_review_required(
        &self,
        page_id: &str,
        required: bool,
    ) -> Result<wenlan_types::responses::PageReviewRequiredResponse> {
        self.put_json(
            &format!("/api/pages/{page_id}/review-required"),
            &wenlan_types::requests::SetPageReviewRequiredRequest { required },
        )
        .await
    }

    /// POST /api/agents — register a tool the user just connected.
    pub async fn register_agent(&self, name: &str) -> Result<AgentResponse> {
        self.post_json(
            "/api/agents",
            &wenlan_types::requests::RegisterAgentRequest {
                name: name.to_string(),
            },
        )
        .await
    }

    /// PUT /api/agents/{name} — update an agent's metadata. Turning a tool on
    /// or off, renaming it and setting how far it is trusted are the person's
    /// alone, so those go as the person, to the daemon on this computer only.
    pub async fn update_agent(&self, name: &str, req: UpdateAgentRequest) -> Result<AgentResponse> {
        let path = format!("/api/agents/{}", name);
        if req.enabled.is_some() || req.display_name.is_some() || req.trust_level.is_some() {
            return self.put_local_as_person(&path, &req).await;
        }
        self.put_json(&path, &req).await
    }

    /// [`Self::set_page_review_required`] that clears the lock, as the person:
    /// the daemon takes it from nobody else. A terminal limited to one Space
    /// stays limited to it.
    pub async fn unlock_page_as_person(
        &self,
        page_id: &str,
    ) -> Result<wenlan_types::responses::PageReviewRequiredResponse> {
        self.local_as_person_in(
            self.headers.get("x-wenlan-space"),
            reqwest::Method::PUT,
            &format!("/api/pages/{page_id}/review-required"),
            Some(&wenlan_types::requests::SetPageReviewRequiredRequest { required: false }),
        )
        .await
    }

    /// GET /api/memory/pending-revisions — staged revisions awaiting human accept/dismiss.
    pub async fn list_pending_revisions(&self, limit: usize) -> Result<Vec<PendingRevisionItem>> {
        self.get_json(
            &format!("/api/memory/pending-revisions?limit={}", limit),
            true,
        )
        .await
    }

    /// POST /api/memory/revision/{id}/dismiss — unstage the false revision: keep BOTH it and the original.
    /// `id` is the revision's own `source_id` (the daemon also accepts a target id, legacy).
    pub async fn dismiss_revision(&self, id: &str) -> Result<RevisionDismissResponse> {
        let path = format!("/api/memory/revision/{id}/dismiss");
        self.typed_json(reqwest::Method::POST, &path).await
    }

    /// The path of one memory's `tail`, with its id as one segment.
    pub(crate) fn memory_path(&self, id: &str, tail: &str) -> Result<String> {
        let url = self.team_url(&["api", "memory", id, tail], &[])?;
        Ok(self.path_of(&url)?.to_string())
    }

    /// GET /api/memory/{id}/detail — the assembled (chunks-joined) memory by source_id.
    /// Used by `wenlan curate` to fetch the ORIGINAL a revision would replace, so the
    /// card can show an original->revision diff.
    pub async fn get_memory_detail(&self, source_id: &str) -> Result<MemoryDetailResponse> {
        // The id is one path segment: a "/" or "?" in it must not reshape the URL.
        let url = self.team_url(&["api", "memory", source_id, "detail"], &[])?;
        let path = self.path_of(&url)?;
        let resp = self
            .send(
                self.page_request(reqwest::Method::GET, path).await?,
                &format!("GET {url} failed (is the daemon running?)"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/memory/{id}/detail response")
    }

    /// POST /api/memory/confirm/{id} as the person. Their typed yes in a
    /// terminal counts as the yes on the memory's card in the Wenlan app.
    pub(crate) async fn confirm_memory_as_person(
        &self,
        source_id: &str,
    ) -> Result<wenlan_types::responses::ConfirmResponse> {
        anyhow::ensure!(
            !source_id.trim().is_empty(),
            "Give the memory's id, as `wenlan memories pending` prints it."
        );
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(["api", "memory", "confirm", source_id]);
        self.post_url_as_person(url.as_str(), &serde_json::json!({}), None, true)
            .await
    }

    /// Delete a folder as the person. Without `shown_pages`, one that holds
    /// pages stays and the answer names them; with them, the person said yes
    /// to exactly those.
    pub(crate) async fn delete_folder_as_person(
        &self,
        path: &str,
        shown_pages: Option<Vec<String>>,
    ) -> Result<wenlan_types::responses::DeleteKnowledgeFolderResponse> {
        self.post_url_as_person(
            &format!("{}/api/knowledge/folders/delete", self.base_url),
            &wenlan_types::requests::DeleteKnowledgeFolderRequest {
                path: path.to_string(),
                archive_pages: shown_pages.is_some(),
                ask_first: shown_pages.is_none(),
                shown_pages,
                yes: None,
            },
            None,
            true,
        )
        .await
    }

    /// Archive a page as the person, who may archive pages they wrote.
    pub(crate) async fn delete_page_as_person(
        &self,
        id: &str,
    ) -> Result<wenlan_types::responses::PageRemovalResponse> {
        let path = format!("/api/pages/{}", page_id_in_path(id)?);
        let request = self
            .person_request_here(reqwest::Method::DELETE, &path)
            .await?;
        let url = format!("{}{path}", self.base_url);
        ensure_ok(
            self.send(request, &format!("DELETE {url} failed")).await?,
            &url,
        )
        .await?
        .json()
        .await
        .context("parsing page removal response")
    }

    /// A request the person makes from their own terminal, such as
    /// `wenlan fix`: only to the daemon on this computer, never for a named AI
    /// tool or an AI session, and with the person key.
    async fn person_request_here(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder> {
        anyhow::ensure!(
            self.is_local()
                && self.is_the_persons_command()
                && !self.headers.contains_key(SESSION_HEADER),
            "Only you can ask for a fix, from your own terminal on this computer. An AI tool can't run `wenlan fix`."
        );
        let key = self.person_key().await.context(NO_PERSON_KEY)?;
        let http = self
            .own_client()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building Wenlan HTTP client")?;
        Ok(http
            .request(method, format!("{}{path}", self.base_url))
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(wenlan_types::requests::PERSON_KEY_HEADER, key))
    }

    /// The person's pages with this status (`active` or `archived`), topic
    /// pages left out, for `wenlan fix`.
    pub(crate) async fn pages_as_person(
        &self,
        status: &str,
    ) -> Result<Vec<wenlan_types::pages::Page>> {
        let mut pages = Vec::new();
        loop {
            let path = format!(
                "/api/pages?status={status}&knowledge_only=true&limit=200&offset={}",
                pages.len()
            );
            let request = self
                .person_request_here(reqwest::Method::GET, &path)
                .await?;
            let url = format!("{}{path}", self.base_url);
            let inventory: wenlan_types::responses::PageInventoryResponse = ensure_ok(
                self.send(request, &format!("GET {url} failed")).await?,
                &url,
            )
            .await?
            .json()
            .await
            .context("parsing /api/pages response")?;
            let count = inventory.pages.len();
            pages.extend(inventory.pages.into_iter().map(|entry| entry.page));
            if count < 200 {
                return Ok(pages);
            }
        }
    }

    /// One page with its text and version, as the person, for `wenlan fix`.
    pub(crate) async fn page_as_person(&self, id: &str) -> Result<wenlan_types::pages::Page> {
        let path = format!("/api/pages/{}", page_id_in_path(id)?);
        let request = self
            .person_request_here(reqwest::Method::GET, &path)
            .await?;
        let url = format!("{}{path}", self.base_url);
        let read: PageReadResponse = ensure_ok(
            self.send(request, &format!("GET {url} failed")).await?,
            &url,
        )
        .await?
        .json()
        .await
        .context("parsing page response")?;
        Ok(read.page.page)
    }

    /// Whether search can go by meaning (`embedding_model` of `/api/status`),
    /// or `None` when the daemon did not answer.
    pub(crate) async fn embedding_model(
        &self,
    ) -> Option<wenlan_types::responses::EmbeddingModelStatus> {
        let mut status = self
            .get_json::<serde_json::Value>("/api/status", false)
            .await
            .ok()?;
        serde_json::from_value(status["embedding_model"].take()).ok()
    }

    /// The tool Fix now would ask (`fix_tool` of `/api/status`:
    /// `claude-code`, `codex` or `none`, or `None` from a Wenlan before it),
    /// and whether a `none` is an installed Codex held back by its self-test.
    pub(crate) async fn fix_tool(&self) -> (Option<String>, bool) {
        let Ok(status) = self
            .get_json::<serde_json::Value>("/api/status", false)
            .await
        else {
            return (None, false);
        };
        let held_back = status["fix_codex_held_back"].as_bool().unwrap_or(false);
        (status["fix_tool"].as_str().map(str::to_string), held_back)
    }

    /// POST /api/pages/{id}/fix as the person, saying which tool the
    /// terminal named (`tool`); without one only Claude Code is asked. A
    /// refusal comes back as its code and sentence, so the terminal says
    /// what the screen says.
    pub(crate) async fn fix_page_range_as_person(
        &self,
        id: &str,
        req: &wenlan_types::requests::FixPageRangeRequest,
        tool: Option<&str>,
    ) -> Result<std::result::Result<wenlan_types::responses::FixPageRangeResponse, FixRefusal>>
    {
        let mut path = format!("/api/pages/{}/fix", page_id_in_path(id)?);
        if let Some(tool) = tool {
            path.push_str(&format!(
                "?{}={tool}",
                wenlan_types::requests::FIX_TOOL_QUERY
            ));
        }
        let request = self
            .person_request_here(reqwest::Method::POST, &path)
            .await?
            .json(req);
        let url = format!("{}{path}", self.base_url);
        let resp = self.send(request, &format!("POST {url} failed")).await?;
        if resp.status().is_success() {
            return Ok(Ok(resp.json().await.context("parsing fix response")?));
        }
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        // A Wenlan from before `wenlan fix` has no such route.
        if route_is_missing(status, &body) {
            anyhow::bail!(OLDER_DAEMON);
        }
        let refusal = serde_json::from_str::<FixRefusal>(&body).unwrap_or(FixRefusal {
            code: None,
            error: daemon_error_message(&body),
            tool: None,
        });
        Ok(Err(refusal))
    }

    /// POST /api/pages/{id}/fix/source as the person: correct where the fixed
    /// words came from, with the tool that fixed them.
    pub(crate) async fn fix_page_source_as_person(
        &self,
        id: &str,
        req: &wenlan_types::requests::FixSourceRequest,
        tool: Option<&str>,
    ) -> Result<wenlan_types::responses::FixSourceReport> {
        let query = tool.map_or(String::new(), |tool| {
            format!("?{}={tool}", wenlan_types::requests::FIX_TOOL_QUERY)
        });
        self.fix_source_as_person(id, &query, req)
            .await?
            .context("this Wenlan can't correct sources yet")
    }

    pub(crate) async fn put_back_page(
        &self,
        path: &str,
        request: &serde_json::Value,
    ) -> Result<wenlan_types::responses::ManualPageWriteResponse> {
        let url = format!("{}{path}", self.base_url);
        let request = self
            .page_request(reqwest::Method::POST, path)
            .await?
            .json(request);
        let response = self.send(request, &format!("POST {url} failed")).await?;
        if response.status() == reqwest::StatusCode::CONFLICT {
            let body = response.text().await.unwrap_or_default();
            if let Ok(report) =
                serde_json::from_str::<wenlan_types::responses::SourcesPutBackReport>(&body)
            {
                anyhow::bail!("Nothing was changed. The source correction is still unfinished. Try again after it finishes. {}", crate::commands::fix::source_names(&report.left));
            }
            anyhow::bail!("Nothing was changed. The page changed; run `wenlan undo` again.");
        }
        Ok(ensure_ok(response, &url).await?.json().await?)
    }

    async fn fix_source_as_person<T: serde::de::DeserializeOwned>(
        &self,
        id: &str,
        rest: &str,
        req: &impl serde::Serialize,
    ) -> Result<Option<T>> {
        let path = format!("/api/pages/{}/fix/source{rest}", page_id_in_path(id)?);
        let request = self
            .person_request_here(reqwest::Method::POST, &path)
            .await?
            .json(req);
        let url = format!("{}{path}", self.base_url);
        let resp = self.send(request, &format!("POST {url} failed")).await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(Some(resp.json().await.context("parsing the answer")?));
        }
        let body = resp.text().await.unwrap_or_default();
        if route_is_missing(status, &body) {
            return Ok(None);
        }
        anyhow::bail!("{}", daemon_error_message(&body))
    }

    pub(crate) async fn decide_newer_memory(
        &self,
        id: &str,
        content: &str,
        expected: &str,
    ) -> Result<()> {
        anyhow::ensure!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "Invalid memory id."
        );
        let _: wenlan_types::responses::SuccessResponse = self.put_local_as_person(
            &format!("/api/memory/{id}/update"),
            &serde_json::json!({"content": content, "expected_content": expected, "confirmed": true}),
        ).await?;
        Ok(())
    }

    pub(crate) async fn decide_forget_memory(&self, id: &str) -> Result<()> {
        let url = self.team_url(&["api", "memory", "delete", id], &[])?;
        let result: wenlan_types::responses::ForgetMemoryResponse = self
            .team_call_as_person(reqwest::Method::DELETE, url, None)
            .await?;
        anyhow::ensure!(result.deleted && result.restorable, "The memory was not confirmed as forgotten and restorable. Check your memories before trying again.");
        Ok(())
    }

    /// Pages changed lately, newest first, archived ones included.
    pub(crate) async fn recent_page_changes(&self) -> Result<Vec<wenlan_types::PageChange>> {
        self.get_json(
            &format!("/api/pages/recent-changes?limit={RECENT_PAGES}"),
            true,
        )
        .await
    }

    /// A page's versions with their text.
    pub(crate) async fn page_revisions(
        &self,
        id: &str,
    ) -> Result<wenlan_types::responses::ListPageRevisionsResponse> {
        let url = self.team_url(&["api", "pages", id, "revisions"], &[("include", "text")])?;
        let path = self.path_of(&url)?;
        self.get_json(path, true).await
    }

    pub(crate) async fn activities(
        &self,
        actions: &str,
    ) -> Result<Vec<wenlan_types::AgentActivityRow>> {
        let found: wenlan_types::responses::ActivityResponse = self
            .get_json(&format!("/api/activities?actions={actions}"), true)
            .await?;
        Ok(found.activities)
    }

    pub(crate) async fn activities_since(
        &self,
        since: i64,
        limit: usize,
        actions: &str,
    ) -> Result<Vec<wenlan_types::AgentActivityRow>> {
        let found: wenlan_types::responses::ActivityResponse = self
            .get_json(
                &format!("/api/activities?since={since}&limit={limit}{actions}"),
                true,
            )
            .await?;
        Ok(found.activities)
    }

    /// Put an archived page back, as the person does in the app.
    pub(crate) async fn restore_archived_page(
        &self,
        id: &str,
        version: i64,
    ) -> Result<wenlan_types::responses::RestorePageResponse> {
        let url = self.team_url(&["api", "pages", id, "restore"], &[])?;
        self.post_url_as_person(
            &url,
            &serde_json::json!({ "expected_version": version }),
            None,
            false,
        )
        .await
    }

    pub(crate) async fn restore_memory(&self, id: &str) -> Result<bool> {
        anyhow::ensure!(
            self.is_local(),
            "Decide from your own terminal on this computer."
        );
        let url = self.team_url(&["api", "memory", "restore", id], &[])?;
        let result: wenlan_types::responses::RestoreMemoryResponse = self
            .team_call_as_person(reqwest::Method::POST, url, None)
            .await?;
        Ok(result.restored)
    }

    /// GET /api/memory/entities/{id} — full entity detail by id. `Ok(None)` on 404
    /// (used by the CLI's id-or-name resolver to fall back to a name search).
    pub async fn get_entity(&self, id: &str) -> Result<Option<EntityDetail>> {
        let url = format!("{}/api/memory/entities/{}", self.base_url, id);
        let resp = self
            .send(
                self.http.get(&url),
                &format!("GET {} failed (is the daemon running?)", url),
            )
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .map(Some)
            .context("parsing /api/memory/entities/{id} response")
    }

    /// POST /api/memory/entities/list — every live entity in scope, unfiltered
    /// by name. Used for exact-name lookup: the daemon has no by-name filter
    /// on this route, so callers filter the returned list client-side.
    pub async fn list_entities(&self) -> Result<ListEntitiesResponse> {
        let url = format!("{}/api/memory/entities/list", self.base_url);
        let req = ListEntitiesRequest::default();
        let resp = self
            .send(
                self.http.post(&url).json(&req),
                &format!("POST {} failed", url),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/memory/entities/list response")
    }

    /// POST /api/memory/entities/query — filtered, paged entity list in all
    /// three lifecycle states.
    pub async fn query_entities(&self, req: &ListEntitiesRequest) -> Result<ListEntitiesResponse> {
        self.post_json("/api/memory/entities/query", req).await
    }

    /// POST /api/memory/entities/archive — archive the entities named by `ids`
    /// (or only count them when `dry_run`).
    pub async fn archive_entities(
        &self,
        ids: Vec<String>,
        dry_run: bool,
    ) -> Result<EntityBulkResponse> {
        let req = ArchiveEntitiesRequest {
            selection: EntitySelection {
                ids: Some(ids),
                filter: None,
            },
            dry_run,
        };
        self.post_json("/api/memory/entities/archive", &req).await
    }

    /// POST /api/memory/entities/restore — restore archived entities named by `ids`
    /// (or only count them when `dry_run`).
    pub async fn restore_entities(
        &self,
        ids: Vec<String>,
        dry_run: bool,
    ) -> Result<EntityBulkResponse> {
        let req = RestoreEntitiesRequest {
            selection: EntitySelection {
                ids: Some(ids),
                filter: None,
            },
            dry_run,
        };
        self.post_json("/api/memory/entities/restore", &req).await
    }

    /// GET /api/knowledge/path — the folder the daemon keeps its page files in.
    pub async fn knowledge_path(&self) -> Result<KnowledgePathResponse> {
        self.get_json("/api/knowledge/path", true).await
    }

    /// Only the daemon knows which live page files a Space-scoped reader can use.
    pub async fn page_files_in_scope(&self) -> Result<std::collections::HashMap<String, String>> {
        let mut files = std::collections::HashMap::new();
        let mut offset = 0;
        loop {
            let inventory: wenlan_types::responses::PageInventoryResponse = self
                .get_json(&format!("/api/pages?limit=200&offset={offset}"), true)
                .await?;
            let count = inventory.pages.len();
            for entry in inventory.pages {
                if let Some(path) = entry.storage_path {
                    files.insert(path, entry.page.id);
                }
            }
            if count < 200 {
                return Ok(files);
            }
            offset += count;
        }
    }

    /// Whether the library has any written page the caller can see.
    pub async fn has_pages(&self) -> Result<bool> {
        let inventory: wenlan_types::responses::PageInventoryResponse = self
            .get_json("/api/pages?limit=1&knowledge_only=true", true)
            .await?;
        Ok(!inventory.pages.is_empty())
    }

    /// GET /api/pages/{id} — one page with its live-file metadata.
    pub async fn read_page(&self, id: &str) -> Result<PageReadResponse> {
        self.announce_session().await;
        self.get_json(&format!("/api/pages/{}", id), true).await
    }

    pub async fn team_library_terminal(
        &self,
        action: &wenlan_types::team_library::TeamTerminalAction,
    ) -> Result<wenlan_types::team_library::TeamTerminalReply> {
        anyhow::ensure!(
            self.is_local() && !self.names_an_agent() && self.session().is_none(),
            "The host's person must approve this from their own terminal."
        );
        Self::for_local_rules()?
            .post_json_as_person("/api/team/library/terminal", action, None, true)
            .await
    }

    pub async fn team_library_draft(
        &self,
        kind: wenlan_types::team_library::TeamItemKind,
        id: &str,
    ) -> Result<wenlan_types::team_library::TeamDraft> {
        anyhow::ensure!(
            self.is_local() && !self.names_an_agent() && self.session().is_none(),
            "The host's person must prepare this from their own terminal."
        );
        anyhow::ensure!(
            wenlan_core::shared_space::version::is_safe_id(id),
            "Use a Wenlan item ID."
        );
        let kind = match kind {
            wenlan_types::team_library::TeamItemKind::Page => "page",
            wenlan_types::team_library::TeamItemKind::Memory => "memory",
        };
        self.get_local_as_person(&format!("/api/team/library/draft?kind={kind}&id={id}"))
            .await
    }

    /// GET /api/skills/rules — read approved rules for the resolved Space.
    pub async fn read_space_rules(&self) -> Result<wenlan_types::SpaceRulesResponse> {
        self.get_json("/api/skills/rules", true).await
    }

    /// POST /api/skills/rules — save one rule the person asked for. Sent as
    /// this process is: under a tool's name it is that tool's save, with
    /// none it is the terminal's.
    pub async fn save_rule(
        &self,
        request: &wenlan_types::SaveRuleRequest,
    ) -> Result<wenlan_types::SaveRuleResponse> {
        self.post_json("/api/skills/rules", request).await
    }

    /// POST /api/skills/rules/{id}/remove — take a saved rule out.
    pub async fn remove_rule(
        &self,
        id: &str,
        request: &wenlan_types::RemoveRuleRequest,
    ) -> Result<wenlan_types::RemoveRuleResponse> {
        anyhow::ensure!(
            !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()),
            "that is not a rule id; `wenlan rules` prints each saved rule's id"
        );
        self.post_json(&format!("/api/skills/rules/{id}/remove"), request)
            .await
    }

    pub(crate) async fn preview_adoption_as_person(
        &self,
        request: &AdoptPreviewRequest,
    ) -> Result<AdoptionPlan> {
        self.post_rules_adoption("/api/rules/setup/adopt/preview", request)
            .await
    }

    pub(crate) async fn adopt_rules_as_person(
        &self,
        request: &AdoptRequest,
    ) -> Result<RulesSyncReport> {
        self.post_rules_adoption("/api/rules/setup/adopt", request)
            .await
    }

    pub(crate) async fn preview_use_shared_again_as_person(
        &self,
        request: &wenlan_types::rulesync::UseSharedAgainPreviewRequest,
    ) -> Result<AdoptionPlan> {
        self.post_rules_adoption("/api/rules/setup/use-shared-again/preview", request)
            .await
    }

    pub(crate) async fn use_shared_again_as_person(
        &self,
        request: &wenlan_types::rulesync::UseSharedAgainRequest,
    ) -> Result<RulesSyncReport> {
        self.post_rules_adoption("/api/rules/setup/use-shared-again", request)
            .await
    }

    pub(crate) async fn preview_share_as_person(
        &self,
        request: &wenlan_types::rulesync::SharePreviewRequest,
    ) -> Result<SharingPlan> {
        self.post_rules_adoption("/api/rules/setup/share/preview", request)
            .await
    }

    pub(crate) async fn share_rules_as_person(
        &self,
        request: &wenlan_types::rulesync::ShareRequest,
    ) -> Result<RulesSyncReport> {
        self.post_rules_adoption("/api/rules/setup/share", request)
            .await
    }

    pub(crate) async fn restore_rules_as_person(&self) -> Result<RulesSyncReport> {
        self.post_json_as_person(
            "/api/rules/setup/restore",
            &serde_json::json!({}),
            None,
            true,
        )
        .await
    }

    pub(crate) async fn sync_rules_as_person(&self) -> Result<RulesSyncReport> {
        self.rules_request("/api/rules/setup/sync", true).await
    }

    pub(crate) async fn rules_setup_status(
        &self,
    ) -> Result<wenlan_types::rulesync::RulesSetupStatus> {
        self.rules_request("/api/rules/setup/status", false).await
    }

    pub(crate) async fn shared_rule_edits(
        &self,
    ) -> Result<Vec<wenlan_types::rulesync::SharedEditWaiting>> {
        self.rules_request("/api/rules/setup/shared-edits", false)
            .await
    }

    pub(crate) async fn decide_shared_rule_edit(
        &self,
        request: &wenlan_types::rulesync::SharedEditDecisionRequest,
    ) -> Result<wenlan_types::rulesync::SharedEditDecision> {
        self.post_json_as_person("/api/rules/setup/shared-edits/decide", request, None, true)
            .await
    }

    pub(crate) async fn rules_setup_review(
        &self,
    ) -> Result<wenlan_types::rulesync::RulesReviewList> {
        // The terminal card lists a plan's "Also does" steps.
        self.rules_request("/api/rules/setup/review?with_also=true", false)
            .await
    }

    /// Which AI tools get the rules and how (`GET /api/skills/delivery`).
    pub(crate) async fn rules_delivery(
        &self,
    ) -> Result<wenlan_types::skills::RulesDeliveryResponse> {
        self.rules_request("/api/skills/delivery", false).await
    }

    pub(crate) async fn show_personal_rule(
        &self,
        request: &wenlan_types::personal_rules::PersonalRuleShowRequest,
    ) -> Result<wenlan_types::personal_rules::PersonalRuleShow> {
        self.post_json("/api/rules/personal/show?read=true", request)
            .await
    }

    pub(crate) async fn personal_rules_overview(
        &self,
    ) -> Result<wenlan_types::personal_rules::PersonalRulesOverview> {
        self.get_json("/api/rules/personal/overview", false).await
    }

    pub(crate) async fn propose_personal_rules(
        &self,
        request: &wenlan_types::personal_rules::PersonalRuleProposeRequest,
    ) -> Result<wenlan_types::personal_rules::PersonalRulePlan> {
        self.post_json("/api/rules/personal/propose?with_also=true", request)
            .await
    }

    pub(crate) async fn personal_rule_plan(
        &self,
        id: &str,
    ) -> Result<wenlan_types::personal_rules::PersonalRulePlan> {
        validate_personal_rule_id(id)?;
        self.get_json(
            &format!("/api/rules/personal/plan/{id}?with_also=true"),
            false,
        )
        .await
    }

    pub(crate) async fn preview_merge_page_rules(
        &self,
    ) -> Result<Option<wenlan_types::personal_rules::PersonalRulePlan>> {
        self.get_json("/api/rules/personal/merge-pages?with_also=true", false)
            .await
    }

    pub(crate) async fn decline_merge_page_rules(
        &self,
        request: &wenlan_types::personal_rules::PersonalRuleApplyRequest,
    ) -> Result<()> {
        self.post_json_as_person("/api/rules/personal/merge-pages", request, None, true)
            .await
    }

    pub(crate) async fn apply_personal_rule_plan(
        &self,
        request: &wenlan_types::personal_rules::PersonalRuleApplyRequest,
    ) -> Result<wenlan_types::personal_rules::PersonalRuleVersion> {
        self.post_json_as_person("/api/rules/personal/apply", request, None, true)
            .await
    }

    pub(crate) async fn personal_rule_history(
        &self,
    ) -> Result<Vec<wenlan_types::personal_rules::PersonalRuleVersionSummary>> {
        self.get_json("/api/rules/personal/history", false).await
    }

    pub(crate) async fn personal_rule_version(
        &self,
        id: &str,
    ) -> Result<wenlan_types::personal_rules::PersonalRuleVersion> {
        validate_personal_rule_id(id)?;
        self.get_json(&format!("/api/rules/personal/history/{id}"), false)
            .await
    }

    pub(crate) async fn undo_bring_in(
        &self,
        id: &str,
    ) -> Result<wenlan_types::personal_rules::PersonalRuleVersion> {
        validate_personal_rule_id(id)?;
        self.post_json_as_person(
            &format!("/api/rules/personal/history/{id}/undo-bring-in"),
            &serde_json::json!({}),
            None,
            true,
        )
        .await
    }

    pub(crate) async fn propose_personal_rule_restore(
        &self,
        id: &str,
    ) -> Result<wenlan_types::personal_rules::PersonalRulePlan> {
        validate_personal_rule_id(id)?;
        self.post_json(
            &format!("/api/rules/personal/history/{id}/propose?with_also=true"),
            &serde_json::json!({}),
        )
        .await
    }

    async fn rules_request<R: DeserializeOwned>(&self, path: &str, post: bool) -> Result<R> {
        anyhow::ensure!(
            self.is_local(),
            "Use the Wenlan daemon on this computer for this rules command."
        );
        let key = self.person_key().await.context("Wenlan could not read the person key. Run this from your own account with the local daemon running.")?;
        let url = format!("{}{path}", self.base_url);
        let request = if post {
            self.http.post(&url).json(&serde_json::json!({}))
        } else {
            self.http.get(&url)
        }
        .header(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE,
        )
        .header(wenlan_types::requests::PERSON_KEY_HEADER, key);
        let response = self
            .send(request, &format!("rules request {url} failed"))
            .await?;
        ensure_ok(response, &url)
            .await?
            .json()
            .await
            .with_context(|| format!("parsing {path} response"))
    }

    pub(crate) async fn rules_skill_update_plan(
        &self,
        id: &str,
    ) -> Result<wenlan_types::rulesync::SkillUpdatePlan> {
        self.post_json_as_person(
            "/api/rules/setup/review/update-plan",
            &wenlan_types::rulesync::DismissSkillUpdate { id: id.into() },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn take_rules_skill_update(
        &self,
        id: &str,
        token: &str,
    ) -> Result<wenlan_types::rulesync::SkillUpdateTaken> {
        self.post_json_as_person(
            "/api/rules/setup/review/take-update",
            &wenlan_types::rulesync::TakeSkillUpdate {
                id: id.into(),
                token: token.into(),
            },
            None,
            true,
        )
        .await
    }

    /// Take back a change Wenlan made by itself (`wenlan rules review <id> undo`).
    pub(crate) async fn undo_rules_applied(
        &self,
        id: &str,
    ) -> Result<wenlan_types::rulesync::AppliedChangeUndone> {
        self.rules_request(&format!("/api/rules/personal/applied/{id}/undo"), true)
            .await
    }

    /// The Spaces whose new rules wait for the person's answer.
    pub(crate) async fn space_rules_suggestions(
        &self,
    ) -> Result<Vec<wenlan_types::skills::SpaceRulesSuggestion>> {
        self.rules_request("/api/skills/spaces/suggestions", false)
            .await
    }

    /// The person's answer for one Space. `library` also answers for the
    /// other Spaces (the library-wide yes), as the Rules page does.
    pub(crate) async fn answer_space_rules(
        &self,
        space_id: &str,
        accept: bool,
        library: bool,
    ) -> Result<wenlan_types::skills::SpaceRulesActionResponse> {
        let verb = if accept { "accept" } else { "decline" };
        let scope = if library { "false" } else { "true" };
        self.rules_request(
            &format!("/api/skills/spaces/{space_id}/{verb}?this_space_only={scope}"),
            true,
        )
        .await
    }

    pub(crate) async fn undo_rules_skill_update(
        &self,
        id: &str,
    ) -> Result<wenlan_types::rulesync::SkillUpdateTaken> {
        self.post_json_as_person(
            "/api/rules/setup/review/undo-update",
            &wenlan_types::rulesync::DismissSkillUpdate { id: id.into() },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn dismiss_rules_skill_update(&self, id: &str) -> Result<()> {
        self.post_json_as_person(
            "/api/rules/setup/review/dismiss-update",
            &wenlan_types::rulesync::DismissSkillUpdate { id: id.into() },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn review_rules_as_person(
        &self,
        request: &PullbackDecision,
    ) -> Result<RulesSyncReport> {
        self.post_json_as_person("/api/rules/setup/review", request, None, true)
            .await
    }

    pub(crate) async fn preview_rules_review_as_person(
        &self,
        request: &PullbackDecision,
    ) -> Result<PullbackPreview> {
        self.post_json_as_person("/api/rules/setup/review/preview", request, None, true)
            .await
    }

    pub(crate) async fn preview_settings_as_person(
        &self,
        request: &wenlan_types::rulesync_settings::SettingsPreviewRequest,
    ) -> Result<wenlan_types::rulesync_settings::SettingsPlan> {
        self.post_json_as_person("/api/rules/setup/settings/preview", request, None, true)
            .await
    }

    pub(crate) async fn apply_settings_as_person(
        &self,
        request: &wenlan_types::rulesync_settings::SettingsApplyRequest,
    ) -> Result<RulesSyncReport> {
        self.post_json_as_person("/api/rules/setup/settings/apply", request, None, true)
            .await
    }

    /// GET /api/skills/registry/installed — the skills Wenlan holds.
    pub async fn list_skills(
        &self,
    ) -> Result<wenlan_types::skill_registry::InstalledSkillsResponse> {
        self.get_json("/api/skills/registry/installed", true).await
    }

    /// GET /api/rules/personal/skills — every skill an AI tool can read.
    pub async fn held_skills(&self) -> Result<wenlan_types::held_skills::HeldSkillsList> {
        if self.is_local() && !self.names_an_agent() && self.session().is_none() {
            self.get_local_as_person("/api/rules/personal/skills").await
        } else {
            self.get_json("/api/rules/personal/skills", false).await
        }
    }

    pub async fn undo_skill_share(
        &self,
        name: &str,
    ) -> Result<wenlan_types::skill_registry::SkillShareUndoResult> {
        self.post_json_as_person(
            "/api/skills/registry/share/undo",
            &wenlan_types::skill_registry::SkillShareUndoRequest {
                name: name.to_owned(),
            },
            None,
            true,
        )
        .await
    }

    pub async fn share_skill(
        &self,
        name: &str,
    ) -> Result<wenlan_types::skill_registry::SkillShareResult> {
        self.post_json_as_person(
            "/api/skills/registry/share",
            &wenlan_types::skill_registry::SkillShareRequest {
                name: name.to_owned(),
            },
            None,
            true,
        )
        .await
    }

    /// POST /api/rules/personal/skills/read — the copy of a held skill that
    /// Wenlan holds (what an AI tool gets from `read_skill`).
    pub async fn read_held_skill(
        &self,
        name: &str,
    ) -> Result<wenlan_types::held_skills::HeldSkillRead> {
        let request = wenlan_types::held_skills::HeldSkillReadRequest {
            name: name.to_owned(),
            file: None,
        };
        let person_copy = if self.is_local() && !self.names_an_agent() && self.session().is_none() {
            self.post_json_as_person("/api/rules/personal/skills/read", &request, None, false)
                .await
                .ok()
        } else {
            None
        };
        let mut copy: wenlan_types::held_skills::HeldSkillRead = match person_copy {
            Some(copy) => copy,
            None => {
                self.post_json("/api/rules/personal/skills/read", &request)
                    .await?
            }
        };
        if let Some(aside) = &mut copy.set_aside {
            aside.newest = None;
        }
        Ok(copy)
    }

    /// GET /api/skills/registry/search — skills.sh results with their checks.
    pub async fn search_skills(
        &self,
        query: &str,
    ) -> Result<wenlan_types::skill_registry::SkillSearchResponse> {
        self.get_json_with_query("/api/skills/registry/search", &[("q", query)])
            .await
    }

    /// GET /api/skills/registry/preview — every file of one skill and its
    /// safety checks, before anything is kept.
    pub async fn preview_skill(
        &self,
        source: &str,
        skill_id: &str,
    ) -> Result<wenlan_types::skill_registry::SkillPreview> {
        self.get_json_with_query(
            "/api/skills/registry/preview",
            &[("source", source), ("skillId", skill_id)],
        )
        .await
    }

    /// GET /api/skills/registry/local — skills in the AI tools' own folders
    /// that Wenlan does not hold yet.
    pub async fn scan_local_skills(
        &self,
    ) -> Result<wenlan_types::skill_registry::LocalSkillsResponse> {
        self.get_json("/api/skills/registry/local", true).await
    }

    /// POST /api/skills/registry/import, as the person.
    pub async fn import_local_skills_as_person(
        &self,
        names: Vec<String>,
    ) -> Result<wenlan_types::skill_registry::SkillImportResult> {
        let request = wenlan_types::skill_registry::SkillImportRequest { names };
        self.post_json_as_person("/api/skills/registry/import", &request, None, false)
            .await
    }

    /// POST /api/skills/registry/install, as the person.
    pub async fn install_skill_as_person(
        &self,
        request: &wenlan_types::skill_registry::SkillInstallRequest,
    ) -> Result<wenlan_types::skill_registry::SkillInstallResult> {
        self.post_json_as_person("/api/skills/registry/install", request, None, false)
            .await
    }

    /// Preview the exact folders a removal would take from this computer.
    pub async fn preview_remove_skill_as_person(
        &self,
        name: &str,
        tool: Option<&str>,
    ) -> Result<wenlan_types::skill_registry::SkillRemovePreview> {
        self.post_json_as_person(
            "/api/skills/registry/remove/preview",
            &wenlan_types::skill_registry::SkillRemovePreviewRequest {
                name: name.to_string(),
                tool: tool.map(str::to_string),
            },
            None,
            false,
        )
        .await
    }

    /// Remove only after the person confirmed the previewed folder list.
    pub async fn remove_skill_as_person(
        &self,
        name: &str,
        tool: Option<&str>,
        shared: bool,
        expected_folders: Option<&[String]>,
    ) -> Result<wenlan_types::skill_registry::SkillRemoveResponse> {
        self.post_json_as_person(
            "/api/skills/registry/remove",
            &wenlan_types::skill_registry::SkillRemoveRequest {
                name: name.to_string(),
                tool: tool.map(str::to_string),
                shared,
                expected_folders: expected_folders.map(|folders| folders.to_vec()),
            },
            None,
            false,
        )
        .await
    }

    pub(crate) async fn save_personal_skill(
        &self,
        request: &wenlan_types::rulesync_skill::SaveSkillRequest,
    ) -> Result<wenlan_types::rulesync_skill::SaveSkillResult> {
        self.post_json_as_person("/api/skills/registry/save", request, None, true)
            .await
    }

    /// GET /api/rules/personal/skills — every skill Wenlan holds and where
    /// it is kept, including the ones it took in from the tools.
    pub(crate) async fn held_skills_as_person(
        &self,
    ) -> Result<wenlan_types::held_skills::HeldSkillsList> {
        self.get_local_as_person("/api/rules/personal/skills").await
    }

    pub(crate) async fn pending_saved_skills(
        &self,
    ) -> Result<wenlan_types::rulesync_skill::SkillProposalsResponse> {
        self.get_local_as_person("/api/skills/registry/proposals")
            .await
    }

    async fn get_local_as_person<R: DeserializeOwned>(&self, path: &str) -> Result<R> {
        anyhow::ensure!(
            self.is_local() && !self.names_an_agent() && self.session().is_none(),
            "Only you can see the personal tool setup on this computer."
        );
        let key = self.person_key().await.context(
            "Wenlan could not read the person key. Run this from your own account with the local daemon running.",
        )?;
        let url = format!("{}{path}", self.base_url);
        let http = self
            .own_client()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building Wenlan HTTP client")?;
        let request = http
            .get(&url)
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(wenlan_types::requests::PERSON_KEY_HEADER, key);
        let response = self.send(request, &format!("GET {url} failed")).await?;
        ensure_ok(response, &url)
            .await?
            .json()
            .await
            .with_context(|| format!("parsing {path} response"))
    }

    /// PUT `path` with a JSON `body` as the person ([`Self::local_as_person`]).
    async fn put_local_as_person<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R> {
        self.local_as_person(reqwest::Method::PUT, path, Some(body))
            .await
    }

    /// A change as the person, on the local daemon only, as
    /// [`Self::get_local_as_person`] reads.
    async fn local_as_person<B: Serialize, R: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<R> {
        self.local_as_person_in(None, method, path, body).await
    }

    /// [`Self::local_as_person`], held to one Space.
    async fn local_as_person_in<B: Serialize, R: DeserializeOwned>(
        &self,
        space: Option<&HeaderValue>,
        method: reqwest::Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<R> {
        anyhow::ensure!(
            self.is_local() && self.is_the_persons_command(),
            "Only you can change this, from your own terminal on this computer.{}",
            opened_by_an_ai_tool()
        );
        let key = self.person_key().await.context(
            "Wenlan could not read the person key. Run this from your own account with the local daemon running.",
        )?;
        let url = format!("{}{path}", self.base_url);
        let http = self
            .own_client()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building Wenlan HTTP client")?;
        let mut request = http
            .request(method.clone(), &url)
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(wenlan_types::requests::PERSON_KEY_HEADER, key);
        if let Some(space) = space {
            request = request.header("x-wenlan-space", space);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let what = format!("{method} {url} failed");
        let response = self.send(request, &what).await?;
        ensure_ok(response, &url)
            .await?
            .json()
            .await
            .with_context(|| format!("parsing {path} response"))
    }

    pub(crate) async fn review_saved_skill(
        &self,
        request: &wenlan_types::rulesync_skill::SkillReviewRequest,
    ) -> Result<wenlan_types::rulesync_skill::SaveSkillResult> {
        self.post_json_as_person("/api/skills/registry/review", request, None, true)
            .await
    }

    /// POST /api/person/browser-pass, as the person: a one-time pass that
    /// opens Wenlan in the browser with the person key (`wenlan open`).
    pub async fn browser_pass_as_person(
        &self,
    ) -> Result<wenlan_types::person_key::BrowserPassResponse> {
        // Short: a daemon still starting must not hold up opening the page.
        self.post_json_as_person(
            "/api/person/browser-pass",
            &serde_json::json!({}),
            Some(std::time::Duration::from_secs(3)),
            false,
        )
        .await
    }

    /// Whether this process told the daemon it is an AI tool.
    pub fn names_an_agent(&self) -> bool {
        self.headers.contains_key("x-agent-name")
    }

    /// Whether an AI tool runs this: one that named itself, or one whose chat
    /// this is. Codex gives the chat and not its name.
    pub fn runs_for_an_ai_tool(&self) -> bool {
        self.names_an_agent() || self.session().is_some()
    }

    /// Whether the person may be the one who runs this: no AI tool named
    /// itself, no AI chat is attached, and no AI tool's shell runs it.
    pub fn is_the_persons_command(&self) -> bool {
        // An AI tool may run the unit tests, which call this in their process.
        !self.runs_for_an_ai_tool() && (cfg!(test) || !in_an_ai_tools_shell())
    }

    /// GET `path` with query parameters, each value encoded.
    async fn get_json_with_query<R: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        let what = format!("GET {url} failed (is the daemon running?)");
        let request = if path.starts_with("/api/pages/") {
            self.page_request(reqwest::Method::GET, path).await?
        } else {
            self.http.get(&url)
        };
        let resp = self.send(request.query(query), &what).await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .with_context(|| format!("parsing {path} response"))
    }

    /// POST `path` marked as the person's own request. The mark is only
    /// honest from a terminal the person is typing in, so callers ask them
    /// first; a process that named an AI tool cannot send it at all. The
    /// daemon believes the mark only next to the person key
    /// ([`Self::person_key`]). Legacy routes can send the mark alone for an
    /// older daemon that knows no key. Setup routes require a key.
    async fn post_json_as_person<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        timeout: Option<std::time::Duration>,
        require_key: bool,
    ) -> Result<R> {
        let url = format!("{}{}", self.base_url, path);
        self.post_url_as_person(&url, body, timeout, require_key)
            .await
    }

    async fn post_rules_adoption<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R> {
        let key = self.person_key().await.context("Wenlan could not read the person key. Run this from your own account with the local daemon running.")?;
        let url = format!("{}{path}", self.base_url);
        let request = self
            .http
            .post(&url)
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(wenlan_types::requests::PERSON_KEY_HEADER, key)
            .json(body);
        let response = self.send(request, &format!("POST {url} failed")).await?;
        ensure_ok(response, &url)
            .await?
            .json()
            .await
            .with_context(|| format!("parsing {url} response"))
    }

    async fn post_url_as_person<B: Serialize, R: DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
        timeout: Option<std::time::Duration>,
        require_key: bool,
    ) -> Result<R> {
        anyhow::ensure!(
            !self.names_an_agent(),
            "this is the person's to do, and this command is running as an AI tool"
        );
        let key = self.person_key().await;
        anyhow::ensure!(
            !require_key || key.is_some(),
            "Wenlan could not read the person key. Run this from your own account with the local daemon running."
        );
        // A client of its own: of the default headers only the session rides
        // along, and the key never goes through a proxy or a redirect.
        let mut http = self.own_client();
        if key.is_some() {
            http = http.no_proxy().redirect(reqwest::redirect::Policy::none());
        }
        let http = http.build().context("building Wenlan HTTP client")?;
        let mut request = http
            .post(url)
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .json(body);
        if let Some(key) = &key {
            request = request.header(wenlan_types::requests::PERSON_KEY_HEADER, key);
        }
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let resp = self.send(request, &format!("POST {url} failed")).await?;
        let refused_without_key = key.is_none() && resp.status().is_client_error();
        if url.ends_with("/api/rules/setup/shared-edits/decide")
            && resp.status() == reqwest::StatusCode::CONFLICT
        {
            let body = resp.text().await.unwrap_or_default();
            if shared_edit_stale_revision(&body) {
                return Err(SharedEditStaleRevision.into());
            }
            if refused_without_key {
                anyhow::bail!(NO_PERSON_KEY);
            }
            anyhow::bail!("{}", daemon_error_message(&body));
        }
        let resp = match ensure_ok(resp, url).await {
            Ok(resp) => resp,
            Err(_) if refused_without_key => anyhow::bail!(NO_PERSON_KEY),
            Err(error) => return Err(error),
        };
        resp.json()
            .await
            .with_context(|| format!("parsing {url} response"))
    }

    /// The person key, when this command may send it: only to a daemon on
    /// this computer (`WENLAN_HOST` on loopback), never to another host. It
    /// is read from the data root the daemon itself reports, so the command
    /// and the app find the same key on an older `origin` data root too, and
    /// otherwise from the data root this command uses. Never printed.
    pub(crate) async fn person_key(&self) -> Option<String> {
        if !recovery::is_local_daemon_url(&self.base_url) {
            return None;
        }
        if let Some(root) = &self.person_key_root {
            return wenlan_types::person_key::read(root);
        }
        let reported = self
            .http
            .get(format!("{}/api/health", self.base_url))
            .timeout(std::time::Duration::from_secs(3))
            .send()
            .await
            .ok()
            .filter(|answer| answer.status().is_success());
        if let Some(answer) = reported {
            if let Ok(health) = answer.json::<HealthResponse>().await {
                if let Some(key) = health
                    .data_root
                    .and_then(|root| wenlan_types::person_key::read(std::path::Path::new(&root)))
                {
                    let _ = self.page_key.set(key.clone());
                    return Some(key);
                }
            }
        }
        wenlan_types::person_key::read(&wenlan_core::config::data_root())
    }

    /// GET /api/pages/{id}/sources — the memories a page was written from.
    pub async fn get_page_sources(&self, id: &str) -> Result<Vec<PageSourceWithMemory>> {
        let links = if self.is_local() && !self.is_space_scoped() {
            "?links=true"
        } else {
            ""
        };
        self.get_json(&format!("/api/pages/{id}/sources{links}"), true)
            .await
    }

    /// POST /api/memory/entities/{id}/merge — merge `loser_id` into `into`.
    pub async fn merge_entity(
        &self,
        loser_id: &str,
        into: String,
        dry_run: bool,
    ) -> Result<MergeEntityResponse> {
        let url = format!("{}/api/memory/entities/{}/merge", self.base_url, loser_id);
        let req = MergeEntityRequest { into, dry_run };
        let resp = self
            .send(
                self.http.post(&url).json(&req),
                &format!("POST {} failed", url),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/memory/entities/{id}/merge response")
    }

    /// POST /api/memory/entities/{id}/aliases — declare `alias` as an additional name.
    pub async fn add_entity_alias(&self, id: &str, alias: String) -> Result<EntityAliasesResponse> {
        let url = format!("{}/api/memory/entities/{}/aliases", self.base_url, id);
        let req = AddEntityAliasRequest { alias };
        let resp = self
            .send(
                self.http.post(&url).json(&req),
                &format!("POST {} failed", url),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/memory/entities/{id}/aliases response")
    }

    /// `/api/spaces/{space}/wiki/{tail}`, with the Space name encoded as one
    /// path segment.
    fn space_wiki_url(&self, space: &str, tail: &[&str]) -> Result<String> {
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(["api", "spaces", space, "wiki"])
            .extend(tail.iter().copied());
        Ok(url.into())
    }

    /// `POST /api/spaces/{space}/shared/sync`: one sync pass of `space`'s
    /// pages with its shared folder.
    pub async fn shared_sync(
        &self,
        space: &str,
        req: &wenlan_types::shared_space::SharedSyncRequest,
    ) -> Result<wenlan_types::shared_space::SharedSyncCounts> {
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(["api", "spaces", space, "shared", "sync"]);
        let url: String = url.into();
        // Joining a team's Space is the person's own step.
        if req.host.is_some() {
            self.joining_person()?;
            return self
                .team_call_as_person(reqwest::Method::POST, url, Some(serde_json::to_value(req)?))
                .await;
        }
        let resp = self
            .send(
                self.http.post(&url).json(req),
                &format!("POST {url} failed"),
            )
            .await?;
        let resp = ensure_team_success(resp, &url).await?;
        resp.json().await.context("parsing shared sync response")
    }

    /// A daemon URL from percent-encoded path segments and an optional query.
    fn team_url(&self, segments: &[&str], query: &[(&str, &str)]) -> Result<String> {
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url.into())
    }

    /// The path of a [`Self::team_url`]. `Url` may write the address another
    /// way than the person did.
    fn path_of<'a>(&self, url: &'a str) -> Result<&'a str> {
        let base = self.team_url(&[], &[])?;
        url.strip_prefix(base.trim_end_matches('/'))
            .context("invalid address")
    }

    async fn team_call<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<serde_json::Value>,
    ) -> Result<T> {
        let mut req = if url.ends_with("/api/shared") {
            self.page_request(method.clone(), "/api/shared").await?
        } else {
            self.http.request(method.clone(), &url)
        };
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = self.send(req, &format!("{method} {url} failed")).await?;
        let resp = ensure_team_success(resp, &url).await?;
        resp.json().await.context("parsing the team response")
    }

    /// Refuses joining a team for an AI tool, before anything is asked.
    pub(crate) fn joining_person(&self) -> Result<()> {
        anyhow::ensure!(
            self.is_the_persons_command(),
            "{ONLY_YOU_JOIN_A_TEAM}{}",
            opened_by_an_ai_tool()
        );
        Ok(())
    }

    /// [`Self::team_call`] as the person: the owner's member management on
    /// this computer answers only them (an AI tool is refused). Refused here
    /// first for a command that named an AI tool or runs in an AI session.
    /// The daemon believes the mark only next to the person key, which goes
    /// only to a daemon on this computer ([`Self::person_key`]).
    async fn team_call_as_person<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<serde_json::Value>,
    ) -> Result<T> {
        anyhow::ensure!(
            self.is_the_persons_command(),
            "{ONLY_YOU_MANAGE_THE_TEAM}{}",
            opened_by_an_ai_tool()
        );
        let key = self.person_key().await;
        // A client of its own: of the default headers only the session rides
        // along, and the key never goes through a proxy or a redirect.
        let mut http = self.own_client();
        if key.is_some() {
            http = http.no_proxy().redirect(reqwest::redirect::Policy::none());
        }
        let http = http.build().context("building Wenlan HTTP client")?;
        let mut req = http.request(method.clone(), &url).header(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE,
        );
        if let Some(key) = &key {
            req = req.header(wenlan_types::requests::PERSON_KEY_HEADER, key);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = self.send(req, &format!("{method} {url} failed")).await?;
        if key.is_none() && resp.status().is_client_error() {
            let status = resp.status();
            let msg = daemon_error_message(&resp.text().await.unwrap_or_default());
            if msg.starts_with("Only the person") {
                anyhow::bail!(NO_PERSON_KEY);
            }
            if route_is_missing(status, &msg) {
                anyhow::bail!(OLDER_DAEMON);
            }
            if !msg.is_empty() {
                anyhow::bail!("{msg}");
            }
            anyhow::bail!("daemon returned {status} for {url}");
        }
        let resp = ensure_team_success(resp, &url).await?;
        resp.json().await.context("parsing the team response")
    }

    /// The team library's own Spaces and who can use them, on the computer
    /// that hosts the team. Only the person is told.
    pub async fn team_library_reach(&self) -> Result<wenlan_types::team_library::TeamLibraryReach> {
        self.get_local_as_person("/api/team/library/reach").await
    }

    /// `POST /api/team/start`: make this computer a team's server.
    pub async fn team_start(
        &self,
        req: &wenlan_types::team::TeamStartRequest,
    ) -> Result<wenlan_types::team::TeamStatus> {
        let url = self.team_url(&["api", "team", "start"], &[])?;
        self.team_call_as_person(reqwest::Method::POST, url, Some(serde_json::to_value(req)?))
            .await
    }

    /// `POST /api/team/stop`: turn the team listener off.
    pub async fn team_stop(&self) -> Result<wenlan_types::team::TeamStatus> {
        let url = self.team_url(&["api", "team", "stop"], &[])?;
        self.team_call_as_person(reqwest::Method::POST, url, None)
            .await
    }

    /// `GET /api/team/firewall`: on Windows, whether other computers get
    /// through to the team listener; `None` elsewhere.
    pub async fn team_firewall(&self) -> Result<Option<wenlan_types::team::TeamFirewall>> {
        let url = self.team_url(&["api", "team", "firewall"], &[])?;
        self.team_call(reqwest::Method::GET, url, None).await
    }

    /// `GET /api/team/membership`: the teams this computer has joined.
    pub async fn team_memberships(&self) -> Result<Vec<wenlan_types::team::TeamMembershipInfo>> {
        let url = self.team_url(&["api", "team", "membership"], &[])?;
        self.team_call(reqwest::Method::GET, url, None).await
    }

    /// `POST /api/team/membership`: keep that this computer is on the team
    /// an invite link is for.
    pub async fn team_remember_membership(&self, code: &str) -> Result<wenlan_types::team::TeamMe> {
        let url = self.team_url(&["api", "team", "membership"], &[])?;
        self.joining_person()?;
        let body = serde_json::to_value(&wenlan_types::team::TeamMembershipRequest {
            code: code.to_string(),
        })?;
        self.team_call_as_person(reqwest::Method::POST, url, Some(body))
            .await
    }

    /// `DELETE /api/team/membership?url=`: this person left the team at `url`.
    pub async fn team_forget_membership(&self, server: &str) -> Result<()> {
        let url = self.team_url(&["api", "team", "membership"], &[("url", server)])?;
        let _: serde_json::Value = self
            .team_call_as_person(reqwest::Method::DELETE, url, None)
            .await?;
        Ok(())
    }

    /// `GET /api/team/my-tools?url=`: this person's AI tools on the teams
    /// they joined (one team with `server`).
    pub async fn team_my_tools(
        &self,
        server: Option<&str>,
    ) -> Result<Vec<wenlan_types::team::TeamToolsOnServer>> {
        let query: Vec<(&str, &str)> = server.map(|url| ("url", url)).into_iter().collect();
        let url = self.team_url(&["api", "team", "my-tools"], &query)?;
        self.team_call(reqwest::Method::GET, url, None).await
    }

    /// `DELETE /api/team/my-tools/{id}?url=`: remove one of them.
    pub async fn team_remove_my_tool(
        &self,
        id: &str,
        server: Option<&str>,
    ) -> Result<wenlan_types::team::TeamToolsOnServer> {
        let query: Vec<(&str, &str)> = server.map(|url| ("url", url)).into_iter().collect();
        let url = self.team_url(&["api", "team", "my-tools", id], &query)?;
        self.team_call_as_person(reqwest::Method::DELETE, url, None)
            .await
    }

    /// `GET /api/shared`: everything this Wenlan shares or syncs.
    pub async fn shared_list(&self) -> Result<Vec<wenlan_types::shared_space::SharedSyncStatus>> {
        let url = self.team_url(&["api", "shared"], &[])?;
        let list: wenlan_types::shared_space::SharedListResponse =
            self.team_call(reqwest::Method::GET, url, None).await?;
        Ok(list.shares)
    }

    /// `DELETE /api/spaces/{space}/shared`: stop syncing `space` from here.
    /// Its pages stay.
    pub async fn shared_leave(&self, space: &str) -> Result<()> {
        let url = self.team_url(&["api", "spaces", space, "shared"], &[])?;
        let _: serde_json::Value = self.team_call(reqwest::Method::DELETE, url, None).await?;
        Ok(())
    }

    /// `GET /api/team`: the member list and hosted Spaces.
    pub async fn team_status(&self) -> Result<wenlan_types::team::TeamStatus> {
        let url = self.team_url(&["api", "team"], &[])?;
        self.team_call(reqwest::Method::GET, url, None).await
    }

    /// `PUT /api/team`: name the team.
    pub async fn team_rename(&self, name: &str) -> Result<wenlan_types::team::TeamInfo> {
        let url = self.team_url(&["api", "team"], &[])?;
        let body = serde_json::to_value(&wenlan_types::team::TeamRenameRequest {
            name: name.to_string(),
        })?;
        self.team_call_as_person(reqwest::Method::PUT, url, Some(body))
            .await
    }

    /// `POST /api/team/members`: add a member; the key is in the answer once.
    pub async fn team_add_member(
        &self,
        req: &wenlan_types::team::TeamAddMemberRequest,
    ) -> Result<wenlan_types::team::TeamMemberKey> {
        let url = self.team_url(&["api", "team", "members"], &[])?;
        self.team_call_as_person(reqwest::Method::POST, url, Some(serde_json::to_value(req)?))
            .await
    }

    /// `PUT /api/team/members/{id}`: rename a member or replace their Spaces.
    pub async fn team_update_member(
        &self,
        id: &str,
        req: &wenlan_types::team::TeamUpdateMemberRequest,
    ) -> Result<wenlan_types::team::TeamMember> {
        let url = self.team_url(&["api", "team", "members", id], &[])?;
        self.team_call_as_person(reqwest::Method::PUT, url, Some(serde_json::to_value(req)?))
            .await
    }

    /// `PUT /api/team/members/{id}/admin`: make a member an admin of the
    /// team, or an ordinary member again. The person's own, after their yes.
    pub async fn team_set_admin(
        &self,
        id: &str,
        admin: bool,
    ) -> Result<wenlan_types::team::TeamMember> {
        let url = self.team_url(&["api", "team", "members", id, "admin"], &[])?;
        let body = serde_json::to_value(wenlan_types::team::TeamAdminRequest { admin })?;
        self.team_call_as_person(reqwest::Method::PUT, url, Some(body))
            .await
    }

    /// `DELETE /api/team/members/{id}`: remove a member; their key stops working.
    pub async fn team_remove_member(&self, id: &str) -> Result<wenlan_types::team::TeamMember> {
        let url = self.team_url(&["api", "team", "members", id], &[])?;
        self.team_call_as_person(reqwest::Method::DELETE, url, None)
            .await
    }

    /// `POST /api/team/members/{id}/key`: a new key for a member.
    pub async fn team_new_member_key(
        &self,
        id: &str,
        server_url: Option<&str>,
    ) -> Result<wenlan_types::team::TeamMemberKey> {
        let query: Vec<(&str, &str)> = server_url.map(|u| ("url", u)).into_iter().collect();
        let url = self.team_url(&["api", "team", "members", id, "key"], &query)?;
        self.team_call_as_person(reqwest::Method::POST, url, None)
            .await
    }

    /// `POST /api/team/spaces`: host a Space for the team.
    pub async fn team_host_space(
        &self,
        space: &str,
        everyone: Option<wenlan_types::team::TeamEveryone>,
    ) -> Result<wenlan_types::shared_space::SharedSyncCounts> {
        let url = self.team_url(&["api", "team", "spaces"], &[])?;
        let body = serde_json::to_value(&wenlan_types::team::TeamHostSpaceRequest {
            space: space.to_string(),
            everyone,
            rename_to: None,
        })?;
        self.team_call_as_person(reqwest::Method::POST, url, Some(body))
            .await
    }

    /// `POST /api/team/join`: read a join code and list the Spaces it opens.
    pub async fn team_join(&self, code: &str) -> Result<wenlan_types::team::TeamJoinResponse> {
        let url = self.team_url(&["api", "team", "join"], &[])?;
        let body = serde_json::to_value(&wenlan_types::team::TeamJoinRequest {
            code: code.to_string(),
            key: None,
        })?;
        self.team_call(reqwest::Method::POST, url, Some(body)).await
    }

    /// `GET /api/spaces/{space}/wiki/repo`: the repository `space` is bound
    /// to, if any.
    pub async fn repo_wiki_binding(
        &self,
        space: &str,
    ) -> Result<Option<wenlan_types::repo_wiki::RepoWikiBinding>> {
        let url = self.space_wiki_url(space, &["repo"])?;
        let path = self.path_of(&url)?;
        let resp = self
            .send(
                self.page_request(reqwest::Method::GET, path).await?,
                &format!("GET {url} failed"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json().await.context("parsing wiki repo response")
    }

    /// `PUT /api/spaces/{space}/wiki/repo`: bind `space` to a repository, or
    /// change its folder and daily run.
    pub async fn bind_repo_wiki(
        &self,
        space: &str,
        req: &wenlan_types::repo_wiki::BindRepoWikiRequest,
    ) -> Result<wenlan_types::repo_wiki::RepoWikiBinding> {
        let url = self.space_wiki_url(space, &["repo"])?;
        let resp = self
            .send(self.http.put(&url).json(req), &format!("PUT {url} failed"))
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json().await.context("parsing wiki repo response")
    }

    /// `DELETE /api/spaces/{space}/wiki/repo`. True when a binding was removed.
    pub async fn unbind_repo_wiki(&self, space: &str) -> Result<bool> {
        let url = self.space_wiki_url(space, &["repo"])?;
        let resp = self
            .send(self.http.delete(&url), &format!("DELETE {url} failed"))
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        let body: serde_json::Value = resp.json().await.context("parsing unbind response")?;
        Ok(body
            .get("removed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    /// `POST /api/spaces/{space}/wiki/docs`: record a doc fix, or change
    /// which docs follow a page.
    pub async fn repo_wiki_docs(
        &self,
        space: &str,
        req: &wenlan_types::repo_wiki::RepoDocsRequest,
    ) -> Result<wenlan_types::repo_wiki::RepoDocsReply> {
        let url = self.space_wiki_url(space, &["docs"])?;
        let path = self.path_of(&url)?;
        let resp = self
            .send(
                self.page_request(reqwest::Method::POST, path)
                    .await?
                    .json(req),
                &format!("POST {url} failed"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json().await.context("parsing wiki docs response")
    }

    /// `POST /api/spaces/{space}/wiki/publish`: write the Space's code pages
    /// into its repository and open or update the pull request.
    pub async fn publish_repo_wiki(
        &self,
        space: &str,
    ) -> Result<wenlan_types::repo_wiki::RepoWikiPublishResult> {
        let url = self.space_wiki_url(space, &["publish"])?;
        let path = self.path_of(&url)?;
        let resp = self
            .send(
                self.page_request(reqwest::Method::POST, path).await?,
                &format!("POST {url} failed"),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json().await.context("parsing wiki publish response")
    }

    pub(crate) async fn project_rule_proposals(
        &self,
        space: &str,
    ) -> Result<Vec<ProjectRuleProposal>> {
        let url = self.space_wiki_url(space, &["rules", "proposals"])?;
        self.post_url_as_person(&url, &serde_json::json!({}), None, true)
            .await
    }

    /// `GET /api/team/joined/library`: best-effort live page counts after a
    /// join. The app remains the authoritative read-through surface if this
    /// optional follow-up cannot reach the team server.
    pub async fn team_joined_library(
        &self,
    ) -> Result<wenlan_types::team_library::JoinedTeamLibraries> {
        self.get_local_as_person("/api/team/joined/library").await
    }

    pub(crate) async fn decide_project_rule_proposal(
        &self,
        space: &str,
        id: &str,
        accept: bool,
    ) -> Result<ProjectRuleProposal> {
        let action = if accept { "accept" } else { "dismiss" };
        let url = self.space_wiki_url(space, &["rules", "proposals", id, action])?;
        self.post_url_as_person(&url, &serde_json::json!({}), None, true)
            .await
    }

    pub(crate) async fn checkout_rules(
        &self,
        repo: std::path::PathBuf,
    ) -> Result<wenlan_types::rulesync::CheckoutRulesReceipt> {
        self.post_json_as_person(
            "/api/rules/setup/checkout",
            &wenlan_types::rulesync::CheckoutRulesRequest { repo },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn use_team_rules_in_repo(
        &self,
        space: &str,
        team: Option<String>,
    ) -> Result<wenlan_types::rulesync::ProjectTeamRulesRequest> {
        let url = self.space_wiki_url(space, &["rules", "team"])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::rulesync::ProjectTeamRulesRequest { team },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn shared_rule_proposals(
        &self,
        space: &str,
    ) -> Result<Vec<wenlan_types::team::TeamRulesProposal>> {
        let url = self.space_wiki_url(space, &["shared-rules", "proposals"])?;
        self.post_url_as_person(&url, &(), None, true).await
    }

    pub(crate) async fn propose_shared_rules(
        &self,
        space: &str,
        markdown: String,
    ) -> Result<String> {
        let url = self.space_wiki_url(space, &["shared-rules", "propose"])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::rulesync::SharedRulesProposalRequest { markdown },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn decide_shared_rules(
        &self,
        space: &str,
        id: &str,
        accept: bool,
    ) -> Result<()> {
        let url = self.space_wiki_url(space, &["shared-rules", "proposals", id, "decision"])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::team::TeamRulesDecisionRequest { accept },
            None,
            true,
        )
        .await
    }

    /// `/api/team/rules/{tail}`: the team host's own Rules review.
    fn team_rules_url(&self, tail: &[&str]) -> Result<String> {
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(["api", "team", "rules"])
            .extend(tail.iter().copied());
        Ok(url.into())
    }

    /// GET /api/team/skills/shared — the skills the team host's owner shares.
    pub(crate) async fn team_skills_shared(&self) -> Result<wenlan_types::team::TeamSkillsShared> {
        self.get_local_as_person("/api/team/skills/shared").await
    }

    /// POST /api/team/skills/share (with `space`) or /unshare (without).
    /// `replace`: the person said yes to replacing a team's copy that holds
    /// a teammate's accepted change.
    pub(crate) async fn team_skills_share(
        &self,
        name: &str,
        space: Option<&str>,
        replace: bool,
    ) -> Result<wenlan_types::team::TeamSkillShareAnswer> {
        let action = if space.is_some() { "share" } else { "unshare" };
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(["api", "team", "skills", action]);
        self.post_url_as_person(
            url.as_str(),
            &wenlan_types::team::TeamSkillShareRequest {
                name: name.into(),
                space: space.map(Into::into),
                replace,
            },
            None,
            true,
        )
        .await
    }

    /// `/api/team/skills/<tail…>` on this client's daemon, each part escaped.
    fn team_skills_url(&self, tail: &[&str]) -> Result<String> {
        let mut url = reqwest::Url::parse(&self.base_url).context("parsing the daemon URL")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("the daemon URL cannot take a path"))?
            .pop_if_empty()
            .extend(["api", "team", "skills"])
            .extend(tail.iter().copied());
        Ok(url.into())
    }

    /// POST /api/team/skills/offer — offers the team's owner a new copy of
    /// a shared skill (UX-SKILL-SHARE-4). From the person's own terminal it
    /// goes as the person; from a terminal that named an AI tool, as their
    /// AI tool.
    pub(crate) async fn team_skills_offer(
        &self,
        request: wenlan_types::team::TeamSkillOfferRequest,
    ) -> Result<wenlan_types::team::TeamSkillOfferAnswer> {
        let url = self.team_skills_url(&["offer"])?;
        self.post_offer(&url, &request).await
    }

    /// POST /api/team/skills/offer/{id}/withdraw — takes back the member's
    /// own skill offer while it waits.
    pub(crate) async fn team_skills_withdraw_offer(
        &self,
        id: &str,
        team: Option<String>,
    ) -> Result<wenlan_types::team::TeamSkillOfferAnswer> {
        let url = self.team_skills_url(&["offer", id, "withdraw"])?;
        self.post_offer(
            &url,
            &wenlan_types::team::TeamRulesOfferWithdrawRequest { team },
        )
        .await
    }

    /// POST /api/team/skills/offers/{id}/decision — the team host's person
    /// accepts a teammate's skill offer or sets it aside.
    pub(crate) async fn team_skills_decide(
        &self,
        id: &str,
        accept: bool,
    ) -> Result<wenlan_types::team::TeamSkillOfferDecision> {
        let url = self.team_skills_url(&["offers", id, "decision"])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::team::TeamRulesDecisionRequest { accept },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn team_rules_shared(&self) -> Result<wenlan_types::team::TeamRulesShared> {
        self.get_local_as_person("/api/team/rules/shared").await
    }

    pub(crate) async fn team_rules_received(
        &self,
    ) -> Result<wenlan_types::team::TeamRulesReceived> {
        self.get_local_as_person("/api/team/rules/received").await
    }

    pub(crate) async fn team_rules_everywhere(
        &self,
        team: Option<String>,
        on: bool,
    ) -> Result<wenlan_types::team::TeamRulesEverywhereAnswer> {
        self.put_local_as_person(
            "/api/team/rules/everywhere",
            &wenlan_types::team::TeamRulesEverywhereRequest { team, on },
        )
        .await
    }

    pub(crate) async fn team_rules_share(
        &self,
        heading: &str,
        space: &str,
        head: Option<String>,
        text: Option<String>,
    ) -> Result<wenlan_types::team::TeamRulesHostDecision> {
        // A share names the text the person said yes to; a take-back none.
        let action = if text.is_some() { "share" } else { "unshare" };
        let url = self.team_rules_url(&[action])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::team::TeamRulesShareRequest {
                heading: heading.into(),
                space: space.into(),
                head,
                text,
            },
            None,
            true,
        )
        .await
    }

    /// POST /api/team/rules/locks — the person locks one rule group on a
    /// team's Rules, as the team's owner or an admin (UX-RULE-SHARE-8).
    pub(crate) async fn team_rules_lock(
        &self,
        request: &wenlan_types::team::TeamRuleLockRequest,
    ) -> Result<wenlan_types::team::TeamRuleLockAnswer> {
        let url = self.team_rules_url(&["locks"])?;
        self.post_url_as_person(&url, request, None, true).await
    }

    /// POST /api/team/rules/unlock — the person takes a lock off.
    pub(crate) async fn team_rules_unlock(
        &self,
        request: &wenlan_types::team::TeamRuleUnlockRequest,
    ) -> Result<wenlan_types::team::TeamRuleLockAnswer> {
        let url = self.team_rules_url(&["unlock"])?;
        self.post_url_as_person(&url, request, None, true).await
    }

    /// POST /api/team/rules/offer — offers a change to one of a team's
    /// Rules pages to its owner. From the person's own terminal it goes as
    /// the person; from a terminal that named an AI tool, as their AI tool.
    pub(crate) async fn team_rules_offer(
        &self,
        request: wenlan_types::team::TeamRulesOfferRequest,
    ) -> Result<wenlan_types::team::TeamRulesOfferAnswer> {
        let url = self.team_rules_url(&["offer"])?;
        self.post_offer(&url, &request).await
    }

    /// POST /api/team/rules/offer/{id}/withdraw — takes back the member's
    /// own offer while it waits.
    pub(crate) async fn team_rules_withdraw_offer(
        &self,
        id: &str,
        team: Option<String>,
    ) -> Result<wenlan_types::team::TeamRulesOfferAnswer> {
        let url = self.team_rules_url(&["offer", id, "withdraw"])?;
        self.post_offer(
            &url,
            &wenlan_types::team::TeamRulesOfferWithdrawRequest { team },
        )
        .await
    }

    async fn post_offer<B: Serialize, A: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
    ) -> Result<A> {
        // `for_local_rules_with_identity` carries a session in the headers only.
        if self.is_the_persons_command() && !self.headers.contains_key(SESSION_HEADER) {
            return self.post_url_as_person(url, body, None, true).await;
        }
        let response = self
            .send(
                self.http.post(url).json(body),
                &format!("POST {url} failed"),
            )
            .await?;
        ensure_ok(response, url)
            .await?
            .json()
            .await
            .with_context(|| format!("parsing {url} response"))
    }

    pub(crate) async fn team_rules_proposals(
        &self,
    ) -> Result<Vec<wenlan_types::team::TeamRulesHostProposal>> {
        let url = self.team_rules_url(&["proposals"])?;
        self.post_url_as_person(&url, &(), None, true).await
    }

    pub(crate) async fn team_rules_propose(&self, space: &str, markdown: String) -> Result<String> {
        let url = self.team_rules_url(&["propose"])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::team::TeamRulesHostProposeRequest {
                space: space.to_string(),
                markdown,
            },
            None,
            true,
        )
        .await
    }

    pub(crate) async fn team_rules_decide(
        &self,
        id: &str,
        accept: bool,
    ) -> Result<wenlan_types::team::TeamRulesHostDecision> {
        let url = self.team_rules_url(&["proposals", id, "decision"])?;
        self.post_url_as_person(
            &url,
            &wenlan_types::team::TeamRulesDecisionRequest { accept },
            None,
            true,
        )
        .await
    }

    /// POST /api/pages/export with `format: "okf"` — write a pure OKF v0.2
    /// bundle of every exportable page into `dir`. Used by
    /// `wenlan export okf`. The daemon owns the safety checks (absolute
    /// path, empty-or-previous-export target); its error text reaches the
    /// caller through `ensure_ok`.
    ///
    /// The daemon version is checked first: a daemon older than
    /// [`OKF_EXPORT_DAEMON_FLOOR`] ignores `format` and writes an Obsidian
    /// export into `dir` while reporting success, so nothing is sent to it.
    pub async fn export_pages_okf(&self, dir: String) -> Result<ExportStats> {
        let version = self.health().await?.version;
        if !daemon_supports_okf_export(&version) {
            anyhow::bail!(
                "OKF export needs Wenlan daemon {OKF_EXPORT_DAEMON_FLOOR} or newer, but the \
                 running daemon is {version}. Run `wenlan restart` so it runs the updated \
                 version (or update the install it starts from), then try again. \
                 Nothing was exported."
            );
        }
        let url = format!("{}/api/pages/export", self.base_url);
        let req = ExportPagesRequest {
            vault_path: Some(dir),
            format: Some(ExportFormat::Okf),
        };
        let resp = self
            .send(
                self.page_request(reqwest::Method::POST, "/api/pages/export")
                    .await?
                    .json(&req),
                &format!("POST {} failed", url),
            )
            .await?;
        let resp = ensure_ok(resp, &url).await?;
        resp.json()
            .await
            .context("parsing /api/pages/export response")
    }
}

fn validate_personal_rule_id(id: &str) -> Result<()> {
    anyhow::ensure!(
        !id.is_empty()
            && id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'),
        "that is not a personal rule version or plan id"
    );
    Ok(())
}

/// The same refusal as [`ONLY_YOU_MANAGE_THE_TEAM`], for joining a team.
const ONLY_YOU_JOIN_A_TEAM: &str = "Only you can join a team. Open the invite link yourself, \
     or run this from your own terminal outside an AI session.";

/// The refusal of the owner's member management to a command that named
/// an AI tool or runs in an AI session, before the daemon is asked.
pub(crate) const ONLY_YOU_MANAGE_THE_TEAM: &str = "Only you can change your team, who is on \
     it and what they can use. Run this from your own terminal outside an AI session.";

/// Why the daemon wrote no fix: its code, and its own sentence.
#[derive(Debug, Deserialize)]
pub(crate) struct FixRefusal {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub error: String,
    /// The tool that was asked, when the daemon says (`claude-code`, `codex`).
    #[serde(default)]
    pub tool: Option<String>,
}

/// A page id that is safe in a URL path.
pub(crate) fn page_id_in_path(id: &str) -> Result<&str> {
    anyhow::ensure!(
        !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "Invalid page id."
    );
    Ok(id)
}

/// The sentence a person-only command shows when Wenlan refused it and this
/// account could not read the person key, so Wenlan cannot tell the command
/// is the person's.
pub(crate) const NO_PERSON_KEY: &str = "Wenlan cannot tell this is you: this command could not \
     read Wenlan's key on this computer. Run it from your own account against the Wenlan on this \
     computer (start it once with `wenlan start`), or do it in the Wenlan app.";

/// A response the daemon answered with a non-success status.
///
/// A 4xx is the daemon telling the person what to change ("too short to
/// save", "page not found"), so when it carries a message that message is
/// the whole error: the status line and the daemon's own address say
/// nothing they can act on. A 4xx with no message, and every other
/// failure, keeps the status and the address.
#[derive(Debug)]
pub struct DaemonRefusal {
    pub status: reqwest::StatusCode,
    url: String,
    message: String,
}

impl std::fmt::Display for DaemonRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A full disk or a locked folder is said in Wenlan's own plain
        // sentence too.
        let own_sentence = self.status.is_client_error()
            || wenlan_types::responses::says_what_to_fix(&self.message);
        if own_sentence && !self.message.is_empty() {
            return write!(f, "{}", self.message);
        }
        write!(f, "Wenlan returned {} for {}", self.status, self.url)?;
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for DaemonRefusal {}

/// The status of a refused request anywhere in `error`'s chain, whether it
/// came through [`ensure_ok`] or from `reqwest` itself.
pub fn refusal_status(error: &anyhow::Error) -> Option<reqwest::StatusCode> {
    error.chain().find_map(|cause| {
        cause
            .downcast_ref::<DaemonRefusal>()
            .map(|refusal| refusal.status)
            .or_else(|| {
                cause
                    .downcast_ref::<reqwest::Error>()
                    .and_then(reqwest::Error::status)
            })
    })
}

/// What to do when the running daemon has no route for this command.
const OLDER_DAEMON: &str = "The Wenlan that is running does not know this command, so it may be \
     an older version. Run `wenlan restart`, then try again.";

/// The daemon's fixed answer for a path it has no route for. A missing page or
/// memory names what was not found instead.
fn route_is_missing(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::NOT_FOUND && daemon_error_message(body) == "not found"
}

fn answered_in_json(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.starts_with("application/json"))
}

/// Non-success response -> a [`DaemonRefusal`] carrying the daemon's own
/// words. Every generic request helper goes through this.
async fn ensure_ok(resp: reqwest::Response, url: &str) -> Result<reqwest::Response> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !serde_json::from_str(&body)
        .is_ok_and(|refusal| wenlan_types::responses::refused_as_wenlan(&refusal))
    {
        let origin = reqwest::Url::parse(url)
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_default();
        if let Some(another) = recovery::another_program_at(&origin).await {
            return Err(another.into());
        }
    }
    Err(DaemonRefusal {
        status,
        url: url.to_owned(),
        message: if route_is_missing(status, &body) {
            OLDER_DAEMON.to_owned()
        } else {
            daemon_refusal_message(status, &body)
        },
    }
    .into())
}

/// What to show for a refusal body. `{"error": "..."}` is the shape every
/// `ServerError` uses; a rejected save answers `{"reason", "detail"}`; a
/// body that is neither (a framework's own text) is shown as it is. The
/// daemon's own sentence refusing a request (4xx) is shown whole, since its
/// last step is often what the person has to do next; a server failure or a
/// framework's own text is cut to a line a terminal can hold.
fn daemon_refusal_message(status: reqwest::StatusCode, body: &str) -> String {
    #[derive(Deserialize)]
    struct Rejection {
        reason: Option<String>,
        detail: Option<String>,
    }
    const MAX: usize = 300;
    let (message, sentence) = match serde_json::from_str::<Rejection>(body) {
        Ok(Rejection {
            reason: Some(reason),
            detail,
        }) => (
            match reason.as_str() {
                "too_short" => {
                    "Not saved: too short to be useful later. Write a full sentence.".to_string()
                }
                "credential_leak" => {
                    "Not saved: this looks like it contains a password or key.".to_string()
                }
                _ => match detail {
                    Some(detail) if !detail.is_empty() => format!("Not saved: {detail}"),
                    _ => format!("Not saved ({reason})."),
                },
            },
            true,
        ),
        _ => {
            let message = daemon_error_message(body);
            // Anything other than the raw text came from an `{"error"}` envelope.
            let sentence = message != body.trim();
            (message, sentence)
        }
    };
    if !(status.is_client_error() && sentence) && message.chars().count() > MAX {
        let cut: String = message.chars().take(MAX).collect();
        return format!("{cut}…");
    }
    message
}

#[derive(Debug)]
pub(crate) struct SharedEditStaleRevision;

impl std::fmt::Display for SharedEditStaleRevision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_MESSAGE)
    }
}

impl std::error::Error for SharedEditStaleRevision {}

pub(crate) fn shared_edit_stale_revision(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|body| {
            body.get("code")
                .and_then(|code| code.as_str())
                .map(str::to_owned)
        })
        .is_some_and(|code| code == wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_CODE)
}

/// `ensure_ok` for the team and sharing commands. A 4xx there is
/// the daemon telling the person what to change ("this is not an invite
/// link", "no member has that id"), so its message is the whole error: the
/// status line and the daemon's own address say nothing they can act on. A
/// 4xx with no message, and every other failure, keeps the full detail.
async fn ensure_team_success(resp: reqwest::Response, url: &str) -> Result<reqwest::Response> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let msg = daemon_error_message(&body);
    if route_is_missing(status, &body) {
        anyhow::bail!(OLDER_DAEMON);
    }
    if status.is_client_error() && !msg.is_empty() {
        anyhow::bail!("{msg}");
    }
    anyhow::bail!("daemon returned {status} for {url}: {msg}");
}

/// Pull the daemon's message out of an error response body: the `error`
/// string when the body is a `{"error": "..."}` JSON object (the shape
/// every `ServerError` response uses), else the raw body trimmed.
fn daemon_error_message(body: &str) -> String {
    #[derive(Deserialize)]
    struct ErrorEnvelope {
        error: String,
    }
    serde_json::from_str::<ErrorEnvelope>(body)
        .map(|envelope| envelope.error)
        .unwrap_or_else(|_| body.trim().to_string())
}

/// First release whose daemon honors `format: "okf"` on
/// `POST /api/pages/export` (#760). The app keeps its own copy in
/// `app/src/search.rs`.
const OKF_EXPORT_DAEMON_FLOOR: &str = "0.18.9";

/// Whether a daemon reporting `version` from `/api/health` writes an OKF
/// bundle. Only a stable `major.minor.patch` counts; a pre-release or an
/// unreadable version is refused, the same rule as the app's daemon floors.
fn daemon_supports_okf_export(version: &str) -> bool {
    fn parse(version: &str) -> Option<(u64, u64, u64)> {
        let core = version.split('+').next()?;
        if core.contains('-') {
            return None;
        }
        let mut parts = core.split('.');
        let parsed = (
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        parts.next().is_none().then_some(parsed)
    }
    let floor = parse(OKF_EXPORT_DAEMON_FLOOR).expect("the OKF export floor is a valid release");
    parse(version).is_some_and(|candidate| candidate >= floor)
}

pub(crate) fn build_list_request(
    limit: Option<usize>,
    memory_type: Option<String>,
    confirmed: Option<bool>,
    held: bool,
) -> ListMemoriesRequest {
    ListMemoriesRequest {
        memory_type,
        space: None,
        limit: limit.unwrap_or(100),
        confirmed,
        held,
        noted_by: None,
        project: None,
        topic: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_list_request, daemon_error_message, daemon_refusal_message,
        daemon_supports_okf_export, refusal_status, route_is_missing, DaemonRefusal, WenlanClient,
    };

    #[test]
    fn okf_export_floor_is_the_first_release_with_the_format() {
        assert!(daemon_supports_okf_export("0.18.9"));
        assert!(daemon_supports_okf_export("0.18.10"));
        assert!(daemon_supports_okf_export("0.19.0+abc123"));
        assert!(daemon_supports_okf_export("1.0.0"));
        assert!(!daemon_supports_okf_export("0.18.8"));
        assert!(!daemon_supports_okf_export("0.18.9-rc.1"));
        assert!(!daemon_supports_okf_export("0.18"));
        assert!(!daemon_supports_okf_export("0.18.9.1"));
        assert!(!daemon_supports_okf_export(""));
    }

    /// A fake daemon on an ephemeral port that answers `/api/health` with
    /// `version` and the export route with fixed stats, one request per
    /// connection, recording each request line until the test stops it.
    fn fake_daemon(
        version: &'static str,
    ) -> (
        String,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<Vec<String>>,
    ) {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};
        use std::sync::atomic::Ordering;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral port");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let base = format!("http://{}", listener.local_addr().expect("local addr"));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while !stop_flag.load(Ordering::Relaxed) {
                let stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("accept failed: {e}"),
                };
                stream.set_nonblocking(false).expect("blocking stream");
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).expect("request line");
                let mut content_length = 0usize;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).expect("header line");
                    if header == "\r\n" || header.is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; content_length];
                reader.read_exact(&mut body).expect("request body");
                let request_line = request_line.trim_end().to_string();
                let json = if request_line.starts_with("GET /api/health ") {
                    format!(r#"{{"status":"ok","db_initialized":true,"version":"{version}"}}"#)
                } else {
                    r#"{"exported":2,"skipped":0,"failed":0}"#.to_string()
                };
                seen.push(request_line);
                let mut stream = reader.into_inner();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                )
                .expect("write response");
            }
            seen
        });
        (base, stop, handle)
    }

    #[tokio::test]
    async fn okf_export_sends_nothing_to_a_daemon_older_than_the_floor() {
        let (base, stop, handle) = fake_daemon("0.18.8");
        let error = client_for(&base)
            .with_recovery(false)
            .export_pages_okf("/tmp/okf-bundle".to_string())
            .await
            .expect_err("a 0.18.8 daemon would write an Obsidian export");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let seen = handle.join().expect("fake daemon thread");

        let text = format!("{error:#}");
        assert!(
            text.contains("needs Wenlan daemon 0.18.9 or newer"),
            "{text}"
        );
        assert!(text.contains("running daemon is 0.18.8"), "{text}");
        assert!(text.contains("wenlan restart"), "{text}");
        assert_eq!(seen, vec!["GET /api/health HTTP/1.1".to_string()]);
    }

    #[tokio::test]
    async fn okf_export_posts_to_a_daemon_at_the_floor() {
        let (base, stop, handle) = fake_daemon("0.18.9");
        let stats = client_for(&base)
            .with_recovery(false)
            .with_person_key_root(std::path::Path::new("/no-such-folder"))
            .export_pages_okf("/tmp/okf-bundle".to_string())
            .await
            .expect("a 0.18.9 daemon writes the bundle");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let seen = handle.join().expect("fake daemon thread");

        assert_eq!(stats.exported, 2);
        assert_eq!(
            seen,
            vec![
                "GET /api/health HTTP/1.1".to_string(),
                "POST /api/pages/export HTTP/1.1".to_string(),
            ]
        );
    }

    #[test]
    fn a_refused_save_says_why_in_plain_words() {
        let body = r#"{"detail":"Only 1 meaningful words (below minimum)","reason":"too_short","status":"rejected"}"#;
        assert_eq!(
            daemon_refusal_message(reqwest::StatusCode::UNPROCESSABLE_ENTITY, body),
            "Not saved: too short to be useful later. Write a full sentence."
        );
        let other = r#"{"detail":"matched system_prompt_markers","reason":"noise_pattern"}"#;
        assert_eq!(
            daemon_refusal_message(reqwest::StatusCode::UNPROCESSABLE_ENTITY, other),
            "Not saved: matched system_prompt_markers"
        );
    }

    #[test]
    fn a_client_error_with_a_message_is_only_that_message() {
        let refusal = DaemonRefusal {
            status: reqwest::StatusCode::NOT_FOUND,
            url: "http://127.0.0.1:7878/api/pages/x".into(),
            message: daemon_refusal_message(
                reqwest::StatusCode::NOT_FOUND,
                r#"{"error":"page not found"}"#,
            ),
        };
        assert_eq!(refusal.to_string(), "page not found");
        let missing = reqwest::StatusCode::NOT_FOUND;
        assert!(route_is_missing(missing, "not found"));
        assert!(route_is_missing(missing, r#"{"error":"not found"}"#));
        assert!(!route_is_missing(missing, r#"{"error":"page not found"}"#));
    }

    #[test]
    fn a_server_error_or_an_empty_refusal_keeps_the_status_and_address() {
        let server = DaemonRefusal {
            status: reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            url: "http://127.0.0.1:7878/api/x".into(),
            message: "boom".into(),
        };
        assert_eq!(
            server.to_string(),
            "Wenlan returned 500 Internal Server Error for http://127.0.0.1:7878/api/x: boom"
        );
        let empty = DaemonRefusal {
            status: reqwest::StatusCode::UNPROCESSABLE_ENTITY,
            url: "http://127.0.0.1:7878/api/x".into(),
            message: String::new(),
        };
        assert_eq!(
            empty.to_string(),
            "Wenlan returned 422 Unprocessable Entity for http://127.0.0.1:7878/api/x"
        );
    }

    #[test]
    fn a_long_server_error_is_cut_to_one_line_worth() {
        let status = reqwest::StatusCode::INTERNAL_SERVER_ERROR;
        let message = daemon_refusal_message(status, &"x".repeat(1000));
        assert_eq!(message.chars().count(), 301);
        assert!(message.ends_with('…'));
        let body = serde_json::json!({ "error": "y".repeat(1000) }).to_string();
        assert_eq!(daemon_refusal_message(status, &body).chars().count(), 301);
        // A framework's own text refusing a request is cut too.
        let raw = daemon_refusal_message(reqwest::StatusCode::BAD_REQUEST, &"z".repeat(1000));
        assert_eq!(raw.chars().count(), 301);
    }

    #[test]
    fn a_long_daemon_refusal_is_shown_whole_with_its_last_step() {
        let sentence = format!(
            "{} answer the card in that tool, then propose the change again.",
            "Only the person can clear this. ".repeat(12)
        );
        let body = serde_json::json!({ "error": sentence }).to_string();
        let message = daemon_refusal_message(reqwest::StatusCode::CONFLICT, &body);
        assert_eq!(message, sentence);
        assert!(message.ends_with("then propose the change again."));
    }

    #[test]
    fn refusal_status_is_found_through_added_context() {
        let error = anyhow::Error::from(DaemonRefusal {
            status: reqwest::StatusCode::CONFLICT,
            url: String::new(),
            message: "already there".into(),
        })
        .context("adding the source");
        assert_eq!(refusal_status(&error), Some(reqwest::StatusCode::CONFLICT));
    }

    #[test]
    fn daemon_error_message_reads_error_envelope() {
        let body =
            r#"{"error":"alias \"origin-core\" is the name of live entity e1; use merge instead"}"#;
        assert_eq!(
            daemon_error_message(body),
            "alias \"origin-core\" is the name of live entity e1; use merge instead"
        );
    }

    #[test]
    fn daemon_error_message_falls_back_to_raw_text() {
        assert_eq!(
            daemon_error_message("  Internal Server Error  "),
            "Internal Server Error"
        );
    }

    #[test]
    fn list_request_can_filter_unconfirmed_memories() {
        let request = build_list_request(Some(20), None, Some(false), false);
        let json = serde_json::to_value(request).expect("serialize list request");
        assert_eq!(json["confirmed"], false);
        assert!(json.get("held").is_none());
    }

    #[test]
    fn list_request_can_ask_for_held_memories_only() {
        let request = build_list_request(Some(20), None, None, true);
        let json = serde_json::to_value(request).expect("serialize list request");
        assert_eq!(json["held"], true);
    }

    #[test]
    fn list_request_omits_confirmation_filter_by_default() {
        let request = build_list_request(Some(20), None, None, false);
        let json = serde_json::to_value(request).expect("serialize list request");
        assert!(json.get("confirmed").is_none());
    }

    #[tokio::test]
    async fn connect_failure_says_what_to_do_next() {
        // An ephemeral port that was just released: nothing listens there.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        drop(listener);
        let base = format!("http://{addr}");
        let client = client_for(&base).with_recovery(false);
        let error = tokio::time::timeout(std::time::Duration::from_secs(10), client.health())
            .await
            .expect("connect failure within 10s")
            .expect_err("nothing listens on the released port");
        let text = format!("{error:#}");
        assert!(
            text.contains(&format!("Wenlan is not running at {base}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("GET {base}/api/health failed")),
            "{text}"
        );
    }

    #[tokio::test]
    async fn ux_skill_2_page_requests_carry_the_person_mark() {
        let keys = tempfile::tempdir().unwrap();
        let key = "5e".repeat(32);
        std::fs::write(wenlan_types::person_key::path_in(keys.path()), &key).unwrap();
        let mut client =
            WenlanClient::for_test("http://127.0.0.1:1").with_person_key_root(keys.path());
        for tool in [false, true] {
            if tool {
                client.headers.insert(
                    "x-agent-name",
                    reqwest::header::HeaderValue::from_static("tool"),
                );
            }
            let request = client
                .page_request(reqwest::Method::GET, "/api/pages/id")
                .await
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(request.headers().contains_key("x-wenlan-caller"), !tool);
            assert_eq!(request.headers().contains_key("x-wenlan-person-key"), !tool);
        }
        // A named tool is refused before restore sends anything.
        let error = client.restore_archived_page("id", 2).await.unwrap_err();
        assert!(error.to_string().contains("running as an AI tool"));
    }

    /// UX-FIND-7: a recall with no AI tool named carries the person key, in the
    /// Space it was given; one that names a tool or its session goes as that tool.
    #[tokio::test]
    async fn ux_find_7_recall_asks_as_the_person_unless_a_tool_is_named() {
        use reqwest::header::HeaderValue;
        let keys = tempfile::tempdir().unwrap();
        let key = "5e".repeat(32);
        std::fs::write(wenlan_types::person_key::path_in(keys.path()), &key).unwrap();
        let answer = serde_json::json!({"results": [], "took_ms": 1.0}).to_string();
        let (base, served) = crate::commands::page_tools::tests::daemon_answering(vec![answer; 3]);
        let mut client = WenlanClient::for_test(&base).with_person_key_root(keys.path());
        client
            .headers
            .insert("x-wenlan-space", HeaderValue::from_static("work"));
        client.recall("trip".into(), 5).await.unwrap();
        client
            .headers
            .insert("x-agent-name", HeaderValue::from_static("codex"));
        client.recall("trip".into(), 5).await.unwrap();
        client.headers.remove("x-agent-name");
        client.session = Some(wenlan_types::SessionRef::parse("codex:thread-1").unwrap());
        client
            .session_announced
            .set(())
            .expect("no session call goes to the stub");
        client.recall("trip".into(), 5).await.unwrap();
        let requests = served.join().unwrap();
        assert!(
            requests[0].contains("x-wenlan-caller: person"),
            "{}",
            requests[0]
        );
        assert!(requests[0].contains(&key), "{}", requests[0]);
        assert!(
            requests[0].contains("x-wenlan-space: work"),
            "{}",
            requests[0]
        );
        for tool in &requests[1..] {
            assert!(!tool.contains("x-wenlan-caller"), "{tool}");
            assert!(!tool.contains(&key), "{tool}");
        }
    }

    /// `wenlan agents edit --enabled/--display-name/--trust` goes as the
    /// person, with the key and no tool name; a description change alone goes
    /// as before, and a command that names a tool may not turn one on or off.
    #[tokio::test]
    async fn turning_a_tool_on_or_off_goes_as_the_person() {
        use reqwest::header::HeaderValue;
        let keys = tempfile::tempdir().unwrap();
        let key = "5e".repeat(32);
        std::fs::write(wenlan_types::person_key::path_in(keys.path()), &key).unwrap();
        let answer = serde_json::json!({
            "id": "a1", "name": "off-bot", "agent_type": "api", "description": null,
            "enabled": true, "trust_level": "full", "last_seen_at": null,
            "memory_count": 0, "created_at": 1, "updated_at": 2
        })
        .to_string();
        let (base, served) = crate::commands::page_tools::tests::daemon_answering(vec![answer; 3]);
        let mut client = WenlanClient::for_test(&base).with_person_key_root(keys.path());
        use wenlan_types::requests::UpdateAgentRequest;
        let switch = UpdateAgentRequest {
            agent_type: None,
            description: None,
            enabled: Some(true),
            trust_level: None,
            display_name: None,
        };
        client.update_agent("off-bot", switch).await.unwrap();
        let trust = UpdateAgentRequest {
            agent_type: None,
            description: None,
            enabled: None,
            trust_level: Some("review".into()),
            display_name: None,
        };
        client.update_agent("off-bot", trust).await.unwrap();
        let description = UpdateAgentRequest {
            agent_type: None,
            description: Some("writes notes".into()),
            enabled: None,
            trust_level: None,
            display_name: None,
        };
        client.update_agent("off-bot", description).await.unwrap();
        client
            .headers
            .insert("x-agent-name", HeaderValue::from_static("off-bot"));
        let named = UpdateAgentRequest {
            agent_type: None,
            description: None,
            enabled: Some(true),
            trust_level: None,
            display_name: None,
        };
        client.update_agent("off-bot", named).await.unwrap_err();
        let requests = served.join().unwrap();
        assert!(
            requests[0].starts_with("put /api/agents/off-bot "),
            "{}",
            requests[0]
        );
        assert!(
            requests[0].contains("x-wenlan-caller: person"),
            "{}",
            requests[0]
        );
        assert!(requests[0].contains(&key), "{}", requests[0]);
        assert!(!requests[0].contains("x-agent-name"), "{}", requests[0]);
        for asked in &requests[..2] {
            assert!(asked.contains("x-wenlan-caller: person"), "{asked}");
            assert!(asked.contains(&key), "{asked}");
        }
        assert!(!requests[2].contains("x-wenlan-caller"), "{}", requests[2]);
        assert!(!requests[2].contains(&key), "{}", requests[2]);
    }

    fn client_for(base_url: &str) -> WenlanClient {
        WenlanClient {
            base_url: base_url.to_string(),
            http: reqwest::Client::new(),
            headers: reqwest::header::HeaderMap::new(),
            recovery_enabled: true,
            session: None,
            session_announced: tokio::sync::OnceCell::new(),
            person_key_root: None,
            page_key: tokio::sync::OnceCell::new(),
        }
    }

    // F1 regression: a client pointed at a remote host must never be treated
    // as merely offline. The integration-level version of this ("capture
    // against an unreachable *remote* WENLAN_HOST must never queue") is not
    // exercised end-to-end here because the sandboxed test environment
    // denies egress to arbitrary hosts (including a nonexistent
    // `*.invalid` one), so a live connection attempt cannot be made to fail
    // fast and deterministically the way `reqwest::Error::is_connect()`
    // would need. `is_local()` is exactly the gate `store`/`brief`/`main`
    // check before queueing, so pinning its behavior on both loopback and
    // remote URLs covers the same guarantee without depending on sandbox or
    // real-world DNS timing.
    #[test]
    fn is_local_accepts_only_loopback_hosts() {
        assert!(client_for("http://127.0.0.1:7878").is_local());
        assert!(client_for("http://localhost:7878").is_local());
        assert!(client_for("http://[::1]:7878").is_local());
        assert!(!client_for("http://wenlan-outbox-nonlocal.invalid:7878").is_local());
        assert!(!client_for("http://example.com:7878").is_local());
    }
}
