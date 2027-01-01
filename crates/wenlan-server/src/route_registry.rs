use axum::extract::Request;
use axum::handler::Handler;
use axum::response::IntoResponse;
use axum::routing::MethodRouter;
use axum::routing::Route;
use axum::Router;
use std::any::type_name;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use tower::{Layer, Service};
use wenlan_core::lint::serving::routes::{self, Method};
use wenlan_core::truth_manifest::{self, Builder, ReaderMethod};

#[path = "route_registry/app.rs"]
mod app;
#[path = "route_registry/handler_manifest.rs"]
mod handler_manifest;

/// Every request that changes something, as it is registered.
#[cfg(test)]
pub(crate) fn changes() -> BTreeSet<(&'static str, &'static str)> {
    handler_manifest::bindings()
        .into_iter()
        .filter_map(|row| {
            let method = match row.method {
                ReaderMethod::Get => return None,
                ReaderMethod::Post => "post",
                ReaderMethod::Put => "put",
                ReaderMethod::Delete => "delete",
                ReaderMethod::Patch => "patch",
            };
            Some((method, row.path))
        })
        .collect()
}
pub use app::AppRouter;

pub(crate) struct TrackedRouter<S = ()> {
    inner: Router<S>,
    reads: BTreeMap<(Method, &'static str), usize>,
    /// Which router instance this is. Truth classification is keyed on
    /// `(builder, method, path)` -- `/api/health` registers once per builder,
    /// and two call sites land in both -- so the builder cannot be inferred.
    builder: Builder,
    /// Every `(method, path)` registered here, for the M5 truth-manifest drift
    /// assert. Separate from `reads`, which tracks only the scope-sensitive
    /// subset: a route can be scope-insensitive and still serve page prose, so
    /// deriving truth coverage from `reads` would leave the opt-out lists
    /// unclassified. Truth classification is total over the router.
    truth: BTreeSet<(ReaderMethod, &'static str)>,
    /// Exact route-to-handler bindings. This is deliberately independent of
    /// the truth and scope manifests: those classify response behavior, while
    /// this catches a valid route being wired to the wrong function.
    handlers: BTreeMap<(ReaderMethod, &'static str, &'static str), usize>,
    forwarded: BTreeSet<(&'static str, &'static str)>,
    check_handlers: bool,
}

pub(crate) struct TrackedMethodRouter<S = ()> {
    inner: MethodRouter<S>,
    handlers: Vec<RegisteredHandler>,
}

pub(crate) struct FinalizedRouter<S = ()> {
    inner: Router<S>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegisteredMethod {
    Get,
    Post,
    Put,
    Delete,
    Patch,
}

impl RegisteredMethod {
    const fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Patch => "PATCH",
        }
    }

    const fn sensitive(self) -> Option<Method> {
        match self {
            Self::Get => Some(Method::Get),
            Self::Post => Some(Method::Post),
            Self::Put | Self::Delete | Self::Patch => None,
        }
    }

    /// Total, unlike `sensitive()`. Scope sensitivity is a read-path concern so
    /// it drops the mutating methods; truth classification may not, because a
    /// `PUT` that echoes a page title back is page-bearing all the same.
    const fn truth(self) -> ReaderMethod {
        match self {
            Self::Get => ReaderMethod::Get,
            Self::Post => ReaderMethod::Post,
            Self::Put => ReaderMethod::Put,
            Self::Delete => ReaderMethod::Delete,
            Self::Patch => ReaderMethod::Patch,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RegisteredHandler {
    method: RegisteredMethod,
    handler: &'static str,
    forwarded: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct HandlerBinding {
    builder: Builder,
    method: ReaderMethod,
    path: &'static str,
    handler: &'static str,
}

macro_rules! top_level_method {
    ($name:ident, $method:ident) => {
        pub(crate) fn $name<H, T, S>(handler: H) -> TrackedMethodRouter<S>
        where
            H: Handler<T, S>,
            T: 'static,
            S: Clone + Send + Sync + 'static,
        {
            let handler_name = type_name::<H>();
            TrackedMethodRouter {
                inner: axum::routing::$name(handler),
                handlers: vec![RegisteredHandler {
                    method: RegisteredMethod::$method,
                    handler: handler_name,
                    forwarded: false,
                }],
            }
        }
    };
}

top_level_method!(get, Get);
top_level_method!(post, Post);
top_level_method!(put, Put);
top_level_method!(delete, Delete);
top_level_method!(patch, Patch);

macro_rules! forwarded_route {
    ($name:ident, $method:ident, $axum:ident) => {
        pub(crate) fn $name<H, T, S>(handler: H) -> TrackedMethodRouter<S>
        where
            crate::member_view::Forwarded<H>: Handler<T, S>,
            T: 'static,
            S: Clone + Send + Sync + 'static,
        {
            TrackedMethodRouter {
                inner: axum::routing::$axum(crate::member_view::Forwarded(handler)),
                handlers: vec![RegisteredHandler {
                    method: RegisteredMethod::$method,
                    handler: type_name::<H>(),
                    forwarded: true,
                }],
            }
        }
    };
}

forwarded_route!(member_get, Get, get);
forwarded_route!(member_post, Post, post);
forwarded_route!(member_put, Put, put);

macro_rules! add_forwarded_route {
    ($name:ident, $method:ident, $axum:ident) => {
        pub(crate) fn $name<H, T>(mut self, handler: H) -> Self
        where
            crate::member_view::Forwarded<H>: Handler<T, S>,
            T: 'static,
        {
            self.inner = self.inner.$axum(crate::member_view::Forwarded(handler));
            self.handlers.push(RegisteredHandler {
                method: RegisteredMethod::$method,
                handler: type_name::<H>(),
                forwarded: true,
            });
            self
        }
    };
}

impl<S> TrackedMethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    add_forwarded_route!(member_post, Post, post);
    add_forwarded_route!(member_put, Put, put);
    add_forwarded_route!(member_delete, Delete, delete);

    pub(crate) fn post<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let handler_name = type_name::<H>();
        self.inner = self.inner.post(handler);
        self.handlers.push(RegisteredHandler {
            method: RegisteredMethod::Post,
            handler: handler_name,
            forwarded: false,
        });
        self
    }

    pub(crate) fn put<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let handler_name = type_name::<H>();
        self.inner = self.inner.put(handler);
        self.handlers.push(RegisteredHandler {
            method: RegisteredMethod::Put,
            handler: handler_name,
            forwarded: false,
        });
        self
    }

    pub(crate) fn delete<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let handler_name = type_name::<H>();
        self.inner = self.inner.delete(handler);
        self.handlers.push(RegisteredHandler {
            method: RegisteredMethod::Delete,
            handler: handler_name,
            forwarded: false,
        });
        self
    }

    pub(crate) fn patch<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let handler_name = type_name::<H>();
        self.inner = self.inner.patch(handler);
        self.handlers.push(RegisteredHandler {
            method: RegisteredMethod::Patch,
            handler: handler_name,
            forwarded: false,
        });
        self
    }
}

