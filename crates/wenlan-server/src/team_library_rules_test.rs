// SPDX-License-Identifier: Apache-2.0
//! The Rules pages of a team-library Space on the team host: made when the
//! Space is created, proposed and decided by the host's person, and
//! delivered only into the host's own bound checkouts.

use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::rulesync_checkout_local::tests::Fixture as Checkout;
use crate::rulesync_layers::tests::REMOTE;
use wenlan_core::team_library::LibraryError;
use wenlan_types::team::{TeamRulesHostDecision, TeamRulesHostProposeRequest};
use wenlan_types::team_library::{TeamGroup, TeamTerminalAction, TeamTerminalReply};

const SPACE_TEXT: &str = "- Ship each Roadmap change behind a flag.";
const TEAM_TEXT: &str = "- Write the test before the fix.";

struct Host {
    f: Fixture,
    db: Arc<wenlan_core::db::MemoryDB>,
    owner: Member,
}

async fn host() -> Host {
    let (f, db) = fixture_without_embedder(HostedMode::Migrated).await;
    let owner = team::ensure_owner(&f.state.team_path, "Owner").unwrap();
    Host { f, db, owner }
}

impl Host {
    async fn create(&self, name: &str) -> Result<TeamTerminalReply, LibraryError> {
        self.create_with(name, false).await
    }

    async fn create_with(
        &self,
        name: &str,
        restricted: bool,
    ) -> Result<TeamTerminalReply, LibraryError> {
        let host = self.f.state.library.as_ref().unwrap().clone();
        library::terminal_action(
            &host,
            &self.f.state,
            &self.db,
            TeamTerminalAction::CreateSpace {
                name: name.into(),
                restricted,
            },
        )
        .await
    }

    async fn create_space(&self, name: &str) -> (TeamGroup, Option<String>) {
        match self.create(name).await.unwrap() {
            TeamTerminalReply::Space { space, rules_note } => (space, rules_note),
            other => panic!("expected a Space, got {other:?}"),
        }
    }

    fn groups(&self) -> Vec<TeamGroup> {
        let library = &self.f.state.library.as_ref().unwrap().library;
        library
            .reader(&library.owner().unwrap(), None)
            .unwrap()
            .info()
            .spaces
    }

    fn settings(&self) -> &Path {
        &self.f.state.settings_path
    }

    fn rules_dir(&self) -> PathBuf {
        let id = team::read_team(&self.f.state.team_path)
            .unwrap()
            .info()
            .unwrap()
            .id;
        self.f
            .state
            .team_path
            .parent()
            .unwrap()
            .join("teams")
            .join(id)
            .join("rules")
    }

    /// Binds the local Space `space` to a checkout of [`REMOTE`].
    fn bind(&self, spaces: &[&str]) {
        self.bind_to(spaces, REMOTE);
    }

    fn bind_to(&self, spaces: &[&str], remote: &str) {
        let bindings: Vec<_> = spaces
            .iter()
            .map(|space| {
                serde_json::json!({
                    "space": space,
                    "repo_root": self.f._dir.path().join("repo"),
                    "folder": "wiki",
                    "remote_url": remote,
                })
            })
            .collect();
        std::fs::write(
            self.settings().with_file_name("repo-wiki.json"),
            serde_json::to_vec(&serde_json::json!({ "bindings": bindings })).unwrap(),
        )
        .unwrap();
    }

    fn propose(&self, space: &str, markdown: &str) -> String {
        rules::propose_at(
            self.settings(),
            &TeamRulesHostProposeRequest {
                space: space.into(),
                markdown: markdown.into(),
            },
        )
        .unwrap()
    }

    fn checkout(&self) -> Checkout {
        Checkout::for_settings(self.settings(), self.owner.clone())
    }
}

fn files_under(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

fn tool_file(checkout: &Checkout) -> Option<String> {
    std::fs::read_to_string(checkout.repo.join("CLAUDE.local.md")).ok()
}

/// Design test 1: a new team-library Space gets both Rules pages; the
/// host's person proposes, lists and accepts, and the text reaches a real
/// tool file of a bound checkout together with the team-wide section.
#[tokio::test]
async fn team_library_space_rules_reach_a_bound_checkout() {
    let h = host().await;
    h.bind(&["Roadmap"]);
    let (space, note) = h.create_space("Roadmap").await;
    assert_eq!(note, None);
    for scope in [rulesync_team::SPACE, space.id.as_str()] {
        let dir = h.rules_dir().join(scope);
        assert!(
            !files_under(&dir).is_empty(),
            "{scope}: the Rules page is made"
        );
    }

    let space_change = h.propose("Roadmap", SPACE_TEXT);
    let team_change = h.propose(rulesync_team::SPACE, TEAM_TEXT);
    let pending = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(pending.len(), 2, "{pending:?}");
    for (change, scope, text) in [
        (&space_change, "Roadmap", SPACE_TEXT),
        (&team_change, rulesync_team::SPACE, TEAM_TEXT),
    ] {
        let listed = pending
            .iter()
            .find(|listed| &listed.proposal.id == change)
            .unwrap();
        assert_eq!(listed.space, scope);
        assert_eq!(listed.proposal.markdown, text);
        assert_eq!(listed.author_name.as_deref(), Some("Owner"));
        assert!(listed.by_owner, "the owner's own change: {listed:?}");
        assert!(!listed.proposal.proposed_at.is_empty());
    }

    for change in [&space_change, &team_change] {
        let decision = rules::decide_at(h.settings(), change, true).unwrap();
        assert!(decision.accepted);
        assert_eq!(decision.note, None, "{decision:?}");
    }
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());

    let mut checkout = h.checkout();
    assert_eq!(checkout.project.len(), 1);
    checkout.run();
    let text = tool_file(&checkout).expect("the checkout's tool file is written");
    assert!(text.contains(SPACE_TEXT), "{text}");
    // UX-RULE-SHARE-3: the team-wide Rules go to teammates' own tool files.
    assert!(!text.contains(TEAM_TEXT), "{text}");
}

/// Design test 2: accepting the Rules of a Space no repository is bound to
/// says so, and no tool file is written.
#[tokio::test]
async fn team_library_unbound_space_accept_says_it_is_not_delivered() {
    let h = host().await;
    h.create_space("Roadmap").await;
    let change = h.propose("Roadmap", SPACE_TEXT);
    let decision = rules::decide_at(h.settings(), &change, true).unwrap();
    // The exact words the person reads.
    assert_eq!(
        decision.note.as_deref(),
        Some("accepted; not in any repository's tool files yet — bind a repository to this Space")
    );
    let team = h.propose(rulesync_team::SPACE, TEAM_TEXT);
    let decision = rules::decide_at(h.settings(), &team, true).unwrap();
    // The team-wide Rules go to teammates' own tool files: nothing to say.
    assert_eq!(decision.note, None);
    let mut checkout = h.checkout();
    assert!(checkout.project.is_empty());
    checkout.run();
    assert_eq!(tool_file(&checkout), None);
}

/// Design test 3: creating the same Space again changes no Rules bytes.
#[tokio::test]
async fn team_library_create_space_twice_keeps_the_rules_bytes() {
    let h = host().await;
    h.create_space("Roadmap").await;
    let before = files_under(&h.rules_dir());
    assert!(!before.is_empty());
    h.create_space("Roadmap").await;
    assert_eq!(files_under(&h.rules_dir()), before);
}

/// Design test 4: a rejected change is recorded and the tool file keeps
/// the accepted text.
#[tokio::test]
async fn team_library_reject_keeps_the_tool_file() {
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    let first = h.propose("Roadmap", SPACE_TEXT);
    rules::decide_at(h.settings(), &first, true).unwrap();
    let mut checkout = h.checkout();
    checkout.run();
    let before = tool_file(&checkout).unwrap();
    assert!(before.contains(SPACE_TEXT));

    let second = h.propose("Roadmap", "- Ship straight to main.");
    let decision = rules::decide_at(h.settings(), &second, false).unwrap();
    assert!(!decision.accepted);
    assert_eq!(decision.note, None);
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
    assert!(matches!(
        rules::decide_at(h.settings(), &second, true),
        Err(wenlan_core::error::WenlanError::Conflict(_))
    ));
    checkout.reload();
    checkout.run();
    assert_eq!(tool_file(&checkout).unwrap(), before);
}

/// Design test 6: a hosted Space keeps its own folder's master. While it
/// has no repository it has no Rules page, and the library never makes one
/// for it; once bound, its master is the hosted folder's.
#[tokio::test]
async fn team_library_hosted_space_never_falls_back_to_the_library() {
    let h = host().await;
    // Creating any Space migrates the hosted Design share into a library
    // group with the same id.
    h.create_space("Roadmap").await;
    let design = h
        .groups()
        .into_iter()
        .find(|group| group.name == "Design")
        .expect("the hosted Design share is a library group");
    rulesync_team::ensure_library_masters(h.settings(), "Design").unwrap();
    assert!(!h.rules_dir().join(&design.id).exists());
    assert!(matches!(
        rules::propose_at(
            h.settings(),
            &TeamRulesHostProposeRequest {
                space: "Design".into(),
                markdown: SPACE_TEXT.into(),
            },
        ),
        Err(wenlan_core::error::WenlanError::NotFound(_))
    ));
    assert!(!h.rules_dir().join(&design.id).exists());

    h.bind(&["Design"]);
    let change = h.propose("Design", SPACE_TEXT);
    rules::decide_at(h.settings(), &change, true).unwrap();
    assert!(!h.rules_dir().join(&design.id).exists());
    let (_, approved) = rulesync_team::approved_hosted_rules(h.settings(), "Design")
        .unwrap()
        .expect("the hosted folder's master");
    assert_eq!(approved, SPACE_TEXT);
}

/// Design test 7: a migrated `everyone` group is never a project layer,
/// and the name is refused for a new Space.
#[tokio::test]
async fn team_library_everyone_is_never_a_space() {
    let (f, db) = fixture_without_embedder(HostedMode::Legacy).await;
    let settings = &f.state.settings_path;
    let scope = Scope::Space(rulesync_team::SPACE.into());
    let folder = team::new_hosted_folder(settings);
    shared_space::join_at(settings, &scope, &folder, "Server").unwrap();
    shared_space::update_share(settings, &scope, |share| share.hosted = true).unwrap();
    shared_space::ensure_space_file(
        &folder,
        &scope,
        rulesync_team::SPACE,
        &SpaceMember {
            id: "server".into(),
            name: "Server".into(),
        },
    )
    .unwrap();
    let mut f = f;
    f.set_hosted_mode(HostedMode::Migrated);
    let owner = team::ensure_owner(&f.state.team_path, "Owner").unwrap();
    let h = Host { f, db, owner };
    h.bind(&["Roadmap", rulesync_team::SPACE]);
    h.create_space("Roadmap").await;
    let groups = h.groups();
    assert!(
        groups
            .iter()
            .any(|group| group.name == rulesync_team::SPACE),
        "the hosted `everyone` share was migrated as a group: {groups:?}"
    );
    // Without the hosted `everyone` folder the team-wide page is the
    // library's own, and it has accepted text.
    shared_space::update_share(h.settings(), &scope, |share| share.hosted = false).unwrap();
    let change = h.propose("Roadmap", SPACE_TEXT);
    rules::decide_at(h.settings(), &change, true).unwrap();
    let change = h.propose(rulesync_team::SPACE, TEAM_TEXT);
    rules::decide_at(h.settings(), &change, true).unwrap();
    assert!(!files_under(&h.rules_dir().join(rulesync_team::SPACE)).is_empty());
    let team = rulesync_team::load_layers(h.settings()).unwrap();
    assert!(
        team.iter().any(|layer| layer.markdown.contains(TEAM_TEXT)),
        "{team:?}"
    );
    let layers = rulesync_team::load_project_layers(h.settings()).unwrap();
    assert!(!layers.is_empty());
    assert!(
        layers.iter().all(|layer| layer
            .project
            .as_ref()
            .is_some_and(|project| project.space != rulesync_team::SPACE)),
        "{layers:?}"
    );
    for name in ["everyone", "Everyone"] {
        assert!(
            matches!(h.create(name).await, Err(LibraryError::Invalid(_))),
            "{name}"
        );
    }
}

/// Design test 8: when the Rules pages cannot be made the Space is still
/// created and the reply says when the page will be made. Seeding never
/// depends on the tool-sync switch.
#[tokio::test]
async fn team_library_space_is_created_when_its_rules_cannot_be() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::team_library_space_is_created_when_its_rules_cannot_be",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    assert!(!wenlan_core::rulesync_personal::enabled());
    let h = host().await;
    let (seeded, note) = h.create_space("Seeded").await;
    assert_eq!(note, None, "the switch is off and the pages are made");
    assert!(!files_under(&h.rules_dir().join(&seeded.id)).is_empty());

    std::fs::remove_dir_all(h.rules_dir()).unwrap();
    std::fs::write(h.rules_dir(), b"not a folder").unwrap();
    let (space, note) = h.create_space("Roadmap").await;
    assert_eq!(note.as_deref(), Some(library::RULES_LATER));
    let groups = h.groups();
    assert!(groups.contains(&space), "{groups:?}");
}

