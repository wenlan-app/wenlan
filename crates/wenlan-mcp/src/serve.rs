use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::http::{HeaderName, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use rmcp::model::{ClientJsonRpcMessage, ClientRequest};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager,
    session::{SessionState, SessionStore, SessionStoreError},
    StreamableHttpServerConfig, StreamableHttpService,
};
use tower_http::cors::CorsLayer;

use crate::auth;
use crate::client::{AgentIdentity, WenlanClient};
use crate::lock_state;
use crate::tools::{ToolProfile, TransportMode, WenlanMcpServer};

pub const QUERY_ONLY_AUTH_ERROR: &str =
    "Query-only tool profile requires bearer token authentication; --no-auth is not allowed.";

pub const QUERY_ONLY_SPACE_ERROR: &str =
    "Query-only tool profile requires a strict WENLAN_SPACE pin or --whole-library; WENLAN_DEFAULT_SPACE alone does not satisfy it.";

/// Reserved scope value for a connector that searches the whole library:
/// every Space plus everything not in a Space. Core refuses it as a Space name.
pub const WHOLE_LIBRARY_SPACE: &str = "*";

pub const WEB_WRITE_AUTH_ERROR: &str =
    "Web-write tool profile requires bearer token authentication; --no-auth is not allowed.";

pub const WEB_WRITE_SPACE_ERROR: &str =
    "Web-write tool profile requires a strict WENLAN_SPACE pin or --whole-library; WENLAN_DEFAULT_SPACE alone does not satisfy it.";

pub const WHOLE_LIBRARY_PROFILE_ERROR: &str =
    "--whole-library is only valid with --tool-profile query-only or web-write.";

pub const WHOLE_LIBRARY_PIN_CONFLICT_ERROR: &str =
    "--whole-library cannot be combined with a WENLAN_SPACE pin; choose one scope.";

pub const RESERVED_SPACE_PIN_ERROR: &str =
    "WENLAN_SPACE cannot be the reserved whole-library value \"*\"; use --whole-library instead.";

#[derive(Debug, Clone)]
pub struct ServeConfig {
    pub port: u16,
    pub host: String,
    pub origin_url: String,
    pub token: Option<String>,
    pub agent_name: String,
    /// Whether `agent_name` came from explicit configuration. Only an
    /// implicit transport default may yield to MCP `clientInfo.name`.
    pub agent_name_explicit: bool,
    pub user_id: Option<String>,
    pub allowed_origins: Vec<String>,
    /// Query-only: search the whole library instead of one pinned Space.
    pub whole_library: bool,
}

/// The profiles served to a web AI app through the relay: bearer-authenticated
/// and pinned to exactly one scope (a Space or the whole library).
pub fn is_connector_profile(tool_profile: ToolProfile) -> bool {
    matches!(tool_profile, ToolProfile::QueryOnly | ToolProfile::WebWrite)
}

/// The startup auth refusal for a connector profile.
pub fn connector_auth_error(tool_profile: ToolProfile) -> &'static str {
    match tool_profile {
        ToolProfile::WebWrite => WEB_WRITE_AUTH_ERROR,
        _ => QUERY_ONLY_AUTH_ERROR,
    }
}

/// Resolve the scope a connector reports in `/connector-info`: the strict Space
/// pin, or [`WHOLE_LIBRARY_SPACE`]. Exactly one must be chosen, and a pin can
/// never spell the reserved value, so a one-Space connector is never widened
/// into the whole library. Query-only and web-write share these rules.
pub fn connector_scope(
    tool_profile: ToolProfile,
    locked: Option<String>,
    whole_library: bool,
) -> anyhow::Result<String> {
    match (locked, whole_library) {
        (Some(_), true) => anyhow::bail!(WHOLE_LIBRARY_PIN_CONFLICT_ERROR),
        (Some(space), false) if space == WHOLE_LIBRARY_SPACE => {
            anyhow::bail!(RESERVED_SPACE_PIN_ERROR)
        }
        (Some(space), false) => Ok(space),
        (None, true) => Ok(WHOLE_LIBRARY_SPACE.to_string()),
        (None, false) if tool_profile == ToolProfile::WebWrite => {
            anyhow::bail!(WEB_WRITE_SPACE_ERROR)
        }
        (None, false) => anyhow::bail!(QUERY_ONLY_SPACE_ERROR),
    }
}