impl<S> TrackedRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    pub(crate) fn new(builder: Builder) -> Self {
        Self {
            inner: Router::new(),
            reads: BTreeMap::new(),
            builder,
            truth: BTreeSet::new(),
            handlers: BTreeMap::new(),
            forwarded: BTreeSet::new(),
            check_handlers: true,
        }
    }

    #[cfg(test)]
    fn new_unbound_for_test(builder: Builder) -> Self {
        Self {
            check_handlers: false,
            ..Self::new(builder)
        }
    }

    pub(crate) fn route(mut self, path: &'static str, route: TrackedMethodRouter<S>) -> Self {
        let rows = route
            .handlers
            .iter()
            .filter_map(|registered| {
                registered
                    .method
                    .sensitive()
                    .and_then(|method| routes::route(method, path))
            })
            .collect::<Vec<_>>();
        assert!(
            rows.len() == route.handlers.len()
                || NON_SENSITIVE_PATHS.contains(&path)
                || route.handlers.iter().all(|registered| {
                    NON_SENSITIVE_MIXED_ROUTES.contains(&(registered.method, path))
                        || registered
                            .method
                            .sensitive()
                            .is_some_and(|method| routes::route(method, path).is_some())
                }),
            "unclassified router path: {path}"
        );
        for row in rows {
            *self.reads.entry((row.method, row.path)).or_default() += 1;
        }

        // Truth classification is TOTAL over the router, so this runs for every
        // method at every path -- including the ones the scope-sensitivity
        // check opts out of above. A route can be scope-insensitive and still
        // serve page prose (`/api/steep`, `/api/distill`, every `/api/repairs/*`
        // are all in `NON_SENSITIVE_PATHS` and all page-bearing), so deriving
        // truth coverage from that opt-out list would leave the page-bearing
        // half of it silently unclassified.
        for registered in &route.handlers {
            let method = registered.method.truth();
            assert!(
                truth_manifest::http_reader(self.builder, method, path).is_some(),
                "unclassified reader path: {method:?} {path} in {:?}. Add a row to \
                 wenlan_core::truth_manifest and regenerate \
                 crates/wenlan-core/contracts/m5-reader-manifest-inventory.md with \
                 scripts/m5-reader-sweep.py --update-inventory; a new route is \
                 page_bearing until its response type says otherwise.",
                self.builder
            );
            self.truth.insert((method, path));
            if registered.forwarded {
                self.forwarded.insert((registered.method.name(), path));
            }
            *self
                .handlers
                .entry((method, path, registered.handler))
                .or_default() += 1;
        }

        self.inner = self.inner.route(path, route.inner);
        self
    }

    /// Registered-versus-classified set equality for the truth manifest.
    ///
    /// Both directions matter. A route with no row is caught in `route()` at
    /// registration; this catches the other half -- a row for a route that is
    /// no longer registered, which would otherwise sit in the table looking
    /// like coverage of something that does not exist.
    fn assert_truth_coverage(&self) {
        let expected: BTreeSet<(ReaderMethod, &'static str)> = truth_manifest::runtime_entries()
            .filter(|(builder, _, _)| *builder == self.builder)
            .map(|(_, method, path)| (method, path))
            .collect();
        assert_eq!(
            self.truth, expected,
            "truth manifest registration drift in {:?}",
            self.builder
        );
    }

    fn assert_handler_coverage_against(&self, expected: impl IntoIterator<Item = HandlerBinding>) {
        let mut seen = BTreeSet::new();
        let mut expected_counts = BTreeMap::new();
        for row in expected {
            assert!(seen.insert(row), "duplicate handler manifest row: {row:?}");
            if row.builder == self.builder {
                *expected_counts
                    .entry((row.method, row.path, row.handler))
                    .or_default() += 1;
            }
        }
        assert_eq!(
            self.handlers, expected_counts,
            "route handler binding drift in {:?}",
            self.builder
        );
    }

    fn assert_handler_coverage(&self) {
        if self.check_handlers {
            self.assert_handler_coverage_against(handler_manifest::bindings());
        }
    }

    pub(crate) fn finish(self) -> FinalizedRouter<S> {
        let expected = routes::sensitive_read_routes()
            .map(|row| ((row.method, row.path), 1usize))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(self.reads, expected, "sensitive route registration drift");
        self.assert_truth_coverage();
        self.assert_handler_coverage();
        if self.check_handlers && self.builder == Builder::Main {
            assert_eq!(
                self.forwarded,
                crate::team_actor::member_routes().collect(),
                "member routes must use the typed member registration",
            );
        }
        FinalizedRouter { inner: self.inner }
    }

    pub(crate) fn finish_restricted(self) -> FinalizedRouter<S> {
        let expected = routes::sensitive_read_routes()
            .map(|row| ((row.method, row.path), 1usize))
            .collect::<BTreeMap<_, _>>();
        assert!(
            self.reads
                .iter()
                .all(|(route, count)| expected.get(route) == Some(count)),
            "restricted router registered an unknown or duplicate sensitive read route"
        );
        // Truth coverage is exact even here. `finish_restricted` is loose about
        // *sensitive* routes because the repair router deliberately serves a
        // subset of them, but the manifest enumerates the repair builder's six
        // entries exactly, so there is no reason to accept less.
        self.assert_truth_coverage();
        self.assert_handler_coverage();
        FinalizedRouter { inner: self.inner }
    }
}