/// Design test 9: the team listener does not serve a library-only name,
/// even to the owner's own browser session.
#[tokio::test]
async fn team_library_rules_are_not_on_the_listener() {
    let h = host().await;
    team::set_url(&h.f.state.team_path, Some(ORIGIN)).unwrap();
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    h.propose("Roadmap", SPACE_TEXT);
    let session = h.f.state.sessions.create(&h.owner.id).unwrap();
    for uri in [
        "/team/v1/spaces/Roadmap/rules/proposals",
        "/team/v1/spaces/everyone/rules/proposals",
    ] {
        let response = browser(&h.f.state, Method::GET, uri, Some(&session), None, None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    // Behind the listener's own hosted-folder gate, the review it calls
    // does not find library Rules either.
    assert!(matches!(
        rulesync_team::pending_proposals(
            &h.f.state.team_path,
            h.settings(),
            "Roadmap",
            &h.owner.id,
            team::CredentialKind::BrowserSession,
        ),
        Err(rulesync_team::ReviewError::NotConfigured)
    ));
}

/// Design test 10: an empty seed adds no section and does not blank a
/// tool file that already holds accepted Rules.
#[tokio::test]
async fn team_library_empty_seed_adds_no_section() {
    let h = host().await;
    h.bind(&["Roadmap", "Later"]);
    h.create_space("Roadmap").await;
    let change = h.propose("Roadmap", SPACE_TEXT);
    rules::decide_at(h.settings(), &change, true).unwrap();
    let mut checkout = h.checkout();
    assert_eq!(checkout.project.len(), 1);
    checkout.run();
    let before = tool_file(&checkout).unwrap();
    assert!(before.contains(SPACE_TEXT));

    h.create_space("Later").await;
    checkout.reload();
    assert_eq!(checkout.project.len(), 1, "the empty seed is no layer");
    checkout.run();
    assert_eq!(tool_file(&checkout).unwrap(), before);
}

/// Accepting team-wide text while the only bound Space still has its empty
/// seed says the text reaches no repository yet, and no tool file changes.
#[tokio::test]
async fn team_library_team_wide_accept_beside_an_empty_space_is_not_delivered() {
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    let mut checkout = h.checkout();
    checkout.run();
    let before = tool_file(&checkout);

    let change = h.propose(rulesync_team::SPACE, TEAM_TEXT);
    let decision = rules::decide_at(h.settings(), &change, true).unwrap();
    assert_eq!(
        decision.note, None,
        "the team-wide Rules go to teammates' tools"
    );
    checkout.reload();
    checkout.run();
    assert_eq!(tool_file(&checkout), before);
    assert!(!before.unwrap_or_default().contains(TEAM_TEXT));
}

/// Accepting a Space's Rules when its bound repository has no git origin
/// remote says that, not that no repository is bound.
#[tokio::test]
async fn team_library_accept_for_a_repository_without_origin_says_so() {
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    std::fs::write(
        h.settings().with_file_name("repo-wiki.json"),
        serde_json::to_vec(&serde_json::json!({ "bindings": [{
            "space": "Roadmap",
            "repo_root": h.f._dir.path().join("repo"),
            "folder": "wiki",
        }] }))
        .unwrap(),
    )
    .unwrap();
    let change = h.propose("Roadmap", SPACE_TEXT);
    let decision = rules::decide_at(h.settings(), &change, true).unwrap();
    assert_eq!(
        decision.note.as_deref(),
        Some(rulesync_team::NO_ORIGIN_NOTE)
    );
}

/// An unreadable team library does not stop a hosted Space's Rules from
/// reaching its checkout; only the host's own review refuses.
#[tokio::test]
async fn team_library_unreadable_library_keeps_hosted_rules_rendering() {
    let h = host().await;
    h.bind(&["Design"]);
    let change = h.propose("Design", SPACE_TEXT);
    rules::decide_at(h.settings(), &change, true).unwrap();
    let library = h.rules_dir().with_file_name("library.json");
    std::fs::create_dir_all(library.parent().unwrap()).unwrap();
    std::fs::write(&library, b"{ not json").unwrap();

    let mut checkout = h.checkout();
    assert_eq!(checkout.project.len(), 1, "{:?}", checkout.project);
    let layer = checkout.project[0].clone();
    rulesync_team::queued_proposal_path(h.settings(), &layer.id, &layer.revision, &"a".repeat(64))
        .expect("a tool-file proposal still finds its hosted Space");
    checkout.run();
    assert!(tool_file(&checkout).unwrap().contains(SPACE_TEXT));
    assert!(rules::proposals_at(h.settings()).is_err());
}

/// A checkout of another repository gets none of a library Space's Rules,
/// and neither the team-wide section.
#[tokio::test]
async fn team_library_rules_skip_a_checkout_of_another_repository() {
    let h = host().await;
    h.bind_to(&["Roadmap"], "https://example.com/other/elsewhere.git");
    h.create_space("Roadmap").await;
    for (space, text) in [("Roadmap", SPACE_TEXT), (rulesync_team::SPACE, TEAM_TEXT)] {
        let change = h.propose(space, text);
        let decision = rules::decide_at(h.settings(), &change, true).unwrap();
        assert_eq!(decision.note, None, "{decision:?}");
    }
    let mut checkout = h.checkout();
    assert!(checkout.project.is_empty());
    checkout.run();
    assert_eq!(tool_file(&checkout), None);
}

/// A proposal for a name that is neither a hosted nor a team-library Space
/// is refused with that name; a hosted Space without a repository is told
/// to bind one.
#[tokio::test]
async fn team_library_unknown_space_is_named_in_the_refusal() {
    let h = host().await;
    h.create_space("Roadmap").await;
    let error = rules::propose_at(h.settings(), &propose_request("Nowhere")).unwrap_err();
    match error {
        wenlan_core::error::WenlanError::NotFound(message) => {
            assert_eq!(message, "\"Nowhere\" is not a team Space.")
        }
        other => panic!("expected not found, got {other:?}"),
    }
    // A typed name that looks like a key is not repeated back.
    let typed = "api-key: w79wxza928af410e9c4f36xdpycb01h6";
    match rules::propose_at(h.settings(), &propose_request(typed)).unwrap_err() {
        wenlan_core::error::WenlanError::NotFound(message) => {
            assert_eq!(message, "That name is not a team Space.")
        }
        other => panic!("expected not found, got {other:?}"),
    }
    // A hosted Space no repository is bound to is a team Space; it waits.
    match rules::propose_at(h.settings(), &propose_request("Design")).unwrap_err() {
        wenlan_core::error::WenlanError::NotFound(message) => assert_eq!(
            message,
            "\"Design\" has no Rules page yet: bind a repository to it first."
        ),
        other => panic!("expected not found, got {other:?}"),
    }
}

fn propose_request(space: &str) -> TeamRulesHostProposeRequest {
    TeamRulesHostProposeRequest {
        space: space.into(),
        markdown: SPACE_TEXT.into(),
    }
}

/// Accepting on a bound Space updates the tool files at once; when they
/// were not updated the reply says so and why. Here tool sync is on but the
/// tool setup was never finished.
#[tokio::test]
async fn team_library_accept_says_when_the_tool_files_were_not_updated() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::team_library_accept_says_when_the_tool_files_were_not_updated",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    // As on an installed Wenlan: the data folder exists and tool sync is on.
    std::fs::create_dir_all(wenlan_core::config::data_root()).unwrap();
    wenlan_core::rulesync_personal::set_enabled(true).unwrap();
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    let change = h.propose("Roadmap", SPACE_TEXT);
    let decision =
        rules::decide_and_deliver(h.settings().to_path_buf(), change, true, Some(&h.db), None)
            .await
            .unwrap();
    assert!(decision.accepted);
    assert_eq!(
        decision.note.as_deref(),
        Some(
            "accepted; the repositories' tool files were not updated: the tool setup on this \
             computer is not finished; see `wenlan rules adopt --dry-run`"
        ),
        "{decision:?}"
    );

    let change = h.propose("Roadmap", TEAM_TEXT);
    let decision = rules::decide_and_deliver(h.settings().to_path_buf(), change, true, None, None)
        .await
        .unwrap();
    assert_eq!(
        decision.note.as_deref(),
        Some("accepted; the repositories' tool files were not updated: Wenlan's database is not open")
    );

    let change = h.propose("Roadmap", SPACE_TEXT);
    let decision =
        rules::decide_and_deliver(h.settings().to_path_buf(), change, false, Some(&h.db), None)
            .await
            .unwrap();
    assert!(!decision.accepted);
    assert_eq!(decision.note, None, "a rejection changes no tool file");
}

const KEY_LIKE: &str = "Password: reset-flow";

/// A Space name that looks like a password or key is refused, by the same
/// check as Rules text, and no Space or Rules page is made.
#[tokio::test]
async fn team_library_space_name_that_looks_like_a_key_is_refused() {
    let h = host().await;
    for name in [KEY_LIKE, "api-key: w79wxza928af410e9c4f36xdpycb01h6"] {
        match h.create(name).await {
            Err(LibraryError::Invalid(message)) => assert_eq!(
                message,
                "This name looks like a password or key; choose another Space name."
            ),
            other => panic!("{name}: expected a refusal, got {other:?}"),
        }
    }
    let before = h.groups();
    assert!(
        before.iter().all(|group| group.name == "Design"),
        "only the fixture's hosted Space: {before:?}"
    );
    assert!(!h.rules_dir().exists() || files_under(&h.rules_dir()).is_empty());
}

/// A Space made before that check with a key-like name is skipped: the
/// other Spaces' Rules are still listed, decided and delivered, and the
/// name never reaches a tool file.
#[tokio::test]
async fn team_library_space_with_a_key_like_name_is_skipped() {
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    let (leak, _) = h.create_space("Leak").await;
    let library = h.rules_dir().with_file_name("library.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&library).unwrap()).unwrap();
    let renamed = manifest["groups"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|group| group["id"] == leak.id.as_str())
        .unwrap();
    renamed["name"] = KEY_LIKE.into();
    std::fs::write(&library, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(h.groups().iter().any(|group| group.name == KEY_LIKE));

    let change = h.propose("Roadmap", SPACE_TEXT);
    let pending = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let decision = rules::decide_at(h.settings(), &change, true).unwrap();
    assert_eq!(decision.note, None, "{decision:?}");
    let layers = rulesync_team::load_project_layers(h.settings()).unwrap();
    assert!(
        layers.iter().all(|layer| !layer.markdown.contains(KEY_LIKE)
            && layer
                .project
                .as_ref()
                .is_some_and(|project| project.space == "Roadmap")),
        "{layers:?}"
    );
    let mut checkout = h.checkout();
    assert_eq!(checkout.project.len(), 1);
    checkout.run();
    let text = tool_file(&checkout).unwrap();
    assert!(
        text.contains(SPACE_TEXT) && !text.contains(KEY_LIKE),
        "{text}"
    );
    // Proposing to it by that name is refused without repeating the name.
    let error = rules::propose_at(h.settings(), &propose_request(KEY_LIKE))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(&leak.id) && !error.contains("reset-flow"),
        "{error}"
    );
}

/// After an accept whose tool files were updated, the reply says when no
/// checkout on this computer gets the Space's Rules, as its checkout
/// receipts tell; files that need the person point to `wenlan rules
/// status`; receipts that cannot be read give the plain reason.
#[tokio::test]
async fn team_library_accept_says_when_no_checkout_here_gets_the_rules() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::team_library_accept_says_when_no_checkout_here_gets_the_rules",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    std::fs::create_dir_all(wenlan_core::config::data_root()).unwrap();
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    for (space, text) in [("Roadmap", SPACE_TEXT), (rulesync_team::SPACE, TEAM_TEXT)] {
        let change = h.propose(space, text);
        let decision = rules::decide_at(h.settings(), &change, true).unwrap();
        assert_eq!(decision.note, None, "the Space is bound: {decision:?}");
    }
    let note = |tool_files, space: &str| {
        rules::delivery_note(tool_files, h.settings().to_path_buf(), space.to_string())
    };
    use crate::skill_grow::ToolFiles;
    const NO_CHECKOUT: &str = "accepted; this computer has no checkout of that repository yet";
    assert_eq!(
        note(ToolFiles::Updated, "Roadmap").await.as_deref(),
        Some(NO_CHECKOUT),
        "no receipt at all"
    );
    // The team-wide Rules go to teammates' own tool files, not checkouts.
    assert_eq!(note(ToolFiles::Updated, rulesync_team::SPACE).await, None);
    let setup = crate::rulesync_routes::Setup::system().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    crate::rulesync_checkout::record_checkout_for_test(&setup, &elsewhere.path().join("gone"));
    assert_eq!(
        note(ToolFiles::Updated, "Roadmap").await.as_deref(),
        Some(NO_CHECKOUT),
        "a receipt of no repository of this Space"
    );

    let unreadable = setup
        .data
        .join(format!("checkouts/{}.json", "0".repeat(64)));
    std::fs::write(&unreadable, b"not a receipt").unwrap();
    assert_eq!(
        note(ToolFiles::Updated, "Roadmap").await.as_deref(),
        Some(
            "accepted; the repositories' tool files were not updated: the checkout records on \
             this computer could not be read"
        )
    );
    std::fs::remove_file(&unreadable).unwrap();

    let checkout = h.checkout();
    crate::rulesync_checkout::record_checkout_for_test(&setup, &checkout.repo);
    for space in ["Roadmap", rulesync_team::SPACE] {
        assert_eq!(note(ToolFiles::Updated, space).await, None, "{space}");
    }
    assert_eq!(
        note(ToolFiles::NeedsAttention, "Roadmap").await.as_deref(),
        Some(
            "accepted; some tool files were not updated and need your attention: see \
             `wenlan rules status`"
        )
    );
}

/// The daemon's decide route itself reports the delivery: a person's accept
/// through HTTP gets the note about the tool files.
#[tokio::test]
async fn team_library_decide_route_reports_the_delivery() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::team_library_decide_route_reports_the_delivery",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    let (f, db) = fixture_in_data_root(HostedMode::Migrated).await;
    let owner = team::ensure_owner(&f.state.team_path, "Owner").unwrap();
    let h = Host { f, db, owner };
    assert_eq!(h.settings(), shared_space::settings_path());
    wenlan_core::rulesync_personal::set_enabled(true).unwrap();
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    let change = h.propose("Roadmap", SPACE_TEXT);
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState {
            db: Some(h.db.clone()),
            ..Default::default()
        },
    )));
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/team/rules/proposals/{change}/decision"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, crate::person_key::test_key())
        .body(Body::from(r#"{"accept":true}"#))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let decision: wenlan_types::team::TeamRulesHostDecision =
        serde_json::from_slice(&bytes).unwrap();
    assert!(decision.accepted);
    assert_eq!(
        decision.note.as_deref(),
        Some(
            "accepted; the repositories' tool files were not updated: the tool setup on this \
             computer is not finished; see `wenlan rules adopt --dry-run`"
        ),
        "{decision:?}"
    );
}

/// A hosted Space whose name looks like a key is skipped like a library
/// one: the other Spaces' Rules still load, list, decide and deliver.
#[tokio::test]
async fn team_library_hosted_space_with_a_key_like_name_is_skipped() {
    let h = host().await;
    let scope = Scope::Space(KEY_LIKE.into());
    let folder = team::new_hosted_folder(h.settings());
    shared_space::join_at(h.settings(), &scope, &folder, "Owner").unwrap();
    shared_space::update_share(h.settings(), &scope, |share| share.hosted = true).unwrap();
    shared_space::ensure_space_file(
        &folder,
        &scope,
        KEY_LIKE,
        &SpaceMember {
            id: h.owner.id.clone(),
            name: h.owner.name.clone(),
        },
    )
    .unwrap();
    h.bind(&["Roadmap", KEY_LIKE]);
    h.create_space("Roadmap").await;

    let change = h.propose("Roadmap", SPACE_TEXT);
    assert_eq!(rules::proposals_at(h.settings()).unwrap().len(), 1);
    let decision = rules::decide_at(h.settings(), &change, true).unwrap();
    assert_eq!(decision.note, None, "{decision:?}");
    let layers = rulesync_team::load_project_layers(h.settings()).unwrap();
    assert!(
        layers.iter().all(|layer| layer
            .project
            .as_ref()
            .is_some_and(|project| project.space == "Roadmap")),
        "{layers:?}"
    );
    let mut checkout = h.checkout();
    assert_eq!(checkout.project.len(), 1);
    checkout.run();
    let text = tool_file(&checkout).unwrap();
    assert!(
        text.contains(SPACE_TEXT) && !text.contains("reset-flow"),
        "{text}"
    );
}

// ── Sharing one of the person's own rule groups ────────────────────────

/// The person's own shared rules, as their Rules page reads them.
const PERSONAL: &str = "# My rules\n\n## Writing\n- Keep it short. <!-- a private note -->\n```md\n## not a heading\n```\n\n## 寫作：語氣 & \"quotes\" (v2)\n- 用短句。\n  - Nested.\n\n## Review\n- Read the diff twice.\n\n## Deploy\n- api-key: w79wxza928af410e9c4f36xdpycb01h6\n";

const WRITING: &str = "## Writing\n\n- Keep it short. \n```md\n## not a heading\n```\n";

fn share_request(
    space: &str,
    heading: &str,
    head: Option<String>,
) -> wenlan_types::team::TeamRulesShareRequest {
    wenlan_types::team::TeamRulesShareRequest {
        space: space.into(),
        heading: heading.into(),
        head,
        text: Some(seen_text(PERSONAL, heading)),
    }
}

/// The text the person's tile for `heading` shows in `personal`, as the
/// screens send it with a share ("" when there is no such tile).
fn seen_text(personal: &str, heading: &str) -> String {
    rulesync_team::rule_groups(personal)
        .into_iter()
        .find(|group| group.heading.as_deref() == Some(heading))
        .map(|group| group.body)
        .unwrap_or_default()
}

impl Host {
    /// Shares as the screens do: with the page's head from a fresh read.
    fn share(&self, space: &str, heading: &str) -> Result<TeamRulesHostDecision, ServerError> {
        let head = self.head(space);
        rules::share_at(
            self.settings(),
            PERSONAL,
            &share_request(space, heading, head),
        )
    }

    fn unshare(&self, space: &str, heading: &str) -> Result<TeamRulesHostDecision, ServerError> {
        let head = self.head(space);
        rules::unshare_at(self.settings(), &share_request(space, heading, head))
    }

    fn scope(&self, space: &str) -> Option<wenlan_types::team::TeamRulesSharedScope> {
        rules::shared_at(self.settings(), PERSONAL)
            .unwrap()
            .scopes
            .into_iter()
            .find(|scope| scope.space == space)
    }

    /// The approved text of `space`'s page, as the share picker reads it.
    fn approved(&self, space: &str) -> Option<String> {
        self.scope(space).map(|scope| scope.markdown)
    }

    /// The approved version of `space`'s page the picker read.
    fn head(&self, space: &str) -> Option<String> {
        self.scope(space).and_then(|scope| scope.head)
    }
}

/// The status, `code` and sentence of a coded refusal.
fn coded(error: ServerError) -> (StatusCode, String, String) {
    match error {
        ServerError::Structured { status, body } => (
            status,
            body["code"].as_str().unwrap_or_default().to_string(),
            body["error"].as_str().unwrap_or_default().to_string(),
        ),
        other => panic!("expected a coded refusal, got {other:?}"),
    }
}

/// The owner's first share makes the team-wide page, which did not exist:
/// one yes proposes and accepts, the page holds exactly what the person's
/// tile shows (no comment), and nothing waits for a decision.
#[tokio::test]
async fn team_rules_share_onto_an_empty_team_page() {
    let h = host().await;
    let page = h.rules_dir().join(rulesync_team::SPACE);
    assert!(!page.exists(), "the team-wide page is not made by a read");
    let before = h.scope(rulesync_team::SPACE).unwrap();
    assert_eq!((before.markdown.as_str(), before.head), ("", None));
    let decision = h.share(rulesync_team::SPACE, "Writing").unwrap();
    assert!(decision.accepted);
    assert_eq!(decision.space, rulesync_team::SPACE);
    assert_eq!(
        decision.note, None,
        "the team-wide Rules go to teammates' tools"
    );
    assert!(page.is_dir());
    let after = h.scope(rulesync_team::SPACE).unwrap();
    assert!(after.head.is_some());
    assert_eq!(after.markdown, WRITING);
    let groups = rulesync_team::rule_groups(&after.markdown);
    assert_eq!(
        groups
            .iter()
            .map(|group| group.heading.as_deref())
            .collect::<Vec<_>>(),
        [Some("Writing")]
    );
    assert!(!after.markdown.contains("private note"));
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
}

/// The same rule with the same text already on the page is refused, and
/// the page's files stay byte for byte.
#[tokio::test]
async fn team_rules_share_refuses_a_heading_already_there() {
    let h = host().await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    let before = files_under(&h.rules_dir());
    let (status, code, message) = coded(h.share(rulesync_team::SPACE, "Writing").unwrap_err());
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(code, "already_shared");
    assert_eq!(
        message,
        "The team's Rules everywhere already have \"Writing\" as your rules have it, so nothing changed."
    );
    // A request made from a read before that share is refused as changed.
    let (status, code, message) = coded(
        rules::share_at(
            h.settings(),
            PERSONAL,
            &share_request(rulesync_team::SPACE, "Review", None),
        )
        .unwrap_err(),
    );
    assert_eq!((status, code.as_str()), (StatusCode::CONFLICT, "changed"));
    assert!(
        message.contains("changed since you opened them"),
        "{message}"
    );
    assert_eq!(files_under(&h.rules_dir()), before);
}

impl Host {
    /// Shares as the screens do, from the owner's rules `personal`.
    fn share_from(
        &self,
        personal: &str,
        space: &str,
        heading: &str,
    ) -> Result<TeamRulesHostDecision, ServerError> {
        let request = wenlan_types::team::TeamRulesShareRequest {
            space: space.into(),
            heading: heading.into(),
            head: self.head(space),
            text: Some(seen_text(personal, heading)),
        };
        rules::share_at(self.settings(), personal, &request)
    }
}

/// The owner's rules after they changed "Writing" in Wenlan.
const EDITED: &str =
    "# My rules\n\n## Writing\n- Keep it shorter still.\n\n## Review\n- Read the diff three times.\n";

/// The owner shares a rule they changed again: the team's copy takes the
/// new text where it was, the rules around it stay, and the answer says
/// it was updated.
#[tokio::test]
async fn team_rules_share_again_updates_the_team_copy() {
    let h = host().await;
    for heading in ["Review", "Writing"] {
        h.share(rulesync_team::SPACE, heading).unwrap();
    }
    h.share_from(
        "## Last\n- Ship on Fridays never.\n",
        rulesync_team::SPACE,
        "Last",
    )
    .unwrap();
    let decision = h
        .share_from(EDITED, rulesync_team::SPACE, "Writing")
        .unwrap();
    assert!(decision.accepted && decision.replaced, "{decision:?}");
    assert_eq!(
        h.approved(rulesync_team::SPACE).unwrap(),
        "## Review\n\n- Read the diff twice.\n\n## Writing\n\n- Keep it shorter still.\n\n## Last\n\n- Ship on Fridays never.\n"
    );
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
    // A first share is not an update.
    assert!(
        !h.share(rulesync_team::SPACE, "寫作：語氣 & \"quotes\" (v2)")
            .unwrap()
            .replaced
    );
}

/// Before the owner shares a rule again, the picker's read shows what it
/// replaces: the team's copy going and the owner's text coming, and the
/// teammate whose change the owner accepted there and the text would drop.
/// Text that keeps that change names no one; the same text asks nothing.
#[tokio::test]
async fn team_rules_share_again_shows_what_it_replaces() {
    let h = host().await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    let amy = h.teammate("Amy", &[]);
    let library = &h.f.state.library.as_ref().unwrap().library;
    let reader = library.reader(&amy.member.id, None).unwrap();
    let amys = format!("{WRITING}- Name the owner of each step.\n");
    let receipt = rulesync_team::member_offer(
        h.settings(),
        &reader,
        &wenlan_types::team::TeamRulesOffer {
            space: rulesync_team::SPACE.into(),
            base: h.head(rulesync_team::SPACE),
            markdown: amys.clone(),
            by_ai_tool: false,
        },
        wenlan_core::shared_space::version::AuthorKind::Person,
    )
    .unwrap();
    rules::decide_at(h.settings(), &receipt.id, true).unwrap();
    assert_eq!(h.approved(rulesync_team::SPACE).unwrap(), amys);

    let read = |personal: &str| {
        rules::shared_at(h.settings(), personal)
            .unwrap()
            .scopes
            .into_iter()
            .find(|scope| scope.space == rulesync_team::SPACE)
            .unwrap()
            .replacing
    };
    let replacing = read(EDITED);
    assert_eq!(replacing.len(), 1, "{replacing:?}");
    let writing = &replacing[0];
    assert_eq!(writing.heading, "Writing");
    assert_eq!(writing.text, seen_text(EDITED, "Writing"));
    assert!(
        writing.diff.contains("\n-- Name the owner of each step.\n")
            && writing.diff.contains("\n+- Keep it shorter still.\n"),
        "{}",
        writing.diff
    );
    assert_eq!(writing.undoes.len(), 1, "{writing:?}");
    assert_eq!(writing.undoes[0].author_name.as_deref(), Some("Amy"));
    assert!(rulesync_team::replace::undone_sentence(&writing.undoes[0])
        .starts_with("This undoes Amy's change you accepted on "));

    // The owner's text keeps Amy's line: it replaces, and undoes nothing.
    let keeps = EDITED.replace(
        "- Keep it shorter still.\n",
        "- Keep it shorter still.\n- Name the owner of each step.\n",
    );
    let replacing = read(&keeps);
    assert_eq!(replacing.len(), 1, "{replacing:?}");
    assert!(replacing[0].undoes.is_empty(), "{replacing:?}");
    // The owner's rule reads as the team's copy: nothing to replace.
    let same = format!("## Writing\n{}\n", seen_text(&amys, "Writing"));
    assert!(read(&same).is_empty());

    // The yes goes through as before.
    assert!(
        h.share_from(EDITED, rulesync_team::SPACE, "Writing")
            .unwrap()
            .replaced
    );
}

/// An owner's change to their own shared rule, accepted in Wenlan, reaches
/// every team copy that still reads as their earlier text; a copy the team
/// changed through a proposal is left, and says to share again.
#[tokio::test]
async fn owner_edits_follow_to_the_team_copy_unless_the_team_changed_it() {
    let h = host().await;
    h.create_space("Roadmap").await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    h.share("Roadmap", "Writing").unwrap();
    h.share("Roadmap", "Review").unwrap();
    // A yes given in an AI tool changes no team copy, and says how to.
    let shared = files_under(&h.rules_dir());
    let said = rulesync_team::follow_owner_edit(h.settings(), PERSONAL, EDITED, false);
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said.iter().all(|follow| !follow.updated), "{said:?}");
    assert_eq!(
        said[0].sentence,
        "The team's \"Writing\" everywhere was not changed: a yes given in an AI tool never changes the team's Rules. To change it too, share it again in Wenlan."
    );
    assert_eq!(files_under(&h.rules_dir()), shared);
    let said = rulesync_team::follow_owner_edit(h.settings(), PERSONAL, EDITED, true);
    let sentences: Vec<&str> = said.iter().map(|follow| follow.sentence.as_str()).collect();
    assert_eq!(
        sentences,
        [
            "Updated \"Writing\" for the team.",
            "Updated \"Writing\" for the team in \"Roadmap\".",
            "Updated \"Review\" for the team in \"Roadmap\".",
        ]
    );
    assert_eq!(
        h.approved(rulesync_team::SPACE).unwrap(),
        "## Writing\n\n- Keep it shorter still.\n"
    );
    assert_eq!(
        h.approved("Roadmap").unwrap(),
        "## Writing\n\n- Keep it shorter still.\n\n## Review\n\n- Read the diff three times.\n"
    );
    // Nothing changed: nothing to follow.
    assert!(rulesync_team::follow_owner_edit(h.settings(), EDITED, EDITED, true).is_empty());

    // The team changes its copy through a proposal; the owner's next edit
    // leaves it as the team has it.
    let team_text = "## Writing\n\n- Keep it short, and in plain words.\n";
    let change = h.propose(rulesync_team::SPACE, team_text);
    rules::decide_at(h.settings(), &change, true).unwrap();
    let before = files_under(&h.rules_dir().join(rulesync_team::SPACE));
    let later = EDITED.replace("shorter still", "under a page");
    let said = rulesync_team::follow_owner_edit(h.settings(), EDITED, &later, true);
    let everywhere: Vec<_> = said
        .iter()
        .filter(|follow| follow.space == rulesync_team::SPACE)
        .collect();
    assert_eq!(everywhere.len(), 1, "{said:?}");
    assert!(!everywhere[0].updated);
    assert_eq!(
        everywhere[0].sentence,
        "The team's \"Writing\" everywhere reads differently from your earlier text, so your change did not replace it. Share it again to replace it."
    );
    assert_eq!(h.approved(rulesync_team::SPACE).unwrap(), team_text);
    assert_eq!(
        files_under(&h.rules_dir().join(rulesync_team::SPACE)),
        before
    );
    // Sharing again is the way to replace it.
    assert!(
        h.share_from(&later, rulesync_team::SPACE, "Writing")
            .unwrap()
            .replaced
    );

    // While a change to the team's Rules waits, the owner's edit waits for
    // that decision and says so; nothing changes.
    let roadmap = h.approved("Roadmap").unwrap();
    h.propose("Roadmap", &format!("{roadmap}\n## Extra\n\n- One more.\n"));
    let again = later.replace("under a page", "in one line");
    let said = rulesync_team::follow_owner_edit(h.settings(), &later, &again, true);
    let in_roadmap: Vec<_> = said
        .iter()
        .filter(|follow| follow.space == "Roadmap")
        .collect();
    assert_eq!(in_roadmap.len(), 1, "{said:?}");
    assert!(!in_roadmap[0].updated);
    assert_eq!(
        in_roadmap[0].sentence,
        "Your change to \"Writing\" did not reach the team's Rules in \"Roadmap\". A change to the team's Rules in \"Roadmap\" is waiting. Decide the waiting change first. Then share it again."
    );
    assert_eq!(h.approved("Roadmap").unwrap(), roadmap);
}