/// Resolve the scope a query-only connector reports in `/connector-info`.
pub fn query_only_scope(locked: Option<String>, whole_library: bool) -> anyhow::Result<String> {
    connector_scope(ToolProfile::QueryOnly, locked, whole_library)
}

async fn health() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "status": "ok",
        "server": "wenlan-mcp",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

pub async fn run_serve(config: ServeConfig) -> anyhow::Result<()> {
    run_serve_with_profile(config, ToolProfile::Standard).await
}

pub async fn run_serve_with_profile(
    config: ServeConfig,
    tool_profile: ToolProfile,
) -> anyhow::Result<()> {
    run_serve_with_profile_and_parent_shutdown(config, tool_profile, None).await
}

pub async fn run_serve_with_profile_and_parent_shutdown(
    config: ServeConfig,
    tool_profile: ToolProfile,
    parent_shutdown: Option<oneshot::Receiver<()>>,
) -> anyhow::Result<()> {
    if is_connector_profile(tool_profile)
        && config
            .token
            .as_deref()
            .is_none_or(|token| token.trim().is_empty())
    {
        anyhow::bail!(connector_auth_error(tool_profile));
    }
    if config.whole_library && !is_connector_profile(tool_profile) {
        anyhow::bail!(WHOLE_LIBRARY_PROFILE_ERROR);
    }
    // A Space pin scopes retrieval to one Space; it is a data-scoping control,
    // not authentication or per-caller tenant isolation.
    let connector_space = if is_connector_profile(tool_profile) {
        Some(connector_scope(
            tool_profile,
            lock_state::locked_space(),
            config.whole_library,
        )?)
    } else {
        None
    };
    if config.whole_library {
        lock_state::clear_default_space();
    }

    let origin_url = config.origin_url.clone();
    let agent_name = config.agent_name.clone();
    let agent_name_explicit = config.agent_name_explicit;
    let user_id = config.user_id.clone();
    let token = config.token.clone();
    let allowed_origins = config.allowed_origins.clone();

    // Keep the SDK's loopback Host allowlist for unauthenticated servers:
    // loopback binding and CORS do not stop same-origin DNS rebinding.
    // Authenticated tunnels forward a public hostname in Host, so only that
    // mode disables Host filtering; the outer bearer gate still protects it.
    let mut mcp_config = StreamableHttpServerConfig::default();
    mcp_config.session_store = Some(Arc::new(IdleSessionResume::default()));
    if token.is_some() {
        mcp_config = mcp_config.disable_allowed_hosts();
    }
    if is_connector_profile(tool_profile) {
        // Let the SDK frame heartbeats between complete SSE events. Frequent
        // writes also expose a disconnected HTTP reader to the relay runtime.
        mcp_config = mcp_config.with_sse_keep_alive(Some(std::time::Duration::from_secs(1)));
    }

    let mcp_service = StreamableHttpService::new(
        move || {
            let identity = AgentIdentity::new(agent_name.clone(), agent_name_explicit);
            Ok(WenlanMcpServer::new_with_identity(
                WenlanClient::new(origin_url.clone()),
                TransportMode::Http,
                identity,
                user_id.clone(),
            )
            .with_tool_profile(tool_profile))
        },
        Arc::new(session_manager()),
        mcp_config,
    );

    let cors = build_cors_layer(&config.allowed_origins);

    let mut router = Router::new()
        .nest_service("/mcp", mcp_service)
        .route("/health", get(health));

    if let Some(space) = connector_space {
        let profile_name = tool_profile.wire_name();
        // An older daemon would answer a directory connection in full.
        let surfaces: &[&str] =
            if std::env::var_os(wenlan_types::sessions::DIRECTORY_SURFACE_ENV).is_some() {
                crate::tools::muse_surface::CAPABILITIES
            } else {
                &[]
            };
        // Enrollment reads this only through the same bearer gate as MCP.
        // Never put the Space pin in the public health response.
        router = router.route(
            "/connector-info",
            get(move || {
                let space = space.clone();
                async move {
                    (
                        [(http::header::CACHE_CONTROL, "no-store")],
                        axum::Json(serde_json::json!({
                            "contract_version": 1,
                            "server": "wenlan-mcp",
                            "tool_profile": profile_name,
                            "space": space,
                            "authentication": "bearer",
                            // Additive, for the relay's version gate: which
                            // build this is, and which narrower surfaces it
                            // can hold. A daemon from before this field
                            // reports neither, which is how the relay knows
                            // it would list its whole profile to Muse and
                            // refuses the connection with an upgrade prompt
                            // instead. Older relays ignore both fields.
                            "version": env!("CARGO_PKG_VERSION"),
                            "surfaces": surfaces,
                        })),
                    )
                }
            }),
        );
    }
    // Pre-allocation initialization guard for every HTTP tool profile.
    // Auth remains outermost (applied later); health/GET/existing-session bypass inside.
    router = router.layer(middleware::from_fn(validate_initialization));
    router = router.layer(cors);

    if let Some(ref expected_token) = token {
        let token_for_middleware = expected_token.clone();
        let origins_for_middleware = allowed_origins.clone();
        router = router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let token = token_for_middleware.clone();
            let origins = origins_for_middleware.clone();
            async move { auth_and_origin_middleware(req, next, &token, &origins).await }
        }));
    }

    let addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("wenlan-mcp HTTP server listening on {}", addr);

    if token.is_some() {
        tracing::info!("Bearer token authentication enabled");
    } else {
        tracing::warn!("Running without authentication — only safe on loopback");
    }

    let shutdown = async {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            let ctrl_c = tokio::signal::ctrl_c();
            let mut sigterm =
                signal(SignalKind::terminate()).expect("failed to register SIGTERM handler");
            if let Some(parent_shutdown) = parent_shutdown {
                tokio::select! {
                    _ = ctrl_c => {},
                    _ = sigterm.recv() => {},
                    _ = parent_shutdown => {},
                }
            } else {
                tokio::select! {
                    _ = ctrl_c => {},
                    _ = sigterm.recv() => {},
                }
            }
        }
        #[cfg(not(unix))]
        {
            if let Some(parent_shutdown) = parent_shutdown {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {},
                    _ = parent_shutdown => {},
                }
            } else {
                tokio::signal::ctrl_c().await.ok();
            }
        }
        tracing::info!("Shutting down wenlan-mcp HTTP server");
    };

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await?;

    Ok(())
}

