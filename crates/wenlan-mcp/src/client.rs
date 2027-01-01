use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Client;
use serde::{de::DeserializeOwned, Serialize};
use wenlan_types::{session_context, SessionRef, UpsertSessionRequest, SESSION_HEADER};

const DEFAULT_HTTP_URL: &str = "http://127.0.0.1:7878";
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_ERROR_RESPONSE_BYTES: usize = 64 * 1024;

/// Single source of truth for the space-lock header name.
/// Mirrors the daemon's `X-Wenlan-Space` constant (daemon dual-reads the legacy x-origin-space).
/// HTTP normalises to lowercase.
const SPACE_HEADER: &str = "x-wenlan-space";
const SPACE_ID_HEADER: &str = "x-wenlan-space-id";

#[cfg(feature = "in-process-test")]
type InProcessTransport = Arc<
    dyn Fn(
            reqwest::Request,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<reqwest::Response, WenlanError>> + Send>,
        > + Send
        + Sync,
>;

/// The MCP connection's resolved caller identity, shared by provenance and
/// every daemon request header. An explicitly configured name is immutable;
/// an implicit fallback may be replaced by the MCP initialize handshake.
#[derive(Clone, Debug)]
pub struct AgentIdentity {
    name: Arc<Mutex<String>>,
    explicit: bool,
    /// The team member this connection writes for, on a team server: the
    /// name sent is then `<tool>@team.<member>`
    /// (`wenlan_types::team::team_agent_name`), so the server files the
    /// tool's edits under that member.
    member: Option<String>,
}

impl AgentIdentity {
    pub fn new(name: String, explicit: bool) -> Self {
        Self {
            name: Arc::new(Mutex::new(name)),
            explicit,
            member: None,
        }
    }

    /// The same identity, writing for team member `member`.
    pub fn for_team_member(mut self, member: String) -> Self {
        self.member = Some(member);
        self
    }

    pub fn current(&self) -> String {
        let name = self
            .name
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        match &self.member {
            Some(member) => wenlan_types::team::team_agent_name(&name, member),
            None => name,
        }
    }

    /// Apply a name learned from MCP initialize only when configuration did
    /// not explicitly choose the connection identity.
    pub fn observe_mcp_client(&self, name: &str) -> bool {
        if self.explicit || name.is_empty() {
            return false;
        }
        let mut current = self
            .name
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current == name {
            return false;
        }
        *current = name.to_string();
        true
    }

    /// The team member this connection writes for, if any.
    pub fn team_member(&self) -> Option<&str> {
        self.member.as_deref()
    }

    pub fn is_explicit(&self) -> bool {
        self.explicit
    }
}

impl From<String> for AgentIdentity {
    fn from(name: String) -> Self {
        Self::new(name, true)
    }
}

/// Discover the Wenlan server URL.
/// Priority: CLI flag > HTTP default.
/// Note: UDS discovery disabled — reqwest doesn't support unix:// URLs natively.
/// Wenlan always binds HTTP on 127.0.0.1:7878 alongside UDS, so HTTP is reliable.
pub fn discover_origin_url(cli_url: Option<String>) -> String {
    if let Some(url) = cli_url {
        return url;
    }

    DEFAULT_HTTP_URL.to_string()
}

/// HTTP client for the Wenlan REST API.
#[derive(Clone)]
pub struct WenlanClient {
    client: Client,
    #[cfg(feature = "in-process-test")]
    in_process: Option<InProcessTransport>,
    base_url: String,
    agent_identity: Option<AgentIdentity>,
    /// Answers go to a web AI tool, whose person may be on another device.
    over_web: bool,
    in_terminal: bool,
    /// The AI session this clone writes for, sent as `x-wenlan-session`.
    session: Option<SessionRef>,
    /// Sessions the daemon has been told about, shared by every clone.
    announced: Arc<tokio::sync::Mutex<HashSet<String>>>,
}

/// Max retries on connection errors (daemon restarting).
const MAX_RETRIES: u32 = 3;
/// Backoff per retry: attempt 1 = 1s, attempt 2 = 2s, attempt 3 = 3s.
/// Total worst-case wait: ~6s, covering a typical daemon restart.
const BACKOFF_BASE: Duration = Duration::from_secs(1);
/// How long a session start waits for the person's working rules.
const STARTUP_RULES_TIMEOUT: Duration = Duration::from_secs(5);

pub use wenlan_types::receipt::OpenItem;

impl WenlanClient {
    /// The AI session this clone writes for, if one resolved.
    pub fn session(&self) -> Option<&SessionRef> {
        self.session.as_ref()
    }

    pub fn opener(&self) -> wenlan_types::receipt::Opener<'_> {
        wenlan_types::receipt::Opener {
            base_url: &self.base_url,
            over_web: self.over_web,
            team_member: self.is_team_member(),
            in_terminal: self.in_terminal,
        }
    }
    fn is_team_member(&self) -> bool {
        self.agent_identity
            .as_ref()
            .and_then(AgentIdentity::team_member)
            .is_some()
    }
    pub fn web_address(&self, item: &OpenItem<'_>) -> Option<String> {
        self.opener().web_address(item)
    }
    pub fn open_parts(&self, item: &OpenItem<'_>) -> (Option<String>, Option<String>) {
        self.opener().open_parts(item)
    }
    pub fn review_command(&self) -> Option<String> {
        self.opener().review_command()
    }
    pub fn answer_rule_line(&self) -> Option<String> {
        self.opener().answer_rule_line()
    }

    /// The CLI started this server, so its terminal already reaches this
    /// Wenlan and a plain `wenlan undo CODE` works there.
    pub fn with_in_terminal(mut self, in_terminal: bool) -> Self {
        self.in_terminal = in_terminal;
        self
    }
    pub fn with_over_web(mut self, over_web: bool) -> Self {
        self.over_web = over_web;
        self
    }

    pub fn new(base_url: String) -> Self {
        Self::with_http_client(base_url, Client::new())
    }

    /// Build a client for a daemon transport configured by the caller.
    pub fn with_http_client(base_url: String, client: Client) -> Self {
        Self {
            client,
            #[cfg(feature = "in-process-test")]
            in_process: None,
            base_url,
            agent_identity: None,
            over_web: false,
            in_terminal: false,
            session: None,
            announced: Arc::default(),
        }
    }

    /// Let the daemon's listener tests exercise real MCP requests through an
    /// in-process router on hosts where binding a loopback socket is denied.
    #[cfg(feature = "in-process-test")]
    pub fn with_in_process_transport<F, Fut>(mut self, send: F) -> Self
    where
        F: Fn(reqwest::Request) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<reqwest::Response, WenlanError>> + Send + 'static,
    {
        self.in_process = Some(Arc::new(move |request| Box::pin(send(request))));
        self
    }

    /// A clone whose requests carry the caller's session, or `self` unchanged
    /// when none resolves. `explicit` is the tool's `session` argument; it
    /// wins over `WENLAN_SESSION`, the conversation Codex names in the call, and
    /// `CODEX_THREAD_ID`. The last three count only when `use_env` (a local
    /// server, not a remote-facing one). The first
    /// time a session is seen the daemon is told where it ran. Best effort:
    /// a bad session or an unreachable daemon never fails the write.
    pub async fn for_session(&self, explicit: Option<&str>, use_env: bool) -> WenlanClient {
        let env = |name| std::env::var(name).ok().filter(|_| use_env);
        let named = env(session_context::SESSION_ENV);
        let thread = crate::lock_state::calling_codex_thread()
            .filter(|_| use_env)
            .or_else(|| env(session_context::CODEX_THREAD_ENV));
        let resolved =
            session_context::resolve_session(explicit, named.as_deref(), thread.as_deref());
        for warning in &resolved.warnings {
            tracing::warn!("{warning}");
        }
        let Some(session) = resolved.session else {
            return self.clone();
        };
        let mut client = self.clone();
        client.session = Some(session.clone());
        client.announce_session(&session, use_env).await;
        client
    }

    /// Carry the session the environment names on every request, those no
    /// tool call stamps too. For a local stdio server only: a remote-facing
    /// one must not take its own host's session for the caller's.
    pub fn with_env_session(mut self) -> Self {
        self.session = session_context::resolve_session_from_env(None).session;
        self
    }

    async fn announce_session(&self, session: &SessionRef, with_context: bool) {
        let mut announced = self.announced.lock().await;
        if announced.contains(&session.to_string()) {
            return;
        }
        let owned = session.clone();
        // The server's cwd and repository describe the caller only for a local
        // stdio server; a remote-facing one reports just the session name.
        let request = tokio::task::spawn_blocking(move || {
            if with_context {
                session_context::build_upsert_request(
                    &owned,
                    session_context::process_work_context(),
                    &session_context::TranscriptRoots::from_env(dirs::home_dir()),
                )
            } else {
                UpsertSessionRequest {
                    session: owned.to_string(),
                    ..UpsertSessionRequest::default()
                }
            }
        })
        .await;
        let Ok(request) = request else {
            return;
        };
        let sent = self
            .attach_common_headers(self.client.post(format!("{}/api/sessions", self.base_url)))
            .json(&request)
            .timeout(Duration::from_secs(3))
            .send()
            .await;
        match sent {
            Ok(_) => {
                announced.insert(session.to_string());
            }
            Err(error) => tracing::debug!(%error, "could not record session metadata"),
        }
    }

    /// The names of the registered Spaces, asked once with a short timeout
    /// and no retry. `None` when the daemon did not answer: the caller keeps
    /// what it knew.
    pub async fn space_names(&self) -> Option<HashSet<String>> {
        let spaces = self.spaces().await?;
        Some(spaces.into_iter().map(|space| space.name).collect())
    }

    /// The registered Spaces, the one worked in last first, then by name.
    /// Asked like [`Self::space_names`].
    pub async fn spaces_by_last_work(&self) -> Option<Vec<wenlan_types::Space>> {
        let mut spaces = self.spaces().await?;
        spaces.sort_by(|a, b| (b.worked_at, &a.name).cmp(&(a.worked_at, &b.name)));
        Some(spaces)
    }

    async fn spaces(&self) -> Option<Vec<wenlan_types::Space>> {
        let response = self
            .attach_common_headers(self.client.get(format!("{}/api/spaces", self.base_url)))
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.json().await.ok()
    }

    /// The working rules for `space` (or the every-Space ones), asked once
    /// at start with no retry, so a stopped daemon delays nothing: a closed
    /// loopback port is refused at once. A running daemon with a large library
    /// can take most of a second to answer, and a one-second limit dropped the
    /// rules from about one start in eight, so it gets
    /// [`STARTUP_RULES_TIMEOUT`]. `None` when the daemon did not answer.
    pub async fn startup_rules(
        &self,
        space: Option<&str>,
    ) -> Option<wenlan_types::skills::SpaceRulesResponse> {
        let mut request = self
            .client
            .get(format!("{}/api/skills/rules", self.base_url));
        if let Some(space) = space {
            request = request.query(&[("space", space)]);
        }
        let response = self
            .attach_common_headers(request)
            .header(wenlan_types::sessions::CONNECTING_HEADER, "1")
            .timeout(STARTUP_RULES_TIMEOUT)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.json().await.ok()
    }

    /// Set the agent name to be sent as `x-agent-name` header on every request.
    pub fn with_agent_name(mut self, name: String) -> Self {
        self.agent_identity = Some(AgentIdentity::from(name));
        self
    }

    /// Use the same resolved identity as the MCP tool server, so initialize
    /// fallback cannot make the request header and stored provenance diverge.
    pub fn with_agent_identity(mut self, identity: AgentIdentity) -> Self {
        self.agent_identity = Some(identity);
        self
    }

    /// Retry a request on connection errors (daemon restarting).
    /// Only retries on connect failures; non-connect errors and HTTP responses
    /// are returned immediately.
    async fn send_with_retry(
        &self,
        build: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, WenlanError> {
        self.send_attempts(MAX_RETRIES, build).await
    }

    /// [`Self::send_with_retry`] with a chosen number of attempts.
    async fn send_attempts(
        &self,
        attempts: u32,
        build: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, WenlanError> {
        #[cfg(feature = "in-process-test")]
        if let Some(send) = &self.in_process {
            let request = build()
                .build()
                .map_err(|e| WenlanError::Unreachable(e.to_string()))?;
            return send(request).await;
        }
        let mut last_err = None;
        for attempt in 0..attempts {
            if attempt > 0 {
                tokio::time::sleep(BACKOFF_BASE * attempt).await;
            }
            match build().send().await {
                Ok(resp) => {
                    return self.unless_another_program(resp).await;
                }
                Err(e) if e.is_connect() => {
                    tracing::debug!(attempt, "daemon unreachable, retrying");
                    last_err = Some(e);
                }
                Err(e) => {
                    // Connected, then no answer (timeout, reset): the daemon is
                    // running and the request may have landed.
                    tracing::debug!(error = %e, "daemon request failed");
                    return Err(WenlanError::NoAnswer);
                }
            }
        }
        if let Some(error) = last_err {
            tracing::debug!(error = %error, "daemon unreachable");
            return Err(self.unreachable(&error));
        }
        Err(WenlanError::Unreachable(self.base_url.clone()))
    }

    /// The answer, unless it came from another program that took Wenlan's port
    /// on this computer. Only what is not Wenlan's usual answer is looked into:
    /// a web page, plain text, or a refusal in JSON without Wenlan's shape.
    /// The health check then says who answers.
    async fn unless_another_program(
        &self,
        answer: reqwest::Response,
    ) -> Result<reqwest::Response, WenlanError> {
        let status = answer.status();
        let kind = answer
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|kind| kind.to_str().ok())
            .unwrap_or_default();
        let foreign = kind.starts_with("text/html") || kind.starts_with("text/plain");
        let refused_in_json = kind.starts_with("application/json")
            && !status.is_success()
            && answer
                .content_length()
                .is_some_and(|length| length <= MAX_ERROR_RESPONSE_BYTES as u64);
        if !self.is_local() || !(foreign || refused_in_json) {
            return Ok(answer);
        }
        let mut whole = http::Response::new(());
        *whole.status_mut() = status;
        *whole.headers_mut() = answer.headers().clone();
        let answer = if refused_in_json {
            let body = answer.bytes().await.map_err(|_| WenlanError::Deserialize)?;
            let wenlans = serde_json::from_slice(&body)
                .is_ok_and(|refusal| wenlan_types::responses::refused_as_wenlan(&refusal));
            let answer = reqwest::Response::from(whole.map(|()| body));
            if wenlans {
                return Ok(answer);
            }
            answer
        } else {
            answer
        };
        if self.another_program_has_the_port().await {
            return Err(WenlanError::Api {
                status: status.as_u16(),
                reason: Some(ANOTHER_PROGRAM.to_owned()),
            });
        }
        Ok(answer)
    }

    /// Of another computer the cause is all a person has to go by.
    fn unreachable(&self, error: &reqwest::Error) -> WenlanError {
        if !self.in_terminal || self.is_local() {
            return WenlanError::Unreachable(self.base_url.clone());
        }
        let mut cause: &dyn std::error::Error = error;
        while let Some(under) = cause.source() {
            cause = under;
        }
        WenlanError::Unreachable(format!("{} ({cause})", self.base_url))
    }

    async fn another_program_has_the_port(&self) -> bool {
        // A proxy's own answer says nothing about this computer.
        let Ok(client) = Client::builder()
            .timeout(std::time::Duration::from_secs(2))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
        else {
            return false;
        };
        let health = client
            .get(format!("{}/api/health", self.base_url))
            .send()
            .await;
        let Ok(mut health) = health else {
            return false;
        };
        let mut body = Vec::new();
        loop {
            let part = match health.chunk().await {
                Ok(Some(part)) => part,
                Ok(None) => break,
                Err(_) => return false,
            };
            body.extend_from_slice(&part);
            // Wenlan's own answer is a few lines.
            if body.len() > MAX_ERROR_RESPONSE_BYTES {
                return true;
            }
        }
        !body.is_empty() && !wenlan_types::responses::health_is_wenlans(&body)
    }

    pub(crate) fn is_local(&self) -> bool {
        is_local_url(&self.base_url)
    }

    /// Parse a successful response body as JSON.
    fn parse_response<R: DeserializeOwned>(bytes: &[u8]) -> Result<R, WenlanError> {
        serde_json::from_slice::<R>(bytes).map_err(|_| WenlanError::Deserialize)
    }

    /// Read a bounded response body. Non-success bodies are parsed only for a
    /// stable machine-code reason; arbitrary daemon text is never propagated.
    async fn read_body(mut resp: reqwest::Response) -> Result<Vec<u8>, WenlanError> {
        let status = resp.status();
        let limit = if status.is_success() {
            MAX_RESPONSE_BYTES
        } else {
            MAX_ERROR_RESPONSE_BYTES
        };
        if resp
            .content_length()
            .is_some_and(|length| length > limit as u64)
        {
            return Err(WenlanError::ResponseTooLarge);
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| WenlanError::Deserialize)? {
            if body.len().saturating_add(chunk.len()) > limit {
                return Err(WenlanError::ResponseTooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let stopped = wenlan_types::responses::PAGE_STOPPED;
            return Err(WenlanError::Api {
                status: status.as_u16(),
                reason: if status.as_u16() == 403 && body == stopped.as_bytes() {
                    Some(stopped.to_string())
                } else {
                    parse_api_error_reason(&body)
                },
            });
        }
        Ok(body)
    }

    /// Attach per-request headers common to all daemon calls:
    /// `x-agent-name` (when set), `x-wenlan-session` (when the caller has a
    /// session) and `x-wenlan-space` (when space is locked).
    fn attach_common_headers(&self, mut req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(identity) = &self.agent_identity {
            req = req.header("x-agent-name", identity.current());
        }
        if let Some(session) = &self.session {
            req = req.header(SESSION_HEADER, session.to_string());
        }
        if crate::tools::muse_surface::plain_reply() {
            req = req.header(
                wenlan_types::sessions::SURFACE_HEADER,
                wenlan_types::sessions::DIRECTORY_SURFACE,
            );
        }
        if let Some(space) = crate::lock_state::locked_space() {
            req = req.header(SPACE_HEADER, space);
            if let Some(id) = crate::lock_state::locked_space_id() {
                req = req.header(SPACE_ID_HEADER, id);
            }
        }
        req
    }

    /// GET request, deserialize JSON response.
    pub async fn get<R: DeserializeOwned>(&self, path: &str) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.get(&url);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    pub async fn get_with_query<Q: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        query: &Q,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.get(&url).query(query);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// Source reads must receive the daemon's exact acknowledgement of the
    /// requested Space; older daemons silently ignore query selectors.
    pub(crate) async fn get_source_scoped<R: DeserializeOwned>(
        &self,
        path: &str,
        space: &str,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                self.attach_common_headers(self.client.get(&url).query(&[("space", space)]))
            })
            .await?;
        if resp.status().is_success() {
            let expected: String = space
                .bytes()
                .map(|byte| match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        char::from(byte).to_string()
                    }
                    _ => format!("%{byte:02X}"),
                })
                .collect();
            if resp
                .headers()
                .get("x-wenlan-source-scope")
                .and_then(|value| value.to_str().ok())
                != Some(expected.as_str())
            {
                return Err(WenlanError::SourceScopeNotConfirmed);
            }
        }
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// POST request with JSON body, deserialize JSON response.
    pub async fn post<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.post(&url).json(body);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// [`Self::get`] with one extra request header, for a value that belongs
    /// to this one call (the AI-tool caller marker).
    pub async fn get_with_header<R: DeserializeOwned>(
        &self,
        path: &str,
        name: &'static str,
        value: &str,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.get(&url);
                self.attach_common_headers(req).header(name, value)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// [`Self::post`] with a single attempt: an unreachable daemon fails at
    /// once instead of waiting through the restart backoff. For a caller that
    /// must never make a person wait (the connection handshake).
    pub async fn post_once<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_attempts(1, || {
                let req = self.client.post(&url).json(body);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// [`Self::post`] with one extra request header, for a value that belongs
    /// to this one call (the verified web app name of a suggestion, or the
    /// AI-tool caller marker).
    pub async fn post_with_header<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        name: &'static str,
        value: &str,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.post(&url).json(body);
                self.attach_common_headers(req).header(name, value)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    pub async fn post_save<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        tokio::time::timeout(SAVE_DEADLINE, self.post(path, body))
            .await
            .unwrap_or(Err(WenlanError::Busy))
    }

    /// [`Self::post_with_header`] for a save, with [`SAVE_DEADLINE`].
    pub async fn post_save_with_header<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        name: &'static str,
        value: &str,
    ) -> Result<R, WenlanError> {
        tokio::time::timeout(
            SAVE_DEADLINE,
            self.post_with_header(path, body, name, value),
        )
        .await
        .unwrap_or(Err(WenlanError::Busy))
    }

    /// [`Self::put`] for a save, with [`SAVE_DEADLINE`].
    pub async fn put_save<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        tokio::time::timeout(SAVE_DEADLINE, self.put(path, body))
            .await
            .unwrap_or(Err(WenlanError::Busy))
    }

    pub async fn post_with_query<Q: Serialize, B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        query: &Q,
        body: &B,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.post(&url).query(query).json(body);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// POST request with empty body, deserialize JSON response.
    /// Used for mutate endpoints where the id is in the path and no body is needed.
    pub async fn post_empty<R: DeserializeOwned>(&self, path: &str) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.post(&url);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// DELETE request, deserialize JSON response.
    pub async fn delete<R: DeserializeOwned>(&self, path: &str) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.delete(&url);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// DELETE request with a JSON body (the row to remove is named by fields,
    /// not by a path segment), deserialize JSON response.
    pub async fn delete_with_body<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.delete(&url).json(body);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// PUT request with JSON body, deserialize JSON response.
    pub async fn put<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.put(&url).json(body);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// PATCH request with JSON body, deserialize JSON response.
    pub async fn patch<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, WenlanError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .send_with_retry(|| {
                let req = self.client.patch(&url).json(body);
                self.attach_common_headers(req)
            })
            .await?;
        let bytes = Self::read_body(resp).await?;
        Self::parse_response(&bytes)
    }

    /// Query the daemon's /api/health, compare versions, and return a
    /// human-readable warning if wenlan-mcp is older than the daemon's minor.
    /// Returns None if compatible OR if the daemon is unreachable / response
    /// can't be parsed (handshake never blocks startup).
    pub async fn version_handshake(&self) -> Option<String> {
        let url = format!("{}/api/health", self.base_url);
        // Bypass send_with_retry: a 6s retry loop at startup against a missing
        // or hung daemon would be worse UX than a silent skip. 2s timeout bounds
        // the worst case where the daemon socket accepts but the handler stalls.
        let resp = self
            .attach_common_headers(self.client.get(&url))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .ok()?;
        let body: serde_json::Value = resp.json().await.ok()?;
        let daemon_version = body["version"].as_str()?;
        handshake_message(env!("CARGO_PKG_VERSION"), daemon_version)
    }
}