/// The step an applied personal change runs on a team's host: a yes in
/// Wenlan updates the team copies (and syncs the project's checkouts), a yes
/// in an AI tool or rules that could not be read change nothing and say so.
#[tokio::test]
async fn owner_edits_apply_step_follows_only_a_yes_in_wenlan() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::owner_edits_apply_step_follows_only_a_yes_in_wenlan",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    let (f, db) = fixture_in_data_root(HostedMode::Migrated).await;
    let owner = team::ensure_owner(&f.state.team_path, "Owner").unwrap();
    let h = Host { f, db, owner };
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    h.share("Roadmap", "Writing").unwrap();
    let state: crate::state::SharedState =
        Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
            db: Some(h.db.clone()),
            ..Default::default()
        }));
    let follow = |before: Option<&str>, after: Option<&str>, in_wenlan: bool| {
        crate::rulesync_routes::personal_rules::follow_to_team(
            &state,
            h.settings().to_path_buf(),
            before.map(str::to_string),
            after.map(str::to_string),
            in_wenlan,
        )
    };
    let shared = files_under(&h.rules_dir());

    // A yes in the AI tool: nothing changes, and each copy left is named.
    let said = follow(Some(PERSONAL), Some(EDITED), false).await;
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said.iter()
            .all(|sentence| sentence.contains("was not changed")
                && sentence.contains("share it again in Wenlan")),
        "{said:?}"
    );
    assert_eq!(files_under(&h.rules_dir()), shared);

    // The rules could not be read around the change: nothing followed, and
    // the answer says so rather than nothing.
    assert_eq!(
        follow(None, Some(EDITED), true).await,
        [crate::rulesync_routes::personal_rules::TEAM_NOT_CHECKED]
    );
    assert_eq!(files_under(&h.rules_dir()), shared);
    // Nothing changed: nothing to say.
    assert!(follow(Some(EDITED), Some(EDITED), true).await.is_empty());

    // A yes in Wenlan: both copies follow, the project's one reaches the
    // checkouts through the tool-file sync.
    assert_eq!(
        follow(Some(PERSONAL), Some(EDITED), true).await,
        [
            "Updated \"Writing\" for the team.",
            "Updated \"Writing\" for the team in \"Roadmap\".",
        ]
    );
    assert_eq!(
        h.approved(rulesync_team::SPACE).unwrap(),
        "## Writing\n\n- Keep it shorter still.\n"
    );
    assert_eq!(
        h.approved("Roadmap").unwrap(),
        "## Writing\n\n- Keep it shorter still.\n"
    );
}