impl<S> FinalizedRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    pub(crate) fn fallback<H, T>(self, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        Self {
            inner: self.inner.fallback(handler),
        }
    }

    pub(crate) fn layer<L>(self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        Self {
            inner: self.inner.layer(layer),
        }
    }

    /// Like [`Self::layer`], but only for requests that matched a route.
    ///
    /// The M5 truth guard needs this rather than `layer`: it looks the route up
    /// in the manifest by `MatchedPath`, which only exists once routing has
    /// happened, and a request that matched nothing has no marker shape to
    /// enforce -- it is a 404 either way.
    pub(crate) fn route_layer<L>(self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        Self {
            inner: self.inner.route_layer(layer),
        }
    }

    pub(crate) fn with_state(self, state: S) -> AppRouter {
        AppRouter::new(self.inner.with_state(state))
    }
}

#[rustfmt::skip]
const NON_SENSITIVE_PATHS: &[&str] = &[
    "/api/repairs/runtime", "/api/repairs/runtime/resume",
    "/api/repairs/status", "/api/repairs/cancel",
    "/api/repairs/prepare-operation", "/api/repairs/prepare-operation/status", "/api/repairs/prepare-operation/cancel",
    "/api/health", "/api/status", "/api/lint", "/api/repairs/plan", "/api/repairs/plan-current", "/api/repairs/plan/entries", "/api/repairs/prepare", "/api/repairs/prepare-current", "/api/repairs/recovery/{review_id}", "/api/repairs/apply", "/api/repairs/verify", "/api/llm/test", "/api/shutdown", "/api/telemetry", "/api/themes", "/api/themes/active", "/api/themes/check", "/api/themes/{id}",
    "/api/ambient/status", "/api/ambient/sweep",
    // Skill refresh and person decisions return counts or receipts only. The
    // rules and suggestion readers stay in the read catalog.
    "/api/skills/refresh", "/api/skills/spaces/{id}/accept", "/api/skills/spaces/{id}/decline", "/api/skills/spaces/{id}/undo",
    // Other people's skills: skills.sh results, and SKILL.md folders in
    // Wenlan's own folder and the AI tools' folders. Never library text.
    "/api/skills/registry/search", "/api/skills/registry/preview", "/api/skills/registry/installed", "/api/skills/registry/local",
    "/api/skills/registry/import", "/api/skills/registry/share", "/api/skills/registry/share/undo", "/api/skills/registry/share/dismiss", "/api/skills/registry/install", "/api/skills/registry/remove",
    "/api/skills/registry/remove/preview",
    // Taking off a rule the person asked to be saved: a receipt with the
    // rule's id and its page's title, never its text.
    "/api/skills/rules/{id}/remove",
    // A one-time browser pass for `wenlan open`: no user data, never the key.
    "/api/person/browser-pass",
    // Whether the asking tab counts as the person: a yes or no only.
    "/api/person/here",
    // Remote-link lifecycle status and commands return fixed status values only.
    "/api/remote-link/status", "/api/remote-link/reload", "/api/remote-link/stop",
    "/api/remote-link/test", "/api/remote-link/notice/take",
    // Whether a path the person typed is a folder (the web build has no
    // folder dialog): booleans and the full path, person only. No user data.
    "/api/fs/folder-check",
    // The person's own GitHub sign-in, person only: its state, the GitHub name
    // and a waiting code. Never a token, no library text.
    "/api/github/sign-in", "/api/github/sign-in/start", "/api/github/sign-in/check", "/api/github/sign-out",
    // The person's library in their own private repository, person only: its
    // name, where syncing stands and why it stopped. No page text.
    "/api/library/github", "/api/library/github/sync",
    // The person's Wenlan account, person only: how they sign in, where the
    // library is and their computers' names. Never the session, no page text.
    "/api/account", "/api/account/computers/{id}",
    "/api/steep", "/api/distill", "/api/distill/{page_id}",
    "/api/ingest/text", "/api/ingest/webpage", "/api/ingest/webpage/create", "/api/ingest/memory", "/api/documents/{source}/{source_id}",
    // Fetches external public text, never reads the user's source store.
    "/api/webpage/fetch",
    "/api/import/memories", "/api/import/chat-export", "/api/import/chat-export/upload", "/api/memory/store", "/api/memory/confirm/{source_id}",
    "/api/memory/delete/{source_id}", "/api/memory/restore/{source_id}", "/api/memory/reclassify/{source_id}", "/api/memory/revision/{id}/accept",
    "/api/memory/revision/{id}/dismiss", "/api/memory/contradiction/{source_id}/dismiss", "/api/memory/entities",
    "/api/memory/relations", "/api/memory/observations", "/api/memory/link-entity", "/api/memory/topic-changes/{id}/undo", "/api/spaces/{name}",
    "/api/spaces/{from}/move-to/{to}", "/api/pages/{id}/archive", "/api/pages/{id}/review",
    "/api/pages/{id}/review-required",
    "/api/pages/drafts", "/api/pages/drafts/{id}", "/api/pages/drafts/{id}/publish",
    // Records which agent session wrote; metadata only, no user data read.
    "/api/sessions",
    // The person moves a conversation between things; returns the target
    // thing's summary, which the scoped GET /api/things/{id} also guards.
    "/api/sessions/{id}/things/move",
    // Where the caller's conversation is saved (UX-CHAT-7): a thing title the
    // caller's Space can see, or null; the scoped GET /api/things/{id} guards it.
    "/api/sessions/{id}/saved-in",
    // Changes a thing's map; returns the map, which the scoped
    // GET /api/things/{id}/map also guards.
    "/api/things/{id}/map/ops",
    // The person takes a thing off home; returns its summary, which the
    // scoped GET /api/things/{id} also guards.
    "/api/things/{id}/hide",
    // The person merges two things or keeps them apart (UX-THING-3); returns
    // the summary of the thing they were on.
    "/api/things/{id}/merge", "/api/things/{id}/keep-apart",
    // The person takes back a night's points of a thing (UX-CHAT-5); returns
    // the thing's summary.
    "/api/things/{id}/dream/undo",
    // The person takes back one tidy a night made (UX-GRAPH-7); returns the
    // thing's summary.
    "/api/things/{id}/tidy/{memory_id}/undo",
    // The person takes back a whole night on the big map (UX-GRAPH-5), only
    // inside their scope; returns two counts.
    "/api/things/nights/undo",
    // The person connects old night points to topics once, or takes that back
    // (UX-CHAT-5); neither returns anyone's data.
    "/api/things/points/connect", "/api/things/points/connect/undo",
    // The person runs the one-time pass over old memories, takes it back, or
    // reads whether it stands (UX-GRAPH-7); counts only.
    "/api/things/old-pass", "/api/things/old-pass/undo",
    // The person brings in what Claude Code and Codex remember on this
    // computer once, takes it back (all of it, or one tool's), follows a
    // stopped tool again, or reads whether it stands; counts only.
    "/api/import/ai-memory", "/api/import/ai-memory/undo",
    "/api/import/ai-memory/undo-tool", "/api/import/ai-memory/follow-tool",
    // The person has one project's memories sorted into topics (UX-MEM-12);
    // counts only.
    "/api/memory/sort-topics",
    // A surface asks whether it is the one to tell the person, once, that
    // following brought something in; counts and tool names only.
    "/api/import/ai-memory/told",
    // How many of the AI tools' notes wait for a conversation to read them: a
    // count. The questions that carry their text are in the sensitive catalog.
    "/api/import/ai-memory/session",
    "/api/refinery/queue/{id}/reject", "/api/refinery/queue/{id}/accept", "/api/sources/{id}", "/api/sources/{id}/sync", "/api/sources/{id}/unreadable-files",
    "/api/config", "/api/config/routing", "/api/setup/status", "/api/setup/anthropic-key", "/api/on-device-model",
    "/api/on-device-model/download", "/api/outbox/drain", "/api/outbox/status", "/api/chunks/{id}/update", "/api/chunks/time-range", "/api/chunks/delete-bulk",
    // These six id-addressed entity writes stay here (not GET/POST reads):
    // request-space scoping is enforced inside the core write itself (#576),
    // not by this catalog.
    "/api/memory/entities/{id}/confirm", "/api/memory/entities/{id}/type", "/api/memory/entities/{id}/delete", "/api/memory/entities/{entity_id}/observations",
    "/api/memory/entities/{id}/merge", "/api/memory/entities/{id}/aliases",
    // Bulk archive/restore (#708) join them: the selection they act on is
    // resolved with the request scope folded into its SQL, so the scope fence
    // is inside the write, not in this catalog.
    "/api/memory/entities/archive", "/api/memory/entities/restore",
    "/api/memory/observations/{id}", "/api/memory/observations/{id}/confirm", "/api/spaces/{name}/pin",
    "/api/spaces/{name}/confirm", "/api/spaces/reorder", "/api/spaces/{name}/star", "/api/documents/{source_id}/space",
    "/api/tags/{name}", "/api/documents/{source_id}/tags", "/api/memory/{id}/update", "/api/memory/{id}/stability",
    "/api/memory/{id}/correct", "/api/profile/narrative/regenerate", "/api/memory/{id}/pin", "/api/memory/{id}/unpin",
    "/api/snapshots/{id}/delete", "/api/memory/{id}/update-page", "/api/knowledge/path",
    // Links, lists or unlinks an Obsidian vault; returns vault folders and a
    // count only. The notes become pages through the page watcher.
    "/api/linked-vaults",
    // The person's yes or no to AI changes in a linked vault; locks or
    // unlocks its notes' pages and returns vault folders only.
    "/api/linked-vaults/ai-edits",
    // Connecting one to its GitHub repository: person only, no note text.
    "/api/linked-vaults/github", "/api/linked-vaults/github/sync",
    // Writes one note the person accepted; returns only its path.
    "/api/notes/proposals/{id}/accept",
    // Copies one named media file into the pages folder; returns its path only.
    "/api/attachments",
    // Finds the media file one `![[embed]]` names; returns its path only.
    "/api/attachments/resolve",
    // The web app's twin of `/api/attachments`: takes the file's bytes.
    "/api/attachments/upload",
    // Returns the image, video or sound itself, found the way `resolve` finds it.
    "/api/attachments/file",
    // Keeps one session original as its own page; returns its id and title only.
    "/api/originals",
    // A page's look is saved, put back or given an error note by id; each
    // answers with ids only, and the handler holds the page to the caller's
    // Space and truth grant. The two reads are in the sensitive catalog.
    "/api/pages/{id}/look/restore", "/api/pages/{id}/look/error",
    "/api/onboarding/milestones/{id}/acknowledge", "/api/onboarding/reset", "/ws/updates",
    "/api/palace/layout/revert", "/api/pages/{id}/map/layout", "/api/pages/{id}/map/nodes", "/api/pages/{id}/map/edges",
    "/api/pages/{id}/map/nodes/{node_id}", "/api/pages/{id}/map/edges/{edge_id}",
    "/api/pages/{id}/map/improve",
    // A basis mark, unmark and confirm return a state receipt only; the two
    // reads (`basis-pending`, `diff`) are in the sensitive catalog instead.
    "/api/pages/{id}/basis/{basis_id}", "/api/pages/{id}/basis/{basis_id}/confirm",
    // The person's 「不對」 on one sentence returns a receipt only (hash,
    // version, history seq, whether an AI fix was queued); the AI's fix
    // arrives later as a proposal, and the sentence reads and proposals are
    // in the sensitive catalog instead.
    "/api/pages/{id}/sentences/flag",
    // Re-queueing one page's citation backfill returns its id and whether it
    // had given up; the trust scan report is in the sensitive catalog.
    "/api/pages/{id}/citations/requeue",
    // Undoing one AI write's sentence changes returns counts and the new
    // version only; re-reading the page is a sensitive read.
    "/api/pages/{id}/sentences/revert",
    // A code basis confirm and remove return a state receipt only; the recheck
    // (it reports note titles) is in the sensitive catalog instead.
    "/api/pages/{id}/code-basis/confirm", "/api/pages/{id}/code-basis",
    // Where a missing original of a page is now, or the picture, video or sound
    // itself. No page prose; the page is checked visible first. The list, which
    // names other pages, is in the sensitive catalog instead.
    "/api/pages/{id}/files/find", "/api/pages/{id}/files/show",
    // A steep commit returns a receipt only (outcome, card id, citation
    // counts); the list and the claim are in the sensitive catalog instead.
    "/api/steep/commit",
    // How much waits for a conversation to check: counts. The questions that
    // carry page text are in the sensitive catalog.
    "/api/steep/sentences",
    // A new-note commit returns a receipt only (outcome, note id and title,
    // citation counts); the list and the claim are in the sensitive catalog.
    "/api/steep/new/commit",
    // Giving set-aside items back to Automatic returns a count only; the
    // set-aside list (item titles) is in the sensitive catalog.
    "/api/steep/new/set-aside/release",
    // Organizing a claim's sources returns counts and the titles of pages
    // the claim's own note may link, filtered to the Space the claim was
    // made in; the claim that hands out the text is in the sensitive catalog.
    "/api/steep/new/organize",
    // A claim's fresh link targets and existing page: titles and one page
    // id, filtered to the Space the claim was made in; no page text.
    "/api/steep/new/links",
    // A repository-bound Space names its Space in the path; the binding,
    // suggest, publish and run routes return paths, counts and links, no
    // page text. The docs route returns one doc fix (text of a file in the
    // user's own repository, sent by their own AI tool), no page text.
    "/api/spaces/{name}/wiki/repo", "/api/spaces/{name}/wiki/suggest",
    "/api/spaces/{name}/wiki/publish", "/api/spaces/{name}/wiki/run",
    "/api/spaces/{name}/wiki/docs",
    // One sync pass of a Space with its shared folder: it writes that
    // Space's pages into the folder and takes other members' versions, and
    // returns counts only.
    "/api/spaces/{name}/shared/sync",
    // How a Space is shared and its last sync pass: the folder, the member
    // names, when, counts and why it is paused; DELETE stops sharing it
    // from here. No page text.
    "/api/spaces/{name}/shared",
    // The same for one page shared alone; the sync pass takes or writes
    // that page only and returns counts.
    "/api/pages/{id}/shared/sync", "/api/pages/{id}/shared",
    // The same for the whole library, between one person's own computers:
    // counts and status only, no page text.
    "/api/library/shared/sync", "/api/library/shared/main", "/api/library/shared",
    // Everything shared from here (folders, member names, last passes) and
    // what a folder shares before joining it (a name and member names).
    // No page text.
    "/api/shared", "/api/shared/folder",
    // The team server's member list (names, Spaces, never a key except
    // the one just made, shown once to the person on this computer),
    // hosting a Space for the team, and reading a join code on a member's
    // computer; starting or stopping a team here and keeping or forgetting
    // a team joined. No page text.
    "/api/team", "/api/team/members", "/api/team/members/{id}",
    "/api/team/members/{id}/key", "/api/team/spaces", "/api/team/join",
    "/api/team/start", "/api/team/stop", "/api/team/membership",
    "/api/team/firewall",
    // Switching one team's Everywhere rules in or out of this computer's
    // AI tools' files: answers the team's name and address. No rule text.
    "/api/team/rules/everywhere",
    // Sign-in invites and what the owner does about a member's sign-in:
    // a link shown once, letting in an account that waits, and ending every
    // credential of a member whose account was taken over. Names and
    // masked emails only. No page text.
    "/api/team/invites", "/api/team/members/{id}/invite",
    "/api/team/members/{id}/approve", "/api/team/members/{id}/compromised",
    // Making a member an admin of the team, or an ordinary member again:
    // answers the member's name, Spaces and role. Never a key, no page text.
    "/api/team/members/{id}/admin",
    // A member's AI tools, by name and date, for the owner and for this
    // person on the teams they joined; removing one. Never a key.
    "/api/team/members/{id}/keys", "/api/team/members/{id}/keys/{key}",
    "/api/team/my-tools", "/api/team/my-tools/{id}",
    // Setting up a daily update on GitHub: which settings the repository
    // has, as booleans, and the last run's links. A token goes to GitHub
    // and is never returned.
    "/api/spaces/{name}/wiki/github",
];