/// The MCP service a team server serves one member's AI tools in one
/// Space: `web-write` for a member who may write, `query-only` for one who
/// may only read, pinned to that Space for this connection only, and writing
/// as `<tool>@team.<member>` so the server files the edits under them. The
/// caller authenticates the member's Space grant before every request and
/// supplies the daemon client with its internal team forwarding credential.
pub fn team_member_service(
    daemon_client: WenlanClient,
    member_id: String,
    space: String,
    tool_profile: ToolProfile,
) -> StreamableHttpService<WenlanMcpServer, LocalSessionManager> {
    let mut config = StreamableHttpServerConfig::default()
        .disable_allowed_hosts()
        .with_sse_keep_alive(Some(Duration::from_secs(15)));
    config.session_store = Some(Arc::new(IdleSessionResume::default()));
    StreamableHttpService::new(
        move || {
            let identity =
                AgentIdentity::new("remote-mcp".into(), false).for_team_member(member_id.clone());
            Ok(WenlanMcpServer::new_with_identity(
                daemon_client.clone(),
                TransportMode::Http,
                identity,
                None,
            )
            .with_tool_profile(tool_profile)
            .with_space_pin(space.clone()))
        },
        Arc::new(session_manager()),
        config,
    )
}

/// Existing Rules channels for a connection pinned to a migrated Space.
pub struct MigratedSpaceRules {
    pub daemon_client: WenlanClient,
    pub space: String,
    pub profile: ToolProfile,
}