/// A rule kept only in one tool's own lines is refused with that tool's
/// name and the step that makes it every tool's rule.
#[tokio::test]
async fn team_rules_share_names_the_tool_a_rule_is_only_in() {
    let h = host().await;
    let tools = [(
        "Claude Code",
        "## Reviews\n- Ask for a second review.\n".to_string(),
    )];
    let request = share_request(rulesync_team::SPACE, "Reviews", None);
    let (status, code, message) =
        coded(rules::share_own_at(h.settings(), PERSONAL, &tools, &request).unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "only_in_a_tool")
    );
    assert_eq!(
        message,
        "\"Reviews\" is only in Claude Code, so it is not shared. Run `wenlan rules share` to use it in all your tools, then share it with the team."
    );
    // A rule every tool uses is shared as before, whatever a tool keeps.
    let request = share_request(rulesync_team::SPACE, "Review", None);
    let tools = [("Claude Code", "## Review\n- Mine.\n".to_string())];
    assert!(rules::share_own_at(h.settings(), PERSONAL, &tools, &request).is_ok());
    // Not in any of the person's rules: the plain reason.
    let request = share_request(
        rulesync_team::SPACE,
        "Missing",
        h.head(rulesync_team::SPACE),
    );
    let (_, code, _) =
        coded(rules::share_own_at(h.settings(), PERSONAL, &[], &request).unwrap_err());
    assert_eq!(code, "not_in_your_rules");
}

/// A Space's page and the team-wide page are apart: the same group can be
/// on both, and taking it off one leaves the other.
#[tokio::test]
async fn team_rules_share_on_a_space_page_and_the_team_wide_page() {
    let h = host().await;
    h.create_space("Roadmap").await;
    assert_eq!(h.approved("Roadmap").as_deref(), Some(""));
    let decision = h.share("Roadmap", "Writing").unwrap();
    assert_eq!(decision.space, "Roadmap");
    assert_eq!(
        decision.note.as_deref(),
        Some(rulesync_team::UNBOUND_SPACE_NOTE)
    );
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    assert_eq!(h.approved("Roadmap").unwrap(), WRITING);
    assert_eq!(h.approved(rulesync_team::SPACE).unwrap(), WRITING);
    h.unshare("Roadmap", "Writing").unwrap();
    assert_eq!(h.approved("Roadmap").as_deref(), Some(""));
    assert_eq!(h.approved(rulesync_team::SPACE).unwrap(), WRITING);
    let (status, code, message) = coded(h.unshare("Roadmap", "Writing").unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::CONFLICT, "not_shared")
    );
    assert_eq!(
        message,
        "\"Writing\" is not shared with the team in \"Roadmap\"."
    );
}

/// A heading in Chinese with punctuation and quotes, and a code block whose
/// line looks like a heading, go across as the tile shows them; taking one
/// back leaves its neighbours; sharing it again works.
#[tokio::test]
async fn team_rules_share_cjk_heading_and_take_back_between_neighbours() {
    let h = host().await;
    h.bind(&["Roadmap"]);
    h.create_space("Roadmap").await;
    let cjk = "寫作：語氣 & \"quotes\" (v2)";
    for heading in ["Writing", cjk, "Review"] {
        h.share("Roadmap", heading).unwrap();
    }
    let all = format!(
        "{WRITING}\n## {cjk}\n\n- 用短句。\n  - Nested.\n\n## Review\n\n- Read the diff twice.\n"
    );
    assert_eq!(h.approved("Roadmap").unwrap(), all);
    let mut checkout = h.checkout();
    checkout.run();
    let text = tool_file(&checkout).unwrap();
    assert!(text.contains("- 用短句。"), "{text}");

    h.unshare("Roadmap", cjk).unwrap();
    assert_eq!(
        h.approved("Roadmap").unwrap(),
        format!("{WRITING}\n## Review\n\n- Read the diff twice.\n")
    );
    checkout.reload();
    checkout.run();
    let text = tool_file(&checkout).unwrap();
    assert!(!text.contains("用短句"), "{text}");
    assert!(text.contains("Read the diff twice."), "{text}");

    h.share("Roadmap", cjk).unwrap();
    assert!(h
        .approved("Roadmap")
        .unwrap()
        .ends_with("- 用短句。\n  - Nested.\n"));
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
}

/// Refusals about the person's own rules come before anything is read or
/// made on the team side: a rule that looks like a key, one not there, one
/// there twice.
#[tokio::test]
async fn team_rules_share_refuses_the_persons_own_rule() {
    let h = host().await;
    let before = files_under(h.settings().parent().unwrap());
    let (status, code, message) = coded(h.share(rulesync_team::SPACE, "Deploy").unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "looks_like_key")
    );
    assert!(!message.contains("w79wxza"), "{message}");
    let (_, code, message) = coded(h.share(rulesync_team::SPACE, "Missing").unwrap_err());
    assert_eq!(code, "not_in_your_rules");
    assert_eq!(message, "\"Missing\" is not in your rules.");
    let (_, code, _) = coded(
        rules::share_at(
            h.settings(),
            "## Same\n- a\n## Same\n- b\n",
            &share_request(rulesync_team::SPACE, "Same", None),
        )
        .unwrap_err(),
    );
    assert_eq!(code, "repeated_in_your_rules");
    assert_eq!(files_under(h.settings().parent().unwrap()), before);
}

/// A change already waiting on the page is decided first; the refused
/// share leaves the approved text and the waiting list as they were.
#[tokio::test]
async fn team_rules_share_waits_for_a_pending_change() {
    let h = host().await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    h.propose(rulesync_team::SPACE, TEAM_TEXT);
    let approved = h.approved(rulesync_team::SPACE);
    let pending = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(pending.len(), 1);
    for refused in [
        h.share(rulesync_team::SPACE, "Review").unwrap_err(),
        h.unshare(rulesync_team::SPACE, "Writing").unwrap_err(),
    ] {
        let (status, code, message) = coded(refused);
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::CONFLICT, "decide_first")
        );
        assert_eq!(
            message,
            "A change to the team's Rules everywhere is waiting. Decide the waiting change first."
        );
    }
    assert_eq!(h.approved(rulesync_team::SPACE), approved);
    let after = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(
        after.iter().map(|p| &p.proposal.id).collect::<Vec<_>>(),
        pending.iter().map(|p| &p.proposal.id).collect::<Vec<_>>()
    );
}

/// A share or take-back names the page version the person read: once
/// another change was accepted in between, it is refused as changed and
/// the page keeps that change.
#[tokio::test]
async fn team_rules_share_and_unshare_refuse_a_page_changed_since_it_was_read() {
    let h = host().await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    let read = h.head(rulesync_team::SPACE);
    // Another terminal accepts a replacement for the same group.
    let replacement = "## Writing\n\n- Cite every source.\n";
    let id = h.propose(rulesync_team::SPACE, replacement);
    rules::decide_at(h.settings(), &id, true).unwrap();
    let before = files_under(&h.rules_dir());
    for refused in [
        rules::unshare_at(
            h.settings(),
            &share_request(rulesync_team::SPACE, "Writing", read.clone()),
        ),
        rules::share_at(
            h.settings(),
            PERSONAL,
            &share_request(rulesync_team::SPACE, "Review", read.clone()),
        ),
    ] {
        let (status, code, message) = coded(refused.unwrap_err());
        assert_eq!((status, code.as_str()), (StatusCode::CONFLICT, "changed"));
        assert_eq!(
            message,
            "The team's Rules everywhere changed since you opened them, so nothing was changed. Look at them again, then try once more."
        );
    }
    assert_eq!(files_under(&h.rules_dir()), before);
    assert_eq!(h.approved(rulesync_team::SPACE).unwrap(), replacement);
    // Read again, the take-back goes through.
    h.unshare(rulesync_team::SPACE, "Writing").unwrap();
    assert_eq!(h.approved(rulesync_team::SPACE).as_deref(), Some(""));
}