/// The handshake warning for a daemon version, or `None` when the two are
/// compatible. Build metadata (`+g<sha8>`) goes through the semver compare and
/// never skips the check: a published daemon carries it too, because its binary
/// is built before its release tag exists.
fn handshake_message(mcp_version: &str, daemon_version: &str) -> Option<String> {
    use crate::version_check::{compare, VersionStatus};

    match compare(mcp_version, daemon_version) {
        VersionStatus::Compatible => None,
        VersionStatus::McpOutdated { mcp, daemon } => Some(format!(
            "Your wenlan-mcp v{mcp} is older than the daemon v{daemon}. \
             Run `brew upgrade wenlan-mcp` (or `npm update -g wenlan-mcp`)."
        )),
        VersionStatus::DaemonOutdated { mcp, daemon } => Some(format!(
            "The Wenlan daemon is running v{daemon} but wenlan-mcp v{mcp} is installed. \
             The daemon was not restarted after an upgrade. Run `wenlan restart` to load it."
        )),
    }
}

/// Longest a save waits for the daemon. ChatGPT gives up on a tool call at
/// about five minutes; answering first lets the save say what happened.
pub const SAVE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(240);

/// Whether an address is Wenlan's on this computer.
pub(crate) fn is_local_url(address: &str) -> bool {
    reqwest::Url::parse(address)
        .is_ok_and(|url| matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
}

#[derive(Debug, thiserror::Error)]
pub enum WenlanError {
    #[error("Wenlan is not reachable: {0}")]
    Unreachable(String),

    #[error("Wenlan API error (HTTP {status})")]
    Api { status: u16, reason: Option<String> },

    #[error("Failed to parse Wenlan response")]
    Deserialize,

    #[error("The daemon did not confirm the requested source Space scope")]
    SourceScopeNotConfirmed,

    #[error("Wenlan response exceeds the size limit")]
    ResponseTooLarge,

    /// A save got no answer within [`SAVE_DEADLINE`]. It may still land.
    #[error("Wenlan did not answer the save in time")]
    Busy,

    #[error("Wenlan did not answer in time")]
    NoAnswer,
}

/// The reason this client gives when the refusal is not Wenlan's: another
/// program took its port. No daemon sends it.
pub(crate) const ANOTHER_PROGRAM: &str =
    "Another program is using Wenlan's address. Stop that program, then run `wenlan start`.";

/// The refusals of `/api/knowledge/folders/rename` and `/delete`.
const FOLDER_REFUSALS: [&str; 15] = [
    "folder_space_limited",
    "folder_is_space",
    "folder_is_team",
    "folder_is_vault",
    "folder_is_section",
    "folder_missing",
    "folder_busy",
    "folder_name_taken",
    "folder_name_invalid",
    "folder_name_reserved",
    "folder_has_files",
    "folder_has_pages",
    "folder_has_persons_pages",
    "folder_changed",
    "folder_page_stays",
];

/// The daemon's refusal of skill and tool steps while tool sync is off.
pub(crate) const TOOL_SYNC_OFF: &str = "Tool sync is off. Turn it on with `wenlan rules on`.";

pub(crate) fn parse_api_error_reason(bytes: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct ApiErrorBody {
        error: Option<String>,
        reason: Option<String>,
        code: Option<String>,
    }

    let body: ApiErrorBody = serde_json::from_slice(bytes).ok()?;
    let reason = body.error.or(body.reason)?;
    // Why a folder was not renamed or deleted, for the two tools that run
    // only on the person's own computer: names `list_folders` gives as well,
    // counts, and one file that keeps the folder.
    if body
        .code
        .is_some_and(|code| FOLDER_REFUSALS.contains(&code.as_str()))
    {
        return Some(reason);
    }
    // Two refusals the daemon gives as a sentence.
    if reason.starts_with("source_memory_ids must not be empty for a page that has sources") {
        return Some("page_sources_required".to_owned());
    }
    if reason == "page title already exists" {
        return Some("page_space_title_taken".to_owned());
    }
    // Fixed personal-rule waits, and the fixed refusals of choosing a team,
    // hold no submitted text or paths.
    if wenlan_types::personal_rules::refusal::is_fixed(&reason)
        || wenlan_types::team::team_choice::is_fixed(&reason)
        || wenlan_types::ai_memory_import::is_fixed_refusal(&reason)
        || wenlan_types::about_you::refusal::is_fixed(&reason)
        || reason == wenlan_types::steep::SENTENCE_CHECK_OTHER_READER
        || wenlan_types::responses::says_what_to_fix(&reason)
        || reason == wenlan_types::rulesync_skill::SKILL_CHANGED_SINCE_READ
    {
        return Some(reason);
    }
    // The fixed refusals of deciding a held memory, and of saving a link, hold
    // no submitted text.
    if matches!(
        reason.as_str(),
        "This memory changed. Ask again to see the current versions."
            | wenlan_types::requests::WAITING_MEMORY_CHANGED
            | wenlan_types::requests::WAITING_MEMORY_REPLACED
            | TOOL_SYNC_OFF
            | "A tool's rule file needs review first. Review it in Rules, then confirm this preference again."
            | "This link is already saved outside the Space this connection is limited to. Nothing was saved or changed. Tell the person"
    ) {
        return Some(reason);
    }
    // Why a save was refused, in fixed words.
    if let Some(told) = wenlan_types::save_refusal::for_tools(&reason) {
        return Some(told);
    }
    // A "needs review first" refusal keeps only its opening: tool names and
    // fixed words. The file and reason after it stay behind.
    if let Some(opening) = wenlan_types::personal_rules::refusal::needs_review_first(&reason) {
        return Some(opening.to_owned());
    }
    let code = reason
        .split_once(':')
        .map_or(reason.as_str(), |(code, _)| code);
    let safe = matches!(
        code,
        "repair_background_writer_busy"
            | "repair_write_fence_conflict"
            | "repair_write_fence_expired"
            | "repair_handoff_manifest_mismatch"
            | "repair_verification_manifest_mismatch"
            | "repair_non_target_state_changed"
            | "repair_verification_state_changed"
            | "repair_verification_reports_stale"
            | "repair_verification_report_mismatch"
            | "repair_verification_catalog_mismatch"
            | "repair_target_stale"
            | "repair_plan_entry_too_large"
            | "repair_source_reports_stale"
            | "page_revision_outdated"
            | "page_revision_basis_refused"
            | "page_revision_replaced"
            | "noise_pattern"
            | "too_short"
            | "not_novel"
            | "credential_leak"
            | "embedding_unavailable"
            | "duplicate"
            | "unknown"
            | "code_basis_invalid"
            | "steep_not_waiting"
            | "steep_held"
            | "steep_changed"
            | "steep_token_gone"
            | "steep_invalid"
            | "steep_citations"
            | "citations_unsupported"
            | "source_read_refused"
            | "attachment_type_unsupported"
            | "attachment_content_mismatch"
            | "attachment_not_found"
            | "attachment_too_large"
            | "attachment_empty"
            | "page_is_the_persons"
            | "page_changed"
            | "permanent_delete_needs_person"
            | "confirm_needs_person"
            | "personal_rule_credential"
            | "held_skill_unknown"
            | "held_skill_file_unknown"
            | "held_skill_file_unreadable"
            | "held_skill_withheld"
            | "attachment_not_a_file"
            | "attachment_path_not_absolute"
            | "attachment_name_taken"
            | "doc_fix_refused"
            | "note_ai_changes_never"
            | "note_outside_vault"
            | "note_is_wenlan_page"
            | "note_not_markdown"
            | "note_path_invalid"
            | "note_proposal_unchanged"
            | "note_proposal_too_large"
            | "note_change_needs_proposal"
            | "restore_version_conflict"
            | "restore_version_unknown"
            | "restore_version_current"
            | "restore_page_archived"
            | "restore_needs_person_asked"
            | "person_asked_invalid"
            | "page_space_version_conflict"
            | "page_space_title_taken"
            | "page_space_not_movable"
            | "page_space_unknown"
            | "unknown Space"
            | "web_access_space_gone"
            | "page_space_needs_global_scope"
            | "look_refused"
            | "rule_save_refused"
            | "web_suggestion_refused"
    );
    if !safe {
        return None;
    }
    if code == "personal_rule_credential" {
        let detail = reason.split_once(':')?.1.trim();
        let (layer, line) = detail.strip_prefix("layer=")?.split_once(" line=")?;
        if !matches!(
            layer,
            "shared"
                | "shared-source"
                | "claudecode"
                | "codexcli"
                | "geminicli"
                | "antigravity-ide"
                | "copilotcli"
                | "cursor"
                | "opencode"
                | "musecode"
        ) {
            return None;
        }
        let line: usize = line.parse().ok()?;
        if line == 0 {
            return None;
        }
        return Some(format!("{code}: layer={layer} line={line}"));
    }
    // A refused `code_basis` entry is explained in words built only from the
    // caller's own entry (its path) and a fixed problem phrase, so the agent
    // can tell which entry was bad. Every other reason stays a bare code.
    // A steep refusal is a fixed sentence from the daemon (counts at most),
    // and the agent acts on it: claim again, fix a citation, pick another
    // page. A write's citations refusal carries only counts. A refused change
    // to a person's note is a fixed sentence pointing at propose_note_change.
    // A source-read refusal keeps only the positions of the caller's own
    // source ids that could not be read and the kind of target, parsed
    // strictly, so the agent can name the ids it sent. Anything else in the
    // message stays withheld.
    if code == "source_read_refused" {
        return Some(
            match reason
                .split_once(':')
                .and_then(|(_, d)| source_read_detail(d))
            {
                Some(detail) => format!("{code}: {detail}"),
                None => code.to_string(),
            },
        );
    }
    if code == "code_basis_invalid"
        || code.starts_with("steep_")
        || code == "citations_unsupported"
        || code == "note_change_needs_proposal"
        || code == "doc_fix_refused"
        || code == "look_refused"
        // Saving or removing a rule: a fixed sentence from the daemon that
        // holds no page text, and tells the agent what to ask the person.
        || code == "rule_save_refused"
        // A confirm only the person can give: a fixed sentence saying where
        // they give it, so the tool can tell them.
        || code == "confirm_needs_person"
        // A web app's rule or skill suggestion: a fixed sentence from the
        // daemon saying why it was not filed for the person.
        || code == "web_suggestion_refused"
    {
        if let Some((_, detail)) = reason.split_once(':') {
            let steep = code.starts_with("steep_");
            let detail: String = detail
                .trim()
                .chars()
                .filter(|c| !c.is_control() || (steep && *c == '\n'))
                .take(if steep {
                    STEEP_MAX_CHARS
                } else {
                    DETAIL_MAX_CHARS
                })
                .collect();
            if !detail.is_empty() {
                return Some(format!("{code}: {detail}"));
            }
        }
    }
    Some(code.to_string())
}

/// `positions=<n,...> target=<unfiled|space|global>` from the start of a
/// `source_read_refused` detail, rebuilt from the parsed values, or `None`
/// when it is not exactly that shape.
fn source_read_detail(detail: &str) -> Option<String> {
    let head = detail.trim_start().split(';').next()?.trim();
    let (positions, target) = head.strip_prefix("positions=")?.split_once(" target=")?;
    let positions: Vec<usize> = positions
        .split(',')
        .map(|n| n.parse::<usize>().ok().filter(|n| *n > 0))
        .collect::<Option<_>>()?;
    if positions.is_empty() || positions.len() > 1000 {
        return None;
    }
    let target = match target {
        "unfiled" | "space" | "global" => target,
        _ => return None,
    };
    let positions: Vec<String> = positions.iter().map(usize::to_string).collect();
    Some(format!("positions={} target={target}", positions.join(",")))
}

/// Longest `code_basis_invalid`, steep, `citations_unsupported` or
/// `look_refused` explanation kept for the agent.
const DETAIL_MAX_CHARS: usize = 500;

/// A steep refusal lists the sentences of the page to put back or fix, one a
/// line: cut short, the agent can't.
const STEEP_MAX_CHARS: usize = 8000;

#[cfg(test)]
mod tests {
    #[test]
    fn a_published_daemon_with_build_metadata_still_gets_the_handshake() {
        let outdated = super::handshake_message("0.17.0", "0.16.0+gf240c141")
            .expect("an older daemon is reported even with build metadata");
        assert!(outdated.contains("wenlan restart"), "{outdated}");
        assert_eq!(super::handshake_message("0.17.0", "0.17.0+gf240c141"), None);
        let newer = super::handshake_message("0.17.0", "0.18.0+gf240c141")
            .expect("a newer daemon is reported even with build metadata");
        assert!(newer.contains("brew upgrade wenlan-mcp"), "{newer}");
    }

    use super::*;

    /// A tiny HTTP server that gives every request the same answer.
    fn answering(kind: &'static str, body: &'static str) -> String {
        answering_with("404 Not Found", kind, body)
    }

    fn answering_with(status: &'static str, kind: &'static str, body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0u8; 4096]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        address
    }

    #[tokio::test]
    async fn ux_cli_4_a_refusal_from_another_program_is_not_called_wenlans() {
        for (kind, body, reason) in [
            ("text/html", "<html>Not here</html>", Some(ANOTHER_PROGRAM)),
            ("text/plain", "404 page not found", Some(ANOTHER_PROGRAM)),
            (
                "application/json",
                r#"{"detail":"Not Found"}"#,
                Some(ANOTHER_PROGRAM),
            ),
            (
                "application/json",
                r#"{"error":"Route not found"}"#,
                Some(ANOTHER_PROGRAM),
            ),
            (
                "text/html",
                r#"{"status":"ok","db_initialized":true}"#,
                None,
            ),
        ] {
            let client = WenlanClient::new(answering(kind, body));
            let refused = client.get::<serde_json::Value>("/api/spaces").await;
            let Err(WenlanError::Api {
                status: 404,
                reason: said,
            }) = refused
            else {
                panic!("{refused:?}");
            };
            assert_eq!(said.as_deref(), reason, "{body}");
        }
    }

    #[tokio::test]
    async fn ux_cli_4_any_answer_from_another_program_is_called_that() {
        let url = answering_with("200 OK", "text/plain", "hello");
        let refused = WenlanClient::new(url)
            .get::<serde_json::Value>("/api/spaces")
            .await;
        assert!(
            matches!(&refused, Err(WenlanError::Api { reason: Some(said), .. }) if said == ANOTHER_PROGRAM),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn ux_cli_4_the_terminal_hears_why_another_computer_did_not_answer() {
        let direct = reqwest::Client::builder().no_proxy().build().unwrap();
        let error = direct.get("http://127.0.0.1:1").send().await.unwrap_err();
        for (address, in_terminal, bare) in [
            ("http://192.0.2.9:7878", true, false),
            ("http://192.0.2.9:7878", false, true),
            ("http://127.0.0.1:7878", true, true),
        ] {
            let client = WenlanClient::new(address.into()).with_in_terminal(in_terminal);
            let WenlanError::Unreachable(said) = client.unreachable(&error) else {
                unreachable!();
            };
            assert_eq!(said == address, bare, "{said}");
        }
    }

    /// A proxy that answers for everything is not a program on Wenlan's port.
    #[tokio::test]
    async fn ux_cli_4_a_proxys_page_is_not_called_another_program() {
        let wenlan = answering("text/html", r#"{"status":"ok","db_initialized":true}"#);
        let proxy = answering("text/html", "<html>Bad gateway</html>");
        let through = Client::builder()
            .proxy(reqwest::Proxy::http(&proxy).unwrap())
            .build()
            .unwrap();
        let client = WenlanClient::with_http_client(wenlan, through);
        let refused = client.get::<serde_json::Value>("/api/spaces").await;
        assert!(
            matches!(&refused, Err(WenlanError::Api { reason: None, .. })),
            "{refused:?}"
        );
    }

    #[test]
    fn a_source_read_refusal_keeps_only_positions_and_target() {
        let body =
            br#"{"error":"source_read_refused: positions=2,5 target=unfiled; source unavailable"}"#;
        assert_eq!(
            parse_api_error_reason(body).as_deref(),
            Some("source_read_refused: positions=2,5 target=unfiled")
        );
        for body in [
            &br#"{"error":"source_read_refused: PRIVATE_SENTINEL"}"#[..],
            br#"{"error":"source_read_refused: positions=2,x target=unfiled"}"#,
            br#"{"error":"source_read_refused: positions=0 target=space"}"#,
            br#"{"error":"source_read_refused: positions=1 target=PRIVATE"}"#,
        ] {
            assert_eq!(
                parse_api_error_reason(body).as_deref(),
                Some("source_read_refused")
            );
        }
    }

    #[test]
    fn refusals_given_as_a_sentence_become_codes() {
        for (body, code) in [
            (
                r#"{"error":"source_memory_ids must not be empty for a page that has sources; pass them"}"#,
                "page_sources_required",
            ),
            (
                r#"{"error":"page title already exists"}"#,
                "page_space_title_taken",
            ),
        ] {
            assert_eq!(
                parse_api_error_reason(body.as_bytes()).as_deref(),
                Some(code)
            );
        }
    }

    #[test]
    fn a_refused_save_reaches_the_agent_with_its_reason_in_fixed_words() {
        use wenlan_types::save_refusal::*;
        let bad_type = "nonsense".parse::<wenlan_types::MemoryType>().unwrap_err();
        for reason in [
            DUPLICATE.to_string(),
            TOO_SHORT.to_string(),
            KNOWLEDGE_TOO_BROAD.to_string(),
            SUPERSEDES_UNKNOWN.to_string(),
        ] {
            let body = serde_json::json!({ "error": reason }).to_string();
            assert_eq!(parse_api_error_reason(body.as_bytes()), Some(reason));
        }
        for (reason, says) in [
            (space_not_registered("nonsense"), "wenlan spaces add"),
            (link_saved_elsewhere(Some("nonsense")), "already saved"),
            (link_saved_elsewhere(None), "already saved"),
            (bad_type, "use one of: identity"),
        ] {
            let body = serde_json::json!({ "error": reason }).to_string();
            let told = parse_api_error_reason(body.as_bytes()).expect("the reason is told");
            assert!(told.contains(says) && !told.contains("nonsense"), "{told}");
            // The same opening with another ending is not one of these.
            let body = serde_json::json!({ "error": format!("{reason} and more") }).to_string();
            assert_eq!(parse_api_error_reason(body.as_bytes()), None);
        }
    }

    #[test]
    fn a_steep_refusal_reaches_the_agent_with_its_reason() {
        let changed = br#"{"error":"steep_changed: the page or its sources changed since you claimed it, so nothing was written; claim it again"}"#;
        let reason = parse_api_error_reason(changed).expect("steep reason survives");
        assert!(reason.starts_with("steep_changed: "), "{reason}");
        assert!(reason.contains("claim it again"), "{reason}");

        let citations = br#"{"error":"steep_citations: the rewrite was not saved: 1 citation(s) name a source number that is not in this claim (3 verified, 0 unverified, 1 stripped)"}"#;
        let reason = parse_api_error_reason(citations).expect("steep reason survives");
        assert!(reason.contains("1 stripped"), "{reason}");

        // The list of sentences to fix arrives whole, one a line.
        let line = format!("\n- {}", "word ".repeat(100).trim());
        let whole = format!("steep_invalid: 7 sentence(s) are gone:{}", line.repeat(7));
        let body = serde_json::json!({ "error": whole }).to_string();
        let reason = parse_api_error_reason(body.as_bytes());
        assert_eq!(reason.as_deref(), Some(whole.as_str()));

        // A steep code is no licence for an unprefixed message.
        assert_eq!(
            parse_api_error_reason(br#"{"error":"another steep thing: PRIVATE_SENTINEL"}"#),
            None
        );
    }

    #[test]
    fn api_error_reason_keeps_machine_code_without_private_detail() {
        for code in [
            "repair_background_writer_busy",
            "repair_write_fence_conflict",
            "repair_write_fence_expired",
            "repair_handoff_manifest_mismatch",
            "repair_verification_manifest_mismatch",
            "repair_non_target_state_changed",
            "repair_verification_state_changed",
            "repair_verification_reports_stale",
            "repair_verification_report_mismatch",
            "repair_verification_catalog_mismatch",
            "repair_target_stale",
            "repair_plan_entry_too_large",
            "repair_source_reports_stale",
            "page_revision_outdated",
            "page_revision_basis_refused",
            "page_revision_replaced",
        ] {
            let body = format!(r#"{{"error":"{code}","detail":"PRIVATE_SENTINEL"}}"#);
            let reason = parse_api_error_reason(body.as_bytes()).expect("typed reason survives");
            assert_eq!(reason, code);
            assert!(!reason.contains("PRIVATE_SENTINEL"));
        }

        let quality_gate = br#"{
            "status": "rejected",
            "reason": "duplicate",
            "detail": "PRIVATE_SENTINEL"
        }"#;
        assert_eq!(
            parse_api_error_reason(quality_gate).as_deref(),
            Some("duplicate")
        );
        assert_eq!(
            parse_api_error_reason(
                br#"{"error":"code_basis_invalid: cannot read src/a.rs: the file is larger than 8 MB (too_large)"}"#
            )
            .as_deref(),
            Some("code_basis_invalid: cannot read src/a.rs: the file is larger than 8 MB (too_large)"),
            "a refused code_basis entry keeps its own explanation"
        );
        assert_eq!(
            parse_api_error_reason(br#"{"error":"code_basis_invalid"}"#).as_deref(),
            Some("code_basis_invalid")
        );
        assert_eq!(
            parse_api_error_reason(
                br#"{"error":"citations_unsupported: 0 verified, 2 unverified, 0 stripped"}"#
            )
            .as_deref(),
            Some("citations_unsupported: 0 verified, 2 unverified, 0 stripped"),
            "a citations refusal keeps its counts"
        );
        assert_eq!(
            parse_api_error_reason(br#"{"error":"private_project_codename"}"#),
            None,
            "unknown machine-looking strings must not cross the MCP boundary"
        );
        assert_eq!(
            parse_api_error_reason(
                br#"{"error":"repair_verification_reports_stale: PRIVATE_SENTINEL"}"#
            )
            .as_deref(),
            Some("repair_verification_reports_stale"),
            "known reason prefixes survive without leaking daemon detail"
        );
    }

    #[test]
    fn test_discover_url_prefers_cli_flag() {
        let url = discover_origin_url(Some("http://localhost:9999".into()));
        assert_eq!(url, "http://localhost:9999");
    }

    #[test]
    fn test_discover_url_falls_back_to_http() {
        // With no CLI flag and no socket, should fall back to default HTTP
        let url = discover_origin_url(None);
        assert_eq!(url, "http://127.0.0.1:7878");
    }

    #[test]
    fn space_header_attached_when_locked() {
        // Share ENV_LOCK with lock_state::tests to prevent env var races.
        let _guard = crate::lock_state::ENV_LOCK.blocking_lock();
        std::env::set_var("WENLAN_SPACE", "career");
        std::env::set_var("WENLAN_SPACE_ID", "id-1");
        crate::lock_state::init_from_env();

        let client = Client::new();
        let builder = WenlanClient::new("http://127.0.0.1:7878".into())
            .attach_common_headers(client.get("http://127.0.0.1:7878/api/health"));
        let req = builder.build().unwrap();
        let header = req.headers().get(SPACE_HEADER).unwrap();
        assert_eq!(header.to_str().unwrap(), "career");
        assert_eq!(req.headers().get(SPACE_ID_HEADER).unwrap(), "id-1");

        // Clean up.
        std::env::remove_var("WENLAN_SPACE_ID");
        std::env::remove_var("WENLAN_SPACE");
        crate::lock_state::init_from_env();
    }

    #[test]
    fn space_header_absent_when_unlocked() {
        // Share ENV_LOCK with lock_state::tests to prevent env var races.
        let _guard = crate::lock_state::ENV_LOCK.blocking_lock();
        std::env::remove_var("WENLAN_SPACE");
        crate::lock_state::init_from_env();

        let client = Client::new();
        let builder = WenlanClient::new("http://127.0.0.1:7878".into())
            .attach_common_headers(client.get("http://127.0.0.1:7878/api/health"));
        let req = builder.build().unwrap();
        assert!(req.headers().get(SPACE_HEADER).is_none());
    }
}

#[cfg(test)]
mod open_item_tests {
    use super::*;
    use wenlan_core::browser_open::{browser_url, OpenTarget};

    #[test]
    fn ux_chat_22_open_item_addresses_match_core() {
        let client = WenlanClient::new("http://127.0.0.1:7878".into());
        for item in [
            OpenItem::Page("page_1"),
            OpenItem::Memory("m-1"),
            OpenItem::Skill("write notes"),
            OpenItem::Rule("shared-h:你好, it's me"),
            OpenItem::RuleChange("ab12"),
            OpenItem::Skills,
            OpenItem::Review,
        ] {
            let target = item.target().unwrap();
            let parsed: OpenTarget = target.parse().unwrap();
            assert_eq!(
                client.web_address(&item).unwrap(),
                browser_url("http://127.0.0.1:7878", Some(&parsed))
            );
        }
        let remote = WenlanClient::new("https://example.com".into());
        assert_eq!(
            remote
                .open_parts(&OpenItem::Rule("shared-h:你好, it's me"))
                .1
                .unwrap(),
            "Open on the computer running Wenlan: https://example.com/#/rule/shared-h%3A%E4%BD%A0%E5%A5%BD%2C%20it%27s%20me"
        );
        // `wenlan rules review` refuses a Wenlan on another computer.
        assert_eq!(
            remote.answer_rule_line().unwrap(),
            "Answer it on Wenlan's Rules page"
        );
        assert!(client
            .answer_rule_line()
            .unwrap()
            .ends_with("or run: wenlan rules review"));
        assert!(client.web_address(&OpenItem::Page("../bad")).is_none());
        // Over the web the person may be on a phone: name the computer, link nothing.
        assert_eq!(
            client
                .clone()
                .with_over_web(true)
                .open_parts(&OpenItem::Skills),
            (
                None,
                Some("Open on the computer running Wenlan: http://127.0.0.1:7878/#/skills".into())
            )
        );
        let team = client.with_agent_identity(
            AgentIdentity::new("codex".into(), true).for_team_member("member".into()),
        );
        assert!(team.open_parts(&OpenItem::Skills) == (None, None));
    }
}