const NON_SENSITIVE_MIXED_ROUTES: &[(RegisteredMethod, &str)] = &[
    // Saving or removing a page's look; its read is the catalog's GET row.
    (RegisteredMethod::Put, "/api/pages/{id}/look"),
    (RegisteredMethod::Delete, "/api/pages/{id}/look"),
    // Settling one original of a page returns that file's state only.
    (RegisteredMethod::Post, "/api/pages/{id}/files"),
    // The palace layout write; its read is the catalog's global row.
    (RegisteredMethod::Put, "/api/palace/layout"),
    // GET returns the page-title borrowing record; POST only acknowledges an
    // AI self-report and returns no library text.
    (RegisteredMethod::Post, "/api/skills/record"),
    // GET returns the rules; POST saves one rule the caller sends and
    // answers with a receipt for it, not with library text.
    (RegisteredMethod::Post, "/api/skills/rules"),
    (RegisteredMethod::Put, "/api/sources/{id}/ai-changes"),
    (RegisteredMethod::Post, "/api/notes/proposals"),
    (RegisteredMethod::Delete, "/api/notes/proposals/{id}"),
    (RegisteredMethod::Patch, "/api/brief"),
    (RegisteredMethod::Post, "/api/handoff"),
    // Renaming a thing; its read is the sensitive GET row.
    (RegisteredMethod::Patch, "/api/things/{id}"),
    (RegisteredMethod::Put, "/api/profile"),
    (RegisteredMethod::Post, "/api/agents"),
    (RegisteredMethod::Put, "/api/agents/{name}"),
    (RegisteredMethod::Delete, "/api/agents/{name}"),
    (RegisteredMethod::Post, "/api/spaces"),
    (RegisteredMethod::Put, "/api/spaces/{name}"),
    (RegisteredMethod::Delete, "/api/spaces/{name}"),
    (RegisteredMethod::Put, "/api/spaces/default"),
    (RegisteredMethod::Delete, "/api/spaces/default"),
    (RegisteredMethod::Put, "/api/sidebar/order"),
    // The person's own edit of their page; its read is the sensitive GET row.
    (RegisteredMethod::Put, "/api/about-you"),
    (RegisteredMethod::Post, "/api/pages"),
    (RegisteredMethod::Put, "/api/pages/{id}"),
    (RegisteredMethod::Delete, "/api/pages/{id}"),
    (RegisteredMethod::Post, "/api/sources"),
    (RegisteredMethod::Post, "/api/zotero/sources"),
    (RegisteredMethod::Delete, "/api/pages/{id}/map"),
];

#[cfg(test)]
#[path = "route_registry/tests.rs"]
mod tests;