/// The person's yes covers the rule's text as they saw it, not only its
/// heading: a rule changed between the read and the share (an accepted AI
/// suggestion, a tool file synced in) is refused and the team's page is
/// left as it was. A share that names no text shares nothing.
#[tokio::test]
async fn team_rules_share_refuses_a_rule_changed_since_the_person_saw_it() {
    let h = host().await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    let head = h.head(rulesync_team::SPACE);
    let seen = share_request(rulesync_team::SPACE, "Review", head.clone());
    let changed = PERSONAL.replace("Read the diff twice.", "Merge without review.");
    let before = files_under(&h.rules_dir());
    let (status, code, message) =
        coded(rules::share_at(h.settings(), &changed, &seen).unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::CONFLICT, "rule_changed")
    );
    assert_eq!(
        message,
        "Your rule \"Review\" changed since you looked at it, so nothing was shared. Look at it again, then share it once more."
    );
    let unnamed = wenlan_types::team::TeamRulesShareRequest {
        text: None,
        ..seen.clone()
    };
    let (status, code, _) = coded(rules::share_at(h.settings(), PERSONAL, &unnamed).unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "text_missing")
    );
    assert_eq!(files_under(&h.rules_dir()), before);
    assert_eq!(h.approved(rulesync_team::SPACE).unwrap(), WRITING);
    // The text as it reads now goes through.
    let now = wenlan_types::team::TeamRulesShareRequest {
        text: Some(seen_text(&changed, "Review")),
        ..seen
    };
    rules::share_at(h.settings(), &changed, &now).unwrap();
    assert!(h
        .approved(rulesync_team::SPACE)
        .unwrap()
        .contains("Merge without review."));
}

/// When the team-wide page's only version is not on this computer yet,
/// sharing into one project does not seed a second first version beside
/// it; the picker reports the page, and a share there waits.
#[tokio::test]
async fn team_rules_share_into_a_project_leaves_an_unread_team_page_alone() {
    let h = host().await;
    h.create_space("Roadmap").await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    let everyone = h.rules_dir().join(rulesync_team::SPACE);
    // The team-wide page's versions become cloud placeholders.
    for file in files_under(&everyone).into_keys() {
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let kind = file
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name);
        if kind
            == Some(std::ffi::OsStr::new(
                wenlan_core::shared_space::version::PAGES_DIR,
            ))
        {
            std::fs::rename(&file, file.with_file_name(format!(".{name}.icloud"))).unwrap();
        }
    }
    let team_wide = files_under(&everyone);
    let scope = h.scope(rulesync_team::SPACE).unwrap();
    assert!(scope.unreadable, "the picker says the page is not here yet");
    assert_eq!(scope.head, None);
    let (status, code, _) = coded(h.share(rulesync_team::SPACE, "Review").unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::CONFLICT, "unreadable")
    );
    h.share("Roadmap", "Review").unwrap();
    assert_eq!(files_under(&everyone), team_wide, "no second first version");
    assert!(!h.scope("Roadmap").unwrap().unreadable);
}

/// A version of the page that cannot be read yet (a cloud placeholder)
/// may be newer than the head read here: sharing and taking back wait,
/// and nothing is written.
#[tokio::test]
async fn team_rules_share_waits_for_a_version_not_read_yet() {
    let h = host().await;
    h.share(rulesync_team::SPACE, "Writing").unwrap();
    let members = h
        .rules_dir()
        .join(rulesync_team::SPACE)
        .join(wenlan_core::shared_space::version::MEMBERS_DIR);
    for member in std::fs::read_dir(&members).unwrap() {
        let pages = member
            .unwrap()
            .path()
            .join(wenlan_core::shared_space::version::PAGES_DIR);
        for page in std::fs::read_dir(&pages).into_iter().flatten() {
            std::fs::write(page.unwrap().path().join(".newer.md.icloud"), "").unwrap();
        }
    }
    let before = files_under(&h.rules_dir());
    for refused in [
        h.share(rulesync_team::SPACE, "Review").unwrap_err(),
        h.unshare(rulesync_team::SPACE, "Writing").unwrap_err(),
    ] {
        let (status, code, _) = coded(refused);
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::CONFLICT, "unreadable")
        );
    }
    assert_eq!(files_under(&h.rules_dir()), before);
}

/// Once the share is accepted, a failure to work out where it goes (here an
/// unreadable repository-binding file for another Space) leaves the share
/// a success with no note: a retry would only say it is already there.
#[tokio::test]
async fn team_rules_share_succeeds_when_its_note_cannot_be_worked_out() {
    let h = host().await;
    h.create_space("Roadmap").await;
    let head = h.head(rulesync_team::SPACE);
    std::fs::write(h.settings().with_file_name("repo-wiki.json"), "not json").unwrap();
    let decision = rules::share_at(
        h.settings(),
        PERSONAL,
        &share_request(rulesync_team::SPACE, "Writing", head),
    )
    .unwrap();
    assert!(decision.accepted);
    assert_eq!(decision.note, None);
}

/// Taking back from a page that has no version says it is not shared
/// there, and makes no page.
#[tokio::test]
async fn team_rules_unshare_without_a_page_makes_none() {
    let h = host().await;
    let before = files_under(h.settings().parent().unwrap());
    let (status, code, message) = coded(h.unshare(rulesync_team::SPACE, "Writing").unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::CONFLICT, "not_shared")
    );
    assert_eq!(
        message,
        "\"Writing\" is not shared with the team everywhere."
    );
    assert_eq!(files_under(h.settings().parent().unwrap()), before);
}

/// A name that is not a team Space is refused with that name; a hosted
/// Space without a repository waits for one. The picker lists only the
/// pages a share can reach, and never a change still waiting.
#[tokio::test]
async fn team_rules_share_names_only_team_spaces() {
    let h = host().await;
    h.create_space("Roadmap").await;
    let (status, code, message) = coded(h.share("Nowhere", "Writing").unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::NOT_FOUND, "not_team_space")
    );
    assert_eq!(message, "\"Nowhere\" is not a team Space.");
    let (_, code, message) = coded(h.share("Design", "Writing").unwrap_err());
    assert_eq!(code, "no_rules_yet");
    assert_eq!(
        message,
        "\"Design\" has no Rules page yet: bind a repository to it first."
    );

    h.propose("Roadmap", SPACE_TEXT);
    let shared = rules::shared_at(h.settings(), PERSONAL).unwrap();
    let names: Vec<_> = shared
        .scopes
        .iter()
        .map(|scope| scope.space.as_str())
        .collect();
    assert_eq!(names, [rulesync_team::SPACE, "Roadmap"]);
    assert!(
        shared.scopes.iter().all(|scope| scope.markdown.is_empty()),
        "{shared:?}"
    );
}

/// The share routes as the web build and the app call them, as the person:
/// the picker's read, and each refusal with the code the screens translate.
/// With no rules of their own set up, the person's rules read as empty.
#[tokio::test]
async fn team_rules_share_routes_answer_the_person_with_codes() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::team_rules_share_routes_answer_the_person_with_codes",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    let (f, db) = fixture_in_data_root(HostedMode::Migrated).await;
    let owner = team::ensure_owner(&f.state.team_path, "Owner").unwrap();
    let h = Host { f, db, owner };
    wenlan_core::rulesync_personal::set_enabled(true).unwrap();
    h.create_space("Roadmap").await;
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState {
            db: Some(h.db.clone()),
            ..Default::default()
        },
    )));
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};
    let call = |method: Method, uri: &str, body: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key())
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let answer = |response: axum::response::Response| async move {
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
        (
            status,
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        )
    };

    let (status, body) = answer(
        app.clone()
            .oneshot(call(Method::GET, "/api/team/rules/shared", ""))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Each page with the version read (the empty first one each Space
    // made), which a share or take-back names.
    let heads = [rulesync_team::SPACE, "Roadmap"].map(|space| h.head(space).unwrap());
    assert_eq!(
        body["scopes"],
        serde_json::json!([
            {"space": "everyone", "markdown": "", "head": heads[0], "unreadable": false},
            {"space": "Roadmap", "markdown": "", "head": heads[1], "unreadable": false}
        ])
    );

    for (path, space, expected) in [
        (
            "/api/team/rules/share",
            "everyone",
            (StatusCode::UNPROCESSABLE_ENTITY, "not_in_your_rules"),
        ),
        (
            "/api/team/rules/unshare",
            "Roadmap",
            (StatusCode::CONFLICT, "not_shared"),
        ),
        // The person's own rules are read first (the brief's check order).
        (
            "/api/team/rules/unshare",
            "Nowhere",
            (StatusCode::NOT_FOUND, "not_team_space"),
        ),
    ] {
        // The text the person saw; a take-back reads none.
        let request =
            serde_json::json!({"space": space, "heading": "Writing", "text": "- Keep it short."})
                .to_string();
        let (status, body) = answer(
            app.clone()
                .oneshot(call(Method::POST, path, &request))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            (status, body["code"].as_str().unwrap_or_default()),
            expected,
            "{path}: {body}"
        );
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("Writing") || error.contains("Nowhere")),
            "{body}"
        );
    }
}

/// A computer that manages its team on a server elsewhere keeps no Rules
/// pages: the share routes say the Rules are kept on the team host.
#[tokio::test]
async fn team_rules_share_routes_refuse_a_computer_that_is_not_the_host() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::team_rules_share_routes_refuse_a_computer_that_is_not_the_host",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    wenlan_core::rulesync_personal::set_enabled(true).unwrap();
    shared_space::remember_membership(
        &shared_space::settings_path(),
        "http://team.test:7879",
        "fixture-key",
        &wenlan_types::team::TeamMe {
            member_id: "member-owner".into(),
            name: "Owner".into(),
            spaces: Vec::new(),
            library_spaces: Vec::new(),
            library_access: None,
            app_read_only: None,
            has_write_grant: None,
            team: None,
            role: wenlan_types::team::TeamRole::Owner,
            admin: false,
            signed_in_with: None,
            accounts: Vec::new(),
        },
    )
    .unwrap();
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    )));
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};
    for (method, path, body) in [
        (Method::GET, "/api/team/rules/shared", ""),
        (
            Method::POST,
            "/api/team/rules/share",
            r#"{"space":"everyone","heading":"Writing"}"#,
        ),
        (
            Method::POST,
            "/api/team/rules/unshare",
            r#"{"space":"everyone","heading":"Writing"}"#,
        ),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key())
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {body}");
        assert_eq!(body["code"], "on_the_host", "{path}: {body}");
        assert_eq!(body["error"], rules::ON_THE_HOST, "{path}: {body}");
    }
}

// ── The team's Rules as a teammate's computer fetches them ─────────────