/// The hosted library's MCP service. Library reads are supplied by the
/// authenticated host. A migrated Space can also keep its pinned Rules tools.
pub fn team_library_service(
    member_id: String,
    pinned: bool,
    lookup: crate::tools::team_library::Lookup,
    rules: Option<MigratedSpaceRules>,
) -> StreamableHttpService<WenlanMcpServer, LocalSessionManager> {
    let mut config = StreamableHttpServerConfig::default()
        .disable_allowed_hosts()
        .with_sse_keep_alive(Some(Duration::from_secs(15)));
    config.session_store = Some(Arc::new(IdleSessionResume::default()));
    StreamableHttpService::new(
        move || {
            let identity =
                AgentIdentity::new("remote-mcp".into(), false).for_team_member(member_id.clone());
            let client = rules.as_ref().map_or_else(
                || WenlanClient::new("http://127.0.0.1:9".into()),
                |rules| rules.daemon_client.clone(),
            );
            let mut server =
                WenlanMcpServer::new_with_identity(client, TransportMode::Http, identity, None)
                    .with_team_library(pinned, lookup.clone());
            if let Some(rules) = &rules {
                server = server
                    .with_tool_profile(rules.profile)
                    .with_space_pin(rules.space.clone());
            }
            Ok(server)
        },
        Arc::new(session_manager()),
        config,
    )
}

/// How long a connection may go without a message before the SDK drops it.
/// The SDK's own five minutes also ends a connection while one slow call is
/// still running (the timer only restarts on a new message), so a save that
/// took longer than that failed at the five-minute mark. A connection dropped
/// for being idle is picked back up by `IdleSessionResume`.
pub(crate) const SESSION_IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);

pub(crate) fn session_manager() -> LocalSessionManager {
    let mut manager = LocalSessionManager::default();
    manager.session_config.keep_alive = Some(SESSION_IDLE_LIMIT);
    manager
}

/// Most recent connections whose opening handshake is kept for picking back up.
const RESUMABLE_SESSIONS: usize = 512;

/// Keeps each connection's opening handshake so a connection that sat idle
/// past the SDK's five-minute cleanup is picked back up on its next call,
/// instead of answering "session not found". ChatGPT does not open a new
/// connection on that answer, so a chat that paused for five minutes could no
/// longer save or search. Held in memory only, for the newest
/// `RESUMABLE_SESSIONS` connections; the bearer gate in front still decides
/// who may call at all.
#[derive(Default)]
pub(crate) struct IdleSessionResume {
    sessions: tokio::sync::Mutex<(
        std::collections::HashMap<String, SessionState>,
        std::collections::VecDeque<String>,
    )>,
}

#[async_trait::async_trait]
impl SessionStore for IdleSessionResume {
    async fn load(&self, session_id: &str) -> Result<Option<SessionState>, SessionStoreError> {
        Ok(self.sessions.lock().await.0.get(session_id).cloned())
    }

    async fn store(&self, session_id: &str, state: &SessionState) -> Result<(), SessionStoreError> {
        let mut guard = self.sessions.lock().await;
        let (states, order) = &mut *guard;
        if states
            .insert(session_id.to_owned(), state.clone())
            .is_none()
        {
            order.push_back(session_id.to_owned());
        }
        while order.len() > RESUMABLE_SESSIONS {
            if let Some(oldest) = order.pop_front() {
                states.remove(&oldest);
            }
        }
        Ok(())
    }