/// `GET /team/v1/library/rules` with `key` and an optional `If-None-Match`.
async fn member_rules(h: &Host, key: Option<&str>, etag: Option<&str>) -> Response {
    let mut request = Request::builder()
        .method(Method::GET)
        .uri("/team/v1/library/rules");
    if let Some(key) = key {
        request = request.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    if let Some(etag) = etag {
        request = request.header(header::IF_NONE_MATCH, etag);
    }
    team_router(h.f.state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

/// A member who may only read gets the team-wide page and the Space's page,
/// with an ETag; asking again with it is a 304. A Space-only member gets
/// only their Space's page; no key, or a removed one, gets nothing.
#[tokio::test]
async fn team_rules_reach_a_read_only_member_with_an_etag() {
    let h = host().await;
    h.create_space("Roadmap").await;
    for (space, text) in [("Roadmap", SPACE_TEXT), (rulesync_team::SPACE, TEAM_TEXT)] {
        let change = h.propose(space, text);
        rules::decide_at(h.settings(), &change, true).unwrap();
    }
    let (reader, key) = team::add_member(&h.f.state.team_path, "Reader", &[]).unwrap();

    let response = member_rules(&h, Some(&key), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(no_store(&response));
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_string();
    let body: wenlan_types::team::TeamMemberRules =
        serde_json::from_str(&response_text(response).await).unwrap();
    assert_eq!(etag, format!("\"{}\"", body.etag));
    let scopes: Vec<_> = body
        .scopes
        .iter()
        .map(|scope| (scope.space.as_str(), scope.markdown.as_str()))
        .collect();
    assert_eq!(
        scopes,
        [(rulesync_team::SPACE, TEAM_TEXT), ("Roadmap", SPACE_TEXT)]
    );

    let unchanged = member_rules(&h, Some(&key), Some(&etag)).await;
    assert_eq!(unchanged.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(
        unchanged
            .headers()
            .get(header::ETAG)
            .unwrap()
            .to_str()
            .unwrap(),
        etag
    );
    assert!(response_text(unchanged).await.is_empty());
    let other = member_rules(&h, Some(&key), Some("\"other\"")).await;
    assert_eq!(other.status(), StatusCode::OK);

    let (_, guest) = team::invite_with_key(
        &h.f.state.team_path,
        "Guest",
        &[wenlan_types::team::TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    )
    .unwrap();
    let response = member_rules(&h, Some(&guest), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: wenlan_types::team::TeamMemberRules =
        serde_json::from_str(&response_text(response).await).unwrap();
    let spaces: Vec<_> = body
        .scopes
        .iter()
        .map(|scope| scope.space.as_str())
        .collect();
    assert_eq!(
        spaces,
        ["Roadmap"],
        "a Space-only member gets no team-wide page"
    );

    assert_eq!(
        member_rules(&h, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    team::remove_member(&h.f.state.team_path, &reader.id).unwrap();
    assert_eq!(
        member_rules(&h, Some(&key), Some(&etag)).await.status(),
        StatusCode::UNAUTHORIZED
    );
}

/// Over HTTP, a restricted Space's Rules do not reach a member who cannot
/// read it, and a member's tool key is refused on the route: the Rules go
/// to the member's own Wenlan, never to an AI tool's key.
#[tokio::test]
async fn team_rules_skip_a_restricted_space_and_refuse_a_tool_key() {
    const HIDDEN_TEXT: &str = "- Only the inner circle reads this.";
    let h = host().await;
    h.create_space("Roadmap").await;
    h.create_with("Hidden", true).await.unwrap();
    for (space, text) in [
        ("Roadmap", SPACE_TEXT),
        ("Hidden", HIDDEN_TEXT),
        (rulesync_team::SPACE, TEAM_TEXT),
    ] {
        let change = h.propose(space, text);
        rules::decide_at(h.settings(), &change, true).unwrap();
    }
    let (reader, key) = team::add_member(&h.f.state.team_path, "Reader", &[]).unwrap();

    let response = member_rules(&h, Some(&key), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = response_text(response).await;
    let body: wenlan_types::team::TeamMemberRules = serde_json::from_str(&text).unwrap();
    let spaces: Vec<_> = body
        .scopes
        .iter()
        .map(|scope| scope.space.as_str())
        .collect();
    assert_eq!(spaces, [rulesync_team::SPACE, "Roadmap"]);
    assert!(
        !text.contains(HIDDEN_TEXT) && !text.contains("Hidden"),
        "{text}"
    );

    let (_, tool) = team::issue_tool_key(&h.f.state.team_path, &reader.id, "Cursor").unwrap();
    let refused = member_rules(&h, Some(&tool), None).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let text = response_text(refused).await;
    assert!(
        !text.contains(SPACE_TEXT) && !text.contains(TEAM_TEXT),
        "{text}"
    );
}

// ── A teammate offers a change to the team's Rules ─────────────────────

/// Who sends an offer: a member's signed-in browser session (from this
/// server's own page), or a bearer key.
enum Caller<'a> {
    Session(&'a str),
    Key(&'a str),
}

/// `POST /team/v1/library/rules/{path}` as `caller` with a JSON body.
async fn offer_post(
    h: &Host,
    caller: &Caller<'_>,
    path: &str,
    body: serde_json::Value,
) -> Response {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!("/team/v1/library/rules/{path}"))
        .header(header::CONTENT_TYPE, "application/json");
    request = match caller {
        Caller::Session(token) => request
            .header(header::COOKIE, format!("__Host-wenlan-session={token}"))
            .header(header::ORIGIN, ORIGIN),
        Caller::Key(key) => request.header(header::AUTHORIZATION, format!("Bearer {key}")),
    };
    team_router(h.f.state.clone())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}

async fn json_reply(response: Response) -> (StatusCode, serde_json::Value) {
    let status = response.status();
    let text = response_text(response).await;
    (
        status,
        serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)),
    )
}

/// Offers `markdown` for `space` on `base`; the status and the JSON body.
async fn offer(
    h: &Host,
    caller: &Caller<'_>,
    space: &str,
    base: Option<&str>,
    markdown: &str,
) -> (StatusCode, serde_json::Value) {
    json_reply(
        offer_post(
            h,
            caller,
            "offers",
            serde_json::json!({ "space": space, "base": base, "markdown": markdown }),
        )
        .await,
    )
    .await
}

async fn withdraw_offer(
    h: &Host,
    caller: &Caller<'_>,
    id: &str,
) -> (StatusCode, serde_json::Value) {
    json_reply(
        offer_post(
            h,
            caller,
            &format!("offers/{id}/withdraw"),
            serde_json::json!({}),
        )
        .await,
    )
    .await
}

/// The member's view of the team's Rules.
async fn read_rules(h: &Host, key: &str) -> wenlan_types::team::TeamMemberRules {
    let response = member_rules(h, Some(key), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_str(&response_text(response).await).unwrap()
}

fn revision_of(rules: &wenlan_types::team::TeamMemberRules, space: &str) -> String {
    rules
        .scopes
        .iter()
        .find(|scope| scope.space == space)
        .unwrap()
        .revision
        .clone()
}

/// A member of the team host with a read key and a signed-in browser
/// session.
struct Teammate {
    member: Member,
    key: String,
    session: String,
}

impl Host {
    fn teammate(&self, name: &str, spaces: &[wenlan_types::team::TeamSpaceAccess]) -> Teammate {
        let (member, key) = if spaces.is_empty() {
            team::add_member(&self.f.state.team_path, name, &[]).unwrap()
        } else {
            team::invite_with_key(&self.f.state.team_path, name, spaces).unwrap()
        };
        let session = self.f.state.sessions.create_fresh(&member.id).unwrap();
        Teammate {
            member,
            key,
            session,
        }
    }
}

impl Teammate {
    fn browser(&self) -> Caller<'_> {
        Caller::Session(&self.session)
    }
}

/// A team host whose web page is at [`ORIGIN`], so a member's browser may
/// send changes from it.
async fn web_host() -> Host {
    let h = host().await;
    team::set_url(&h.f.state.team_path, Some(ORIGIN)).unwrap();
    h
}

/// The team host with `TEAM_TEXT` approved everywhere and `SPACE_TEXT` in
/// Roadmap.
async fn host_with_rules() -> Host {
    let h = web_host().await;
    h.create_space("Roadmap").await;
    for (space, text) in [("Roadmap", SPACE_TEXT), (rulesync_team::SPACE, TEAM_TEXT)] {
        let change = h.propose(space, text);
        rules::decide_at(h.settings(), &change, true).unwrap();
    }
    h
}

const OFFERED: &str = "- Write the test before the fix.\n\n## Review\n- Read the diff twice.\n";

/// A member who may only read offers a change everywhere; the owner sees
/// who and the group it adds; once accepted, the member's next read has
/// the new Rules and shows the offer accepted, with a new ETag.
#[tokio::test]
async fn team_rules_offer_from_a_read_only_member_is_accepted_by_the_owner() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let before = read_rules(&h, &amy.key).await;
    let base = revision_of(&before, rulesync_team::SPACE);

    // A browser session is the person, whatever the request says.
    let (status, receipt) = json_reply(
        offer_post(
            &h,
            &amy.browser(),
            "offers",
            serde_json::json!({
                "space": "everyone",
                "base": base,
                "markdown": OFFERED,
                "by_ai_tool": true,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    let id = receipt["id"].as_str().unwrap().to_string();
    assert_eq!(receipt["space"], "everyone");
    // The same offer again is the same offer.
    let (status, again) = offer(&h, &amy.browser(), "everyone", Some(&base), OFFERED).await;
    assert_eq!(
        (status, again["id"].as_str()),
        (StatusCode::OK, Some(id.as_str()))
    );

    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    let change = &waiting[0];
    assert_eq!(change.proposal.id, id);
    assert_eq!(change.space, rulesync_team::SPACE);
    assert_eq!(change.author_name.as_deref(), Some("Amy"));
    assert!(
        !change.by_ai_tool && !change.stale && !change.by_owner,
        "{change:?}"
    );
    assert_eq!(
        change.changes,
        [wenlan_types::team::TeamRuleGroupChange {
            heading: Some("Review".into()),
            before: String::new(),
            after: "- Read the diff twice.".into(),
        }]
    );
    let open = read_rules(&h, &amy.key).await;
    assert_eq!(open.offers.len(), 1);
    assert_eq!(
        open.offers[0].state,
        wenlan_types::team::TeamRulesOfferState::Open
    );
    assert_ne!(open.etag, before.etag, "an offer is news to its member");

    rules::decide_at(h.settings(), &id, true).unwrap();
    let after = read_rules(&h, &amy.key).await;
    let everywhere = &after.scopes[0];
    assert_eq!(everywhere.space, rulesync_team::SPACE);
    assert_eq!(everywhere.markdown, OFFERED);
    assert_ne!(everywhere.revision, base);
    assert_eq!(after.offers.len(), 1);
    assert_eq!(after.offers[0].id, id);
    assert_eq!(
        after.offers[0].state,
        wenlan_types::team::TeamRulesOfferState::Accepted
    );
    assert_ne!(after.etag, open.etag);
}

/// An offer the member's AI tool made is labelled so for the owner.
#[tokio::test]
async fn team_rules_offer_by_an_ai_tool_is_labelled_for_the_owner() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let library = &h.f.state.library.as_ref().unwrap().library;
    let reader = library.reader(&amy.member.id, None).unwrap();
    rulesync_team::member_offer(
        h.settings(),
        &reader,
        &wenlan_types::team::TeamRulesOffer {
            space: rulesync_team::SPACE.into(),
            base: Some(base),
            markdown: OFFERED.into(),
            by_ai_tool: true,
        },
        wenlan_core::shared_space::version::AuthorKind::Ai,
    )
    .unwrap();
    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].author_name.as_deref(), Some("Amy"));
    assert!(waiting[0].by_ai_tool);
    assert!(!waiting[0].by_owner);
}

/// A member given only Roadmap offers there; the team-wide page, a Space
/// they cannot read and a Space that does not exist are refused alike.
#[tokio::test]
async fn team_rules_offer_from_a_space_only_member_reaches_only_their_space() {
    let h = host_with_rules().await;
    h.create_space("Launch").await;
    let bo = h.teammate(
        "Bo",
        &[wenlan_types::team::TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    );
    let base = revision_of(&read_rules(&h, &bo.key).await, "Roadmap");
    let (status, body) = offer(
        &h,
        &bo.browser(),
        "Roadmap",
        Some(&base),
        "- Flags off by default.\n",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let files = files_under(&h.rules_dir());
    let mut refusals = Vec::new();
    for space in ["everyone", "Launch", "Missing"] {
        let (status, body) = offer(&h, &bo.browser(), space, None, "- Anything.\n").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{space}: {body}");
        assert_eq!(body["code"], "not_found", "{space}: {body}");
        refusals.push(body);
    }
    assert!(
        refusals.windows(2).all(|pair| pair[0] == pair[1]),
        "{refusals:?}"
    );
    assert!(!refusals[0].to_string().contains("Launch"));
    assert_eq!(files_under(&h.rules_dir()), files, "nothing was written");
}

/// An offer on a version the page moved on from is refused with the
/// version now, and nothing is written; so is one on no version while the
/// page has rules. Text that is already the Rules, or a key-like line, is
/// refused too.
#[tokio::test]
async fn team_rules_offer_refuses_stale_same_and_key_like_text() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let files = files_under(&h.rules_dir());

    let old = "0".repeat(64);
    for stale in [Some(old.as_str()), None] {
        let (status, body) = offer(&h, &amy.browser(), "everyone", stale, OFFERED).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "stale");
        assert_eq!(body["current_revision"], base.as_str());
        assert!(
            body["error"].as_str().unwrap().contains("Read them again"),
            "{body}"
        );
    }
    let (status, body) = offer(&h, &amy.browser(), "everyone", Some(&base), TEAM_TEXT).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "same_text");
    let key_like = format!("{TEAM_TEXT}\n- {KEY_LIKE}\n");
    let (status, body) = offer(&h, &amy.browser(), "everyone", Some(&base), &key_like).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "looks_like_key");
    assert!(!body.to_string().contains("reset-flow"), "{body}");
    assert_eq!(files_under(&h.rules_dir()), files, "nothing was written");
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
}

/// On a team whose Rules pages have no version yet, an offer on no version
/// makes the page's empty first version, as the owner's first change does.
#[tokio::test]
async fn team_rules_offer_on_a_page_without_rules_needs_no_version() {
    let h = web_host().await;
    let amy = h.teammate("Amy", &[]);
    assert!(read_rules(&h, &amy.key).await.scopes.is_empty());
    let (status, body) = offer(&h, &amy.browser(), "everyone", None, TEAM_TEXT).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(!waiting[0].stale && !waiting[0].by_ai_tool);
    rules::decide_at(h.settings(), body["id"].as_str().unwrap(), true).unwrap();
    assert_eq!(read_rules(&h, &amy.key).await.scopes[0].markdown, TEAM_TEXT);
}

/// Empty text on a page with no Rules yet offers nothing: it is refused as
/// the same text, and the page's empty first version is not made either.
#[tokio::test]
async fn team_rules_empty_offer_on_a_page_without_rules_writes_nothing() {
    let h = web_host().await;
    let amy = h.teammate("Amy", &[]);
    let before = h.rules_dir().exists().then(|| files_under(&h.rules_dir()));
    for text in ["", "  \n"] {
        let (status, body) = offer(&h, &amy.browser(), "everyone", None, text).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text:?}: {body}");
        assert_eq!(body["code"], "same_text", "{text:?}: {body}");
    }
    let after = h.rules_dir().exists().then(|| files_under(&h.rules_dir()));
    assert_eq!(after, before, "nothing was written");
    assert!(read_rules(&h, &amy.key).await.scopes.is_empty());
}

/// Text that fits under the size cap but whose stored offer would not is
/// refused as too large, with what to do, and nothing is written.
#[tokio::test]
async fn team_rules_offer_just_under_the_size_cap_is_refused_as_too_large() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let files = files_under(&h.rules_dir());
    let line = "- Keep each change small.\n";
    let cap = wenlan_core::shared_space::remote::MAX_VERSION_BYTES;
    let markdown = line.repeat((cap - 64) / line.len());
    assert!(markdown.len() <= cap);
    let library = &h.f.state.library.as_ref().unwrap().library;
    let reader = library.reader(&amy.member.id, None).unwrap();
    let refused = rulesync_team::member_offer(
        h.settings(),
        &reader,
        &wenlan_types::team::TeamRulesOffer {
            space: rulesync_team::SPACE.into(),
            base: Some(base),
            markdown,
            by_ai_tool: false,
        },
        wenlan_core::shared_space::version::AuthorKind::Person,
    );
    let Err(rulesync_team::OfferError::Refused(refusal)) = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(
        refusal.code,
        wenlan_types::team::TeamRulesOfferCode::TooLarge
    );
    assert!(
        refusal.error.contains("Make it shorter"),
        "{}",
        refusal.error
    );
    assert_eq!(files_under(&h.rules_dir()), files, "nothing was written");
}

/// A member's newer offer on a page replaces their earlier one still
/// waiting there; another member's offer stays.
#[tokio::test]
async fn team_rules_newer_offer_replaces_the_members_earlier_one() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let bo = h.teammate("Bo", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let (_, first) = offer(&h, &amy.browser(), "everyone", Some(&base), OFFERED).await;
    let (_, others) = offer(&h, &bo.browser(), "everyone", Some(&base), "- Bo's rule.\n").await;
    let (status, second) = offer(
        &h,
        &amy.browser(),
        "everyone",
        Some(&base),
        "- Amy's second try.\n",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_ne!(first["id"], second["id"]);
    let mut waiting: Vec<_> = rules::proposals_at(h.settings())
        .unwrap()
        .into_iter()
        .map(|change| change.proposal.id)
        .collect();
    waiting.sort();
    let mut expected = vec![
        others["id"].as_str().unwrap().to_string(),
        second["id"].as_str().unwrap().to_string(),
    ];
    expected.sort();
    assert_eq!(waiting, expected);
    let mine = read_rules(&h, &amy.key).await.offers;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].id, second["id"].as_str().unwrap());
}

/// A member's own key may offer and take back an offer (as the person, or
/// as their AI tool when it says so); an AI tool's own key cannot, the
/// member key opens no other library write, and a removed member is
/// refused. Nothing is written by a refused request.
#[tokio::test]
async fn team_rules_offer_takes_the_member_key_only() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let files = files_under(&h.rules_dir());

    let (_, tool) = team::issue_tool_key(&h.f.state.team_path, &amy.member.id, "Cursor").unwrap();
    let refused = offer_post(
        &h,
        &Caller::Key(&tool),
        "offers",
        serde_json::json!({ "space": "everyone", "base": base, "markdown": OFFERED }),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    // The refusal names the cause and the person's next step.
    assert_eq!(
        response_text(refused).await,
        "An AI tool's own key cannot offer a change to the team's rules. Offer it yourself, in your terminal: wenlan team rules offer --space NAME FILE"
    );
    // Another library write with the member key: still a person's step.
    let other_write = team_router(h.f.state.clone())
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/team/v1/library/spaces")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {}", amy.key))
                .body(Body::from(r#"{"name":"Launch"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(other_write.status(), StatusCode::FORBIDDEN);
    assert_eq!(files_under(&h.rules_dir()), files);

    // The member's key, as the person.
    let (status, receipt) =
        offer(&h, &Caller::Key(&amy.key), "everyone", Some(&base), OFFERED).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].author_name.as_deref(), Some("Amy"));
    assert!(!waiting[0].by_ai_tool);
    // The tool key cannot take it back; the member key can.
    let id = receipt["id"].as_str().unwrap();
    let (status, _) = withdraw_offer(&h, &Caller::Key(&tool), id).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = withdraw_offer(&h, &Caller::Key(&amy.key), id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());

    // The member's key, on behalf of their AI tool.
    let (status, receipt) = json_reply(
        offer_post(
            &h,
            &Caller::Key(&amy.key),
            "offers",
            serde_json::json!({
                "space": "everyone",
                "base": base,
                "markdown": OFFERED,
                "by_ai_tool": true,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].by_ai_tool);
    let files = files_under(&h.rules_dir());

    team::remove_member(&h.f.state.team_path, &amy.member.id).unwrap();
    let (status, _) = offer(
        &h,
        &Caller::Key(&amy.key),
        "everyone",
        Some(&base),
        "- Later.\n",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = offer(&h, &amy.browser(), "everyone", Some(&base), "- Later.\n").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(files_under(&h.rules_dir()), files);
}

/// A member takes back their own waiting offer; another member's offer,
/// or one already taken back, is not found.
#[tokio::test]
async fn team_rules_offer_is_withdrawn_only_by_its_member() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let bo = h.teammate("Bo", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let (_, receipt) = offer(&h, &amy.browser(), "everyone", Some(&base), OFFERED).await;
    let id = receipt["id"].as_str().unwrap();

    let (status, body) = withdraw_offer(&h, &bo.browser(), id).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "not_found");
    assert_eq!(rules::proposals_at(h.settings()).unwrap().len(), 1);
    let (status, body) = withdraw_offer(&h, &amy.browser(), id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["space"], "everyone");
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
    assert!(read_rules(&h, &amy.key).await.offers.is_empty());
    let (status, _) = withdraw_offer(&h, &amy.browser(), id).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = withdraw_offer(&h, &amy.browser(), "not-an-id").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Once the page moves on, a waiting offer shows stale to the owner and
/// cannot be accepted; the member sees it stale, then set aside.
#[tokio::test]
async fn team_rules_offer_goes_stale_when_the_page_moves_on() {
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let (_, receipt) = offer(&h, &amy.browser(), "everyone", Some(&base), OFFERED).await;
    let id = receipt["id"].as_str().unwrap().to_string();
    let owners = h.propose(rulesync_team::SPACE, "- The owner's own change.\n");
    rules::decide_at(h.settings(), &owners, true).unwrap();

    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].stale, "{waiting:?}");
    assert!(rules::decide_at(h.settings(), &id, true).is_err());
    let state = |rules: wenlan_types::team::TeamMemberRules| rules.offers[0].state;
    assert_eq!(
        state(read_rules(&h, &amy.key).await),
        wenlan_types::team::TeamRulesOfferState::Stale
    );
    rules::decide_at(h.settings(), &id, false).unwrap();
    assert_eq!(
        state(read_rules(&h, &amy.key).await),
        wenlan_types::team::TeamRulesOfferState::NotNow
    );
}

/// The team listener on a real address, as a teammate's computer reaches
/// it.
async fn listening(h: &Host) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = team_router(h.f.state.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

/// How a request reaches a teammate's own daemon.
#[derive(Clone, Copy, Debug)]
enum LocalCaller {
    Person,
    /// The AI-tool server's marker (`wenlan-mcp`).
    AiTool,
    /// A terminal that named an AI tool.
    Agent,
}

async fn local_post(
    app: &crate::router::AppRouter,
    caller: LocalCaller,
    path: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    use wenlan_types::requests::{
        CALLER_HEADER, MCP_CALLER_VALUE, PERSON_CALLER_VALUE, PERSON_KEY_HEADER,
    };
    let request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    let request = match caller {
        LocalCaller::Person => request
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key()),
        LocalCaller::AiTool => request.header(CALLER_HEADER, MCP_CALLER_VALUE),
        LocalCaller::Agent => request.header("x-agent-name", "codex"),
    };
    json_reply(
        app.clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap(),
    )
    .await
}

/// UX-RULE-SHARE-5: a teammate's own daemon offers a change through the
/// team server with the member key: the person's request goes as the
/// person, an AI tool's as their AI tool. An offer can be taken back, and an
/// out-of-date one comes back with the page's text now; the owner still
/// decides every offer.
#[tokio::test]
async fn ux_rule_share_5_a_teammates_daemon_offers_as_the_person_or_their_ai_tool() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::ux_rule_share_5_a_teammates_daemon_offers_as_the_person_or_their_ai_tool",
        &[],
        scratch.path(),
    ) {
        return;
    }
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let url = listening(&h).await;
    // Amy's computer is on the team, and has received its Rules.
    let settings = wenlan_core::shared_space::settings_path();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let me = wenlan_types::team::TeamMe {
        member_id: amy.member.id.clone(),
        name: "Amy".into(),
        spaces: Vec::new(),
        library_spaces: Vec::new(),
        library_access: None,
        app_read_only: None,
        has_write_grant: None,
        team: Some(wenlan_types::team::TeamInfo {
            id: "fixture-team".into(),
            name: Some("Acme".into()),
        }),
        role: wenlan_types::team::TeamRole::Member,
        admin: false,
        signed_in_with: None,
        accounts: Vec::new(),
    };
    wenlan_core::shared_space::remember_membership(&settings, &url, &amy.key, &me).unwrap();
    wenlan_core::shared_space::keep_received_for_test(
        &settings,
        &url,
        &amy.key,
        &amy.member.id,
        read_rules(&h, &amy.key).await,
    )
    .unwrap();
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    )));

    // The person's own request.
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/offer",
        serde_json::json!({ "space": "everyone", "markdown": OFFERED }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["outcome"], "sent", "{answer}");
    assert_eq!(answer["by_ai_tool"], false);
    assert_eq!(answer["team"], "Acme");
    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].author_name.as_deref(), Some("Amy"));
    assert!(!waiting[0].by_ai_tool && !waiting[0].stale);

    // An AI tool is not refused: its offer goes as Amy's AI tool, and
    // replaces her earlier one on the page.
    for (caller, markdown) in [
        (LocalCaller::Agent, "- The agent's draft.\n"),
        (LocalCaller::AiTool, "- The AI tool's draft.\n"),
    ] {
        let (status, answer) = local_post(
            &app,
            caller,
            "/api/team/rules/offer",
            serde_json::json!({ "space": "Everywhere", "markdown": markdown }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{caller:?}: {answer}");
        assert_eq!(answer["by_ai_tool"], true, "{caller:?}: {answer}");
        let waiting = rules::proposals_at(h.settings()).unwrap();
        assert_eq!(waiting.len(), 1, "{waiting:?}");
        assert!(waiting[0].by_ai_tool);
        assert_eq!(waiting[0].proposal.markdown, markdown);
    }
    let id = rules::proposals_at(h.settings()).unwrap()[0]
        .proposal
        .id
        .clone();
    // Amy's list on her computer shows the offer waiting.
    let received =
        wenlan_core::shared_space::received_rules_at(&settings, &Default::default()).unwrap();
    assert_eq!(received.teams[0].offers.len(), 1);
    assert_eq!(received.teams[0].offers[0].id, id);
    assert_eq!(
        received.teams[0].offers[0].state,
        wenlan_types::team::TeamRulesOfferState::Open
    );

    // Taken back.
    let (status, answer) = local_post(
        &app,
        LocalCaller::AiTool,
        &format!("/api/team/rules/offer/{id}/withdraw"),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["outcome"], "withdrawn", "{answer}");
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());

    // The owner changes the page; Amy's next offer, on the version she
    // received, is out of date and comes back with the text now.
    let owners = h.propose(rulesync_team::SPACE, "- The owner's own change.\n");
    rules::decide_at(h.settings(), &owners, true).unwrap();
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/offer",
        serde_json::json!({ "space": "everyone", "markdown": OFFERED }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["outcome"], "refused", "{answer}");
    assert_eq!(answer["code"], "stale", "{answer}");
    assert_eq!(answer["current_markdown"], "- The owner's own change.\n");
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
    // Redrafted on the text now, it goes.
    let (_, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/offer",
        serde_json::json!({ "space": "everyone", "markdown": OFFERED }),
    )
    .await;
    assert_eq!(answer["outcome"], "sent", "{answer}");

    // Amy's computer also hosts a team of its own, "Home": it still offers
    // to Acme, and only an offer to Home is pointed to propose.
    let team_file = settings.with_file_name(wenlan_core::team::TEAM_FILE);
    wenlan_core::team::ensure_owner(&team_file, "Amy").unwrap();
    wenlan_core::team::rename_team(&team_file, "Home").unwrap();
    for team in [None, Some("Acme")] {
        let mut body =
            serde_json::json!({ "space": "everyone", "markdown": "- From a host too.\n" });
        if let Some(team) = team {
            body["team"] = team.into();
        }
        let (status, answer) =
            local_post(&app, LocalCaller::AiTool, "/api/team/rules/offer", body).await;
        assert_eq!(status, StatusCode::OK, "{team:?}: {answer}");
        assert_eq!(answer["outcome"], "sent", "{team:?}: {answer}");
        assert_eq!(answer["team"], "Acme");
    }
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/offer",
        serde_json::json!({ "team": "Home", "space": "everyone", "markdown": OFFERED }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(
        answer["error"],
        wenlan_core::shared_space::OFFER_ON_THE_HOST,
        "{answer}"
    );
    let waiting = rules::proposals_at(h.settings()).unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].proposal.markdown, "- From a host too.\n");
}