    async fn delete(&self, session_id: &str) -> Result<(), SessionStoreError> {
        let mut guard = self.sessions.lock().await;
        let (states, order) = &mut *guard;
        if states.remove(session_id).is_some() {
            order.retain(|id| id != session_id);
        }
        Ok(())
    }
}

/// The first-message guard every HTTP profile runs, for a caller that
/// serves MCP from its own router (a team server).
pub async fn guard_initialization(req: Request, next: Next) -> axum::response::Response {
    validate_initialization(req, next).await
}

// Reject invalid first messages before SDK session allocation on every HTTP
// tool profile. The SDK also cleans up failed initialization, while this guard
// retains Wenlan's bounded body size, read timeout, and initialization contract.
async fn validate_initialization(req: Request, next: Next) -> axum::response::Response {
    let is_mcp = req.uri().path() == "/mcp" || req.uri().path().starts_with("/mcp/");
    let has_session = req
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .is_some();
    if !is_mcp || req.method() != Method::POST || has_session {
        return next.run(req).await;
    }
    let (parts, body) = req.into_parts();
    let bytes = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 64 * 1024)).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                "MCP initialization too large",
            )
                .into_response()
        }
        Err(_) => {
            return (StatusCode::REQUEST_TIMEOUT, "MCP initialization timed out").into_response()
        }
    };
    let valid = match serde_json::from_slice::<ClientJsonRpcMessage>(&bytes) {
        Ok(ClientJsonRpcMessage::Request(rpc)) => {
            matches!(rpc.request, ClientRequest::InitializeRequest(_))
        }
        _ => false,
    };
    if !valid {
        return (StatusCode::BAD_REQUEST, "Initialize request required").into_response();
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}

#[cfg(test)]
mod tests;

fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let cors = CorsLayer::new()
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers([
            http::header::AUTHORIZATION,
            http::header::CONTENT_TYPE,
            http::header::ACCEPT,
            HeaderName::from_static("mcp-session-id"),
            HeaderName::from_static("mcp-protocol-version"),
        ]);

    if allowed_origins.iter().any(|o| o == "*") {
        cors.allow_origin(tower_http::cors::Any)
    } else {
        let origins: Vec<http::HeaderValue> = allowed_origins
            .iter()
            .filter_map(|o| o.parse().ok())
            .collect();
        cors.allow_origin(origins)
    }
}

/// Auth middleware: bearer token first (401), then Origin header (403).
async fn auth_and_origin_middleware(
    req: Request,
    next: Next,
    expected_token: &str,
    allowed_origins: &[String],
) -> axum::response::Response {
    let is_preflight = req.method() == Method::OPTIONS;
    let is_health = req.uri().path() == "/health";
    if is_preflight || is_health {
        return next.run(req).await;
    }

    // 1. Validate bearer token FIRST
    let auth_header = req.headers().get(http::header::AUTHORIZATION);
    match auth_header {
        Some(value) => {
            let value_str = value.to_str().unwrap_or("");
            match value_str.strip_prefix("Bearer ") {
                Some(provided) if auth::verify_token(provided, expected_token) => {}
                _ => return (StatusCode::UNAUTHORIZED, "Invalid bearer token").into_response(),
            }
        }
        None => return (StatusCode::UNAUTHORIZED, "Authorization header required").into_response(),
    }

    // 2. Validate Origin header AFTER auth
    if let Some(origin) = req.headers().get(http::header::ORIGIN) {
        if let Ok(origin_str) = origin.to_str() {
            if !auth::is_origin_allowed(origin_str, allowed_origins) {
                return (StatusCode::FORBIDDEN, "Origin not allowed").into_response();
            }
        }
    }

    next.run(req).await
}