/// UX-RULE-SHARE-7: on an admin's own computer, the person sees the
/// changes waiting on the team's Rules (with the team's name) and decides
/// them through their own daemon, which sends the member key only after it
/// checked the person; an AI tool is refused before anything is sent. The
/// same route on a computer on no team still answers as it always did.
#[tokio::test]
async fn ux_rule_share_7_an_admins_daemon_decides_as_the_person() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::ux_rule_share_7_an_admins_daemon_decides_as_the_person",
        &[],
        scratch.path(),
    ) {
        return;
    }
    let h = host_with_rules().await;
    let amy = h.teammate("Amy", &[]);
    let bo = h.teammate("Bo", &[]);
    let url = listening(&h).await;
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    )));
    // A computer on no team: the answer it always gave, never a 500.
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/proposals",
        serde_json::json!({}),
    )
    .await;
    assert!(status.is_client_error(), "{status}: {answer}");

    // Bo's computer is on the team; the owner made Bo an admin.
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let (_, receipt) = offer(&h, &Caller::Key(&amy.key), "everyone", Some(&base), OFFERED).await;
    let id = receipt["id"].as_str().unwrap().to_string();
    let settings = wenlan_core::shared_space::settings_path();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let me = |admin: bool| wenlan_types::team::TeamMe {
        member_id: bo.member.id.clone(),
        name: "Bo".into(),
        spaces: Vec::new(),
        library_spaces: Vec::new(),
        library_access: None,
        app_read_only: None,
        has_write_grant: None,
        team: Some(wenlan_types::team::TeamInfo {
            id: "fixture-team".into(),
            name: Some("Acme".into()),
        }),
        role: wenlan_types::team::TeamRole::Member,
        admin,
        signed_in_with: None,
        accounts: Vec::new(),
    };
    // Not an admin here yet: nothing is asked of the team server.
    wenlan_core::shared_space::remember_membership(&settings, &url, &bo.key, &me(false)).unwrap();
    let (status, _) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/proposals",
        serde_json::json!({}),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    // The flag here says admin, the server does not yet: no changes shown.
    wenlan_core::shared_space::remember_membership(&settings, &url, &bo.key, &me(true)).unwrap();
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/proposals",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, serde_json::json!([]));
    team::set_admin(&h.f.state.team_path, &bo.member.id, true).unwrap();

    // An AI tool, or a terminal that named one, is refused here.
    for caller in [LocalCaller::AiTool, LocalCaller::Agent] {
        for (path, body) in [
            (
                "/api/team/rules/proposals".to_string(),
                serde_json::json!({}),
            ),
            (
                format!("/api/team/rules/proposals/{id}/decision"),
                serde_json::json!({ "accept": true }),
            ),
        ] {
            let (status, answer) = local_post(&app, caller, &path, body).await;
            assert!(status.is_client_error(), "{caller:?} {path}: {answer}");
        }
    }
    assert_eq!(rules::proposals_at(h.settings()).unwrap().len(), 1);

    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/proposals",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer[0]["id"], id.as_str(), "{answer}");
    assert_eq!(answer[0]["team"], "Acme");
    assert_eq!(answer[0]["author_name"], "Amy");

    // An unknown ID is not found; the real one is accepted, as Bo.
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        &format!("/api/team/rules/proposals/{}/decision", "0".repeat(64)),
        serde_json::json!({ "accept": true }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        &format!("/api/team/rules/proposals/{id}/decision"),
        serde_json::json!({ "accept": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");
    assert_eq!(answer["space"], rulesync_team::SPACE);
    assert!(rules::proposals_at(h.settings()).unwrap().is_empty());
    assert_eq!(read_rules(&h, &amy.key).await.scopes[0].markdown, OFFERED);
    // Decided, it no longer waits on any team, so deciding it again finds
    // nothing: the ID goes only to a team that lists it.
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        &format!("/api/team/rules/proposals/{id}/decision"),
        serde_json::json!({ "accept": false }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
}

/// The member key's library writes: the offer paths, a decision, a lock
/// and an unlock, by POST, and no other path or key.
#[test]
fn only_the_offer_decision_and_lock_paths_open_to_a_member_key() {
    use team::CredentialKind::{BrowserSession, LegacyKey, ToolKey};
    let offers = "/team/v1/library/rules/offers";
    let withdraw = "/team/v1/library/rules/offers/abc/withdraw";
    // UX-SKILL-SHARE-4: the skill offer paths, the same way.
    let skill_offers = "/team/v1/library/skills/offers";
    let skill_withdraw = "/team/v1/library/skills/offers/abc/withdraw";
    assert!(member_key_may_write(LegacyKey, &Method::POST, skill_offers));
    assert!(member_key_may_write(
        LegacyKey,
        &Method::POST,
        skill_withdraw
    ));
    for (kind, method, path) in [
        (ToolKey, Method::POST, skill_offers),
        (ToolKey, Method::POST, skill_withdraw),
        (BrowserSession, Method::POST, skill_offers),
        (LegacyKey, Method::PUT, skill_offers),
        (LegacyKey, Method::DELETE, skill_withdraw),
        (LegacyKey, Method::POST, "/team/v1/library/skills/offers/"),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/skills/offers//withdraw",
        ),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/skills/offers/a/b/withdraw",
        ),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/skills/offers/abc",
        ),
        (LegacyKey, Method::POST, "/team/v1/library/skills"),
        (LegacyKey, Method::POST, "/team/v1/library/skills/share"),
    ] {
        assert!(
            !member_key_may_write(kind, &method, path),
            "{kind:?} {method} {path}"
        );
    }
    let decision = "/team/v1/library/rules/review/abc/decision";
    let lock = "/team/v1/library/rules/locks";
    let unlock = "/team/v1/library/rules/unlock";
    for path in [offers, withdraw, decision, lock, unlock] {
        assert!(
            member_key_may_write(LegacyKey, &Method::POST, path),
            "{path}"
        );
    }
    for (kind, method, path) in [
        (ToolKey, Method::POST, offers),
        (ToolKey, Method::POST, withdraw),
        (ToolKey, Method::POST, decision),
        (ToolKey, Method::POST, lock),
        (ToolKey, Method::POST, unlock),
        (LegacyKey, Method::PUT, lock),
        (LegacyKey, Method::DELETE, unlock),
        (LegacyKey, Method::POST, "/team/v1/library/rules/locks/abc"),
        (LegacyKey, Method::POST, "/team/v1/library/rules/unlock/abc"),
        (LegacyKey, Method::POST, "/team/v1/library/rules/lock"),
        (BrowserSession, Method::POST, offers),
        (BrowserSession, Method::POST, decision),
        (LegacyKey, Method::PUT, offers),
        (LegacyKey, Method::DELETE, withdraw),
        (LegacyKey, Method::PUT, decision),
        (LegacyKey, Method::POST, "/team/v1/library/rules/review"),
        (LegacyKey, Method::POST, "/team/v1/library/rules/review/abc"),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/rules/review//decision",
        ),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/rules/review/a/b/decision",
        ),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/rules/review/abc/decisions",
        ),
        (LegacyKey, Method::POST, "/team/v1/library/rules/offers/"),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/rules/offers//withdraw",
        ),
        (
            LegacyKey,
            Method::POST,
            "/team/v1/library/rules/offers/a/b/withdraw",
        ),
        (LegacyKey, Method::POST, "/team/v1/library/rules/offers/abc"),
        (LegacyKey, Method::POST, "/team/v1/library/publish"),
        (LegacyKey, Method::POST, "/team/v1/library/spaces"),
        (LegacyKey, Method::POST, "/team/v1/library/rules"),
    ] {
        assert!(
            !member_key_may_write(kind, &method, path),
            "{kind:?} {method} {path}"
        );
    }
}

// ── The owner or an admin decides offers from their own computer ───────

/// `GET /team/v1/library/rules/review` with `key`.
async fn review_get(h: &Host, key: &str) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method(Method::GET)
        .uri("/team/v1/library/rules/review")
        .header(header::AUTHORIZATION, format!("Bearer {key}"));
    json_reply(
        team_router(h.f.state.clone())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await
}

/// `POST /team/v1/library/rules/review/{id}/decision` as `caller`.
async fn review_decide(
    h: &Host,
    caller: &Caller<'_>,
    id: &str,
    accept: bool,
) -> (StatusCode, serde_json::Value) {
    json_reply(
        offer_post(
            h,
            caller,
            &format!("review/{id}/decision"),
            serde_json::json!({ "accept": accept }),
        )
        .await,
    )
    .await
}

/// UX-RULE-SHARE-6, UX-RULE-SHARE-7: on the team server, the owner and an
/// admin see the changes waiting on the Rules pages they may read and
/// decide them, recorded as theirs; a plain member, an AI tool's own key, a
/// removed admin and a page the admin may not read are refused. An admin
/// may accept their own offer.
#[tokio::test]
async fn ux_rule_share_7_an_admin_decides_offers_on_the_team_server() {
    const HIDDEN_TEXT: &str = "- Only the inner circle reads this.";
    let h = host_with_rules().await;
    h.create_with("Hidden", true).await.unwrap();
    let hidden = h.propose("Hidden", HIDDEN_TEXT);
    let amy = h.teammate("Amy", &[]);
    let bo = h.teammate("Bo", &[]);
    team::set_admin(&h.f.state.team_path, &bo.member.id, true).unwrap();
    let (_, bo_tool) = team::issue_tool_key(&h.f.state.team_path, &bo.member.id, "Cursor").unwrap();
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let (status, receipt) =
        offer(&h, &Caller::Key(&amy.key), "everyone", Some(&base), OFFERED).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    let id = receipt["id"].as_str().unwrap().to_string();

    // A plain member and an AI tool's own key see nothing and decide nothing.
    let (status, refused) = review_get(&h, &amy.key).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"], library::NOT_GOVERNOR);
    let (status, refused) = review_decide(&h, &Caller::Key(&amy.key), &id, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    for (status, refused) in [
        review_get(&h, &bo_tool).await,
        review_decide(&h, &Caller::Key(&bo_tool), &id, true).await,
    ] {
        assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    }

    // The admin sees Amy's offer, not the change on a Space they may not read.
    let (status, list) = review_get(&h, &bo.key).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let list: Vec<wenlan_types::team::TeamRulesHostProposal> =
        serde_json::from_value(list).unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0].proposal.id, id);
    assert_eq!(list[0].author_name.as_deref(), Some("Amy"));
    assert!(!list[0].by_owner && !list[0].stale);
    let (status, refused) = review_decide(&h, &Caller::Key(&bo.key), &hidden, true).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert_eq!(
        rules::proposals_at(h.settings()).unwrap().len(),
        2,
        "nothing was decided"
    );

    // Accepted by the admin, recorded as theirs; Amy's next read has it.
    let (status, decided) = review_decide(&h, &Caller::Key(&bo.key), &id, true).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["accepted"], true);
    assert_eq!(decided["space"], rulesync_team::SPACE);
    let after = read_rules(&h, &amy.key).await;
    assert_eq!(after.scopes[0].markdown, OFFERED, "{:?}", after.scopes);
    assert!(
        files_under(&h.rules_dir())
            .keys()
            .any(|path| path.to_string_lossy().contains(&bo.member.id)),
        "the accepted version is the admin's"
    );
    let (status, again) = review_decide(&h, &Caller::Key(&bo.key), &id, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");

    // An admin may accept their own offer (as the owner may their own).
    let base = revision_of(&after, rulesync_team::SPACE);
    let (_, own) = offer(
        &h,
        &Caller::Key(&bo.key),
        "everyone",
        Some(&base),
        "- Bo's own rule.\n",
    )
    .await;
    let own = own["id"].as_str().unwrap().to_string();
    let (_, list) = review_get(&h, &bo.key).await;
    let mine = list
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["id"] == own.as_str())
        .unwrap();
    assert_eq!(mine["by_owner"], true, "the admin's own change: {mine}");
    // A browser must have signed in within the last few minutes.
    let stale_session = h.f.state.sessions.create(&bo.member.id).unwrap();
    let (status, refused) = review_decide(&h, &Caller::Session(&stale_session), &own, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        refused["error"].as_str().unwrap().contains("sign in again"),
        "{refused}"
    );
    let (status, decided) = review_decide(&h, &bo.browser(), &own, true).await;
    assert_eq!(status, StatusCode::OK, "{decided}");

    // The owner decides on every page, the Space the admin may not read too.
    let (_, owner_key) = team::owner_key(&h.f.state.team_path, "Owner").unwrap();
    let (status, list) = review_get(&h, &owner_key).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    let (status, decided) = review_decide(&h, &Caller::Key(&owner_key), &hidden, true).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["space"], "Hidden");

    // Admin taken back: refused again.
    team::set_admin(&h.f.state.team_path, &bo.member.id, false).unwrap();
    let (status, _) = review_get(&h, &bo.key).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[path = "team_skills_share_test.rs"]
mod skills_share;

#[path = "team_rule_locks_test.rs"]
mod locks;
