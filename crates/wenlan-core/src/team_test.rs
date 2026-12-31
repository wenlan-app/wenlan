// SPDX-License-Identifier: Apache-2.0
use super::*;

fn access(space: &str, access: TeamAccess) -> TeamSpaceAccess {
    TeamSpaceAccess {
        space: space.into(),
        access,
        id: None,
    }
}

#[test]
fn ux_team_1_questions_use_visible_names_and_show_the_end_of_inherited_access() {
    use wenlan_types::team::TeamChange;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let owner = ensure_owner(&path, "Owner").unwrap();
    rename_team(&path, "Acme").unwrap();
    let library = crate::team_library::Library::new(path.clone(), false);
    library.create_group(&owner.id, "Design", true).unwrap();
    set_everyone(&path, "Design", Some(TeamAccess::Read)).unwrap();
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    set_library_access(&path, &owner.id, &amy.id, None).unwrap();
    let change = || TeamChange::ChangeSpaces {
        person: "Amy".into(),
        spaces: vec![access("Design", TeamAccess::Read)],
    };
    let plan = TeamChangePlan::prepare(&path, change(), None).unwrap();
    assert!(plan
        .lines
        .join(" ")
        .contains("No future access from the team"));
    plan.apply(&path).unwrap();
    set_everyone(&path, "Sales", Some(TeamAccess::Read)).unwrap();
    assert_eq!(
        member_by_id(&path, &amy.id)
            .unwrap()
            .unwrap()
            .access("Sales"),
        None
    );
    add_member(&path, "A\u{feff}my", &[]).unwrap();
    assert!(TeamChangePlan::prepare(&path, change(), None).is_err());
    for name in ["Éva", "E\u{301}va"] {
        add_member(&path, name, &[]).unwrap();
    }
    for person in ["éva", "A\u{feff}my"] {
        assert!(TeamChangePlan::prepare(
            &path,
            TeamChange::Remove {
                person: person.into()
            },
            None
        )
        .is_err());
    }
    for name in ["Café", "Cafe\u{301}"] {
        library.create_group(&owner.id, name, true).unwrap();
    }
    let ambiguous = TeamChange::Invite {
        person: "Bo".into(),
        spaces: vec![
            access("Café", TeamAccess::Read),
            access("Cafe\u{301}", TeamAccess::Write),
        ],
    };
    let result = TeamChangePlan::prepare(&path, ambiguous, Some("https://team.example.com".into()));
    assert!(
        matches!(result, Err(WenlanError::Validation(message)) if message.contains("Two Spaces"))
    );
    let unshared = TeamChange::Invite {
        person: "Bo".into(),
        spaces: vec![access("Diary", TeamAccess::Read)],
    };
    let result = TeamChangePlan::prepare(&path, unshared, Some("https://team.example.com".into()));
    assert!(
        matches!(result, Err(WenlanError::Validation(message)) if message.contains("called “Diary”") && !message.contains("People"))
    );
    let remove = |person: &str| {
        TeamChangePlan::prepare(
            &path,
            TeamChange::Remove {
                person: person.into(),
            },
            None,
        )
    };
    let read = TeamAccess::Read;
    invite_with_key(&path, "Bo", &[access("Design", read)]).unwrap();
    invite_with_key(&path, "Cy", &[access("Café", read)]).unwrap();
    invite_with_key(&path, "Dee", &[access("Old", read), access("OLD", read)]).unwrap();
    assert!(remove("Bo").is_ok());
    for person in ["Cy", "Dee"] {
        assert!(
            matches!(remove(person), Err(WenlanError::Validation(message)) if message.contains("Two Spaces"))
        );
    }
}

#[test]
fn ux_team_1_the_shown_address_and_join_link_use_the_same_ascii_url() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    ensure_owner(&path, "Owner").unwrap();
    rename_team(&path, "Acme").unwrap();
    let change = wenlan_types::team::TeamChange::Invite {
        person: "Amy".into(),
        spaces: vec![],
    };
    let plan = TeamChangePlan::prepare(&path, change, Some("https://münchen.example/設計".into()))
        .unwrap();
    let address = "https://xn--mnchen-3ya.example/%E8%A8%AD%E8%A8%88";
    assert!(plan.lines.contains(&format!("Link for {address}.")));
    let link = plan.apply(&path).unwrap().0.link.unwrap();
    assert!(link.is_ascii());
    let (url, key) = wenlan_types::team::split_join_code(&link).unwrap();
    assert_eq!(url, address);
    assert_eq!(authenticate(&path, &key).unwrap().unwrap().name, "Amy");
}

#[test]
fn a_key_finds_its_member_until_they_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, amy_key) = add_member(&path, "Amy", &[access("Design", TeamAccess::Write)]).unwrap();
    let (bo, bo_key) = add_member(&path, " Bo ", &[access("Design", TeamAccess::Read)]).unwrap();
    assert_eq!(bo.name, "Bo");
    assert!(wenlan_types::team::is_team_key(&amy_key));

    let found = authenticate(&path, &amy_key).unwrap().unwrap();
    assert_eq!(found.id, amy.id);
    assert_eq!(found.access("Design"), Some(TeamAccess::Write));
    assert_eq!(found.access("Other"), None);
    assert_eq!(
        authenticate(&path, &bo_key)
            .unwrap()
            .unwrap()
            .access("Design"),
        Some(TeamAccess::Read)
    );
    assert!(authenticate(&path, &new_key()).unwrap().is_none());
    assert!(authenticate(&path, "not a key").unwrap().is_none());

    // The file keeps only hashes.
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(&amy_key));

    remove_member(&path, &amy.id).unwrap();
    assert!(authenticate(&path, &amy_key).unwrap().is_none());
    let listed = read_team(&path).unwrap();
    assert!(listed
        .members
        .iter()
        .any(|m| m.id == amy.id && m.removed_at.is_some()));
    assert!(update_member(&path, &amy.id, Some("Amy 2"), None, false).is_err());
}

#[test]
fn a_new_key_replaces_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, old) = add_member(&path, "Amy", &[]).unwrap();
    let (_, new) = new_member_key(&path, &amy.id).unwrap();
    assert!(authenticate(&path, &old).unwrap().is_none());
    assert_eq!(authenticate(&path, &new).unwrap().unwrap().id, amy.id);
    let changed = update_member(
        &path,
        &amy.id,
        Some("Amy Chen"),
        Some(&[access("Plans", TeamAccess::Write)]),
        false,
    )
    .unwrap();
    assert_eq!(changed.name, "Amy Chen");
    assert_eq!(changed.access("Plans"), Some(TeamAccess::Write));
    // Adding one Space leaves the team-wide access of the plain invite, and
    // the owner's list shows it.
    assert_eq!(changed.to_wire().library_access, Some(TeamAccess::Read));
    // A list that is all they can use ends it, until it is granted again.
    let only = Some(&[access("Plans", TeamAccess::Read)][..]);
    let limited = update_member(&path, &amy.id, None, only, true).unwrap();
    assert_eq!(limited.library_access(), None);
    assert_eq!(limited.to_wire().library_access, None);
    let owner = ensure_owner(&path, "Owner").unwrap();
    set_library_access(&path, &owner.id, &amy.id, Some(TeamAccess::Read)).unwrap();
    let granted = read_team(&path).unwrap();
    let granted = granted.members.iter().find(|m| m.id == amy.id).unwrap();
    assert_eq!(granted.library_access(), Some(TeamAccess::Read));
    // An admin works across the whole team: refused, and nothing changes.
    set_admin(&path, &amy.id, true).unwrap();
    let refused = update_member(&path, &amy.id, Some("Amy 3"), only, true).unwrap_err();
    assert!(refused.to_string().contains("Take admin away first"));
    let kept = member_by_id(&path, &amy.id).unwrap().unwrap();
    assert!(kept.is_admin() && kept.name == "Amy Chen" && kept.library_access().is_some());
    assert!(add_member(&path, "  ", &[]).is_err());
}

#[test]
fn only_version_files_and_space_json_are_served() {
    let folder = Path::new("/srv/team/space");
    assert_eq!(
        served_path(folder, "space.json"),
        Some(folder.join("space.json"))
    );
    let sha = "a".repeat(64);
    assert!(served_path(folder, &format!("members/m1/pages/p1/{sha}.md")).is_some());
    assert!(served_path(folder, &format!("members/m1/pages/p1/{sha}.wlv")).is_some());
    for bad in [
        "../team.json",
        "members/../../x/pages/p/a.md",
        &format!("members/m1/pages/p1/{sha}.txt"),
        &format!("members/m1/other/p1/{sha}.md"),
        "shared-spaces.json",
    ] {
        assert!(served_path(folder, bad).is_none(), "{bad}");
    }
}

#[test]
fn member_snapshot_must_match_the_current_page_stay() {
    use crate::shared_space::version;
    use crate::store::format::page::{PageFile, PageKind};

    let page_id = "shared-page";
    let mut page = PageFile::new("Shared", "Current body.");
    page.id = Some(page_id.into());
    page.kind = PageKind::Page;
    let meta = version::VersionMeta {
        parent: None,
        merged: Vec::new(),
        body_digest: version::body_digest(&page.body),
        author: version::Author {
            member: "member-a".into(),
            kind: version::AuthorKind::Person,
            agent: None,
        },
        ts: "2026-11-20T00:00:00Z".into(),
        archived: false,
        imported: false,
        locked: false,
        proposal: false,
        decides: None,
        device: None,
        stay: Some("stay-current".into()),
    };
    let bytes = crate::member_view::MemberSnapshot::new(
        &page,
        &meta,
        &std::collections::HashMap::from([(page_id.into(), "Shared".into())]),
    )
    .render()
    .into_bytes();
    let name = version::version_file_name(&version::sha256_hex(&bytes));
    let mut pages = SharedFolderPages::default();
    pages.shared.insert(page_id.into(), "Shared".into());
    pages.stays.insert(page_id.into(), "stay-current".into());
    pages.authorized.insert(
        page_id.into(),
        std::collections::HashSet::from([version::version_sha(&name).unwrap().to_string()]),
    );

    assert!(can_serve_version(page_id, &name, &bytes, &pages));
    pages.authorized.clear();
    assert!(!can_serve_version(page_id, &name, &bytes, &pages));
    pages.authorized.insert(
        page_id.into(),
        std::collections::HashSet::from([version::version_sha(&name).unwrap().to_string()]),
    );
    pages
        .stays
        .insert(page_id.into(), "stay-after-reentry".into());
    assert!(!can_serve_version(page_id, &name, &bytes, &pages));

    // A legacy snapshot is not guessed into a new stay, even if its body is
    // otherwise a valid member projection.
    let mut legacy_meta = meta;
    legacy_meta.stay = None;
    let legacy = version::render(&page, &legacy_meta).into_bytes();
    let legacy_name = version::version_file_name(&version::sha256_hex(&legacy));
    assert!(!can_serve_version(page_id, &legacy_name, &legacy, &pages));
}

#[test]
fn members_of_a_space_are_listed_in_its_space_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let folder = dir.path().join("space");
    let host = SpaceMember {
        id: "host".into(),
        name: "Server".into(),
    };
    shared_space::ensure_space_file(&folder, &Scope::Space("Design".into()), "Design", &host)
        .unwrap();
    let (amy, _) = add_member(&path, "Amy", &[access("Design", TeamAccess::Write)]).unwrap();
    add_member(&path, "Cy", &[access("Other", TeamAccess::Write)]).unwrap();
    let members = read_team(&path).unwrap().members;
    list_members_in_space_file(&folder, "Design", &members).unwrap();
    let file = shared_space::read_space_file(&folder).unwrap().unwrap();
    let names: Vec<&str> = file.members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Server", "Amy"]);
    assert_eq!(file.members[1].id, amy.id);
    assert_eq!(
        list_folder_files(&folder, &SharedFolderPages::default()),
        ["space.json"]
    );
}

#[test]
fn a_space_for_everyone_reaches_every_member_now_and_later() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (_, amy_key) = add_member(&path, "Amy", &[access("Design", TeamAccess::Write)]).unwrap();
    let (_, bo_key) = add_member(&path, "Bo", &[access("Handbook", TeamAccess::Write)]).unwrap();
    set_everyone(&path, "Handbook", Some(TeamAccess::Read)).unwrap();
    let (cy, cy_key) = add_member(&path, "Cy", &[]).unwrap();
    assert_eq!(cy.access("Handbook"), Some(TeamAccess::Read));

    let amy = authenticate(&path, &amy_key).unwrap().unwrap();
    assert_eq!(amy.access("Handbook"), Some(TeamAccess::Read));
    assert_eq!(amy.me(&[]).spaces.len(), 2);
    // A member's own entry wins over everyone's.
    let bo = authenticate(&path, &bo_key).unwrap().unwrap();
    assert_eq!(bo.access("Handbook"), Some(TeamAccess::Write));
    // Only their own Spaces are written as theirs.
    assert!(amy
        .to_wire()
        .spaces
        .iter()
        .all(|entry| entry.space == "Design"));
    assert_eq!(
        authenticate(&path, &cy_key)
            .unwrap()
            .unwrap()
            .access("Handbook"),
        Some(TeamAccess::Read)
    );

    set_everyone(&path, "Handbook", None).unwrap();
    assert_eq!(
        authenticate(&path, &amy_key)
            .unwrap()
            .unwrap()
            .access("Handbook"),
        None
    );
    assert_eq!(
        authenticate(&path, &bo_key)
            .unwrap()
            .unwrap()
            .access("Handbook"),
        Some(TeamAccess::Write)
    );
}

#[test]
fn the_team_has_one_id_and_the_name_its_owner_gave_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    assert_eq!(read_team(&path).unwrap().info(), None);
    let info = team_info(&path).unwrap();
    assert_eq!(info.name, None);
    // The id is kept: asked again, or after the team is named, it is the same.
    assert_eq!(team_info(&path).unwrap().id, info.id);
    let named = rename_team(&path, "  Acme ").unwrap();
    assert_eq!(named.id, info.id);
    assert_eq!(named.name.as_deref(), Some("Acme"));
    assert!(rename_team(&path, " ").is_err());

    // Every member's Wenlan learns the team from who they are.
    let (_, key) = add_member(&path, "Amy", &[]).unwrap();
    let me = authenticate(&path, &key).unwrap().unwrap().me(&[]);
    assert_eq!(me.team, Some(named));
    assert_eq!(me.role, TeamRole::Member);
}

#[test]
fn a_server_nobody_sits_at_has_one_owner_who_can_edit_every_hosted_space() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    assert!(!has_owner(&path).unwrap());
    let (owner, first) = owner_key(&path, "Owner").unwrap();
    assert_eq!(owner.role, TeamRole::Owner);
    assert!(has_owner(&path).unwrap());

    let found = authenticate(&path, &first).unwrap().unwrap();
    assert_eq!(found.access("Product"), Some(TeamAccess::Write));
    let me = found.me(&[
        ("Product".to_string(), PathBuf::from("/x/team-spaces/0a1b")),
        ("Design".to_string(), PathBuf::from("/x/team-spaces/2c3d")),
    ]);
    assert_eq!(me.role, TeamRole::Owner);
    // A hosted Space carries its folder's id, which a rename keeps.
    let with_id = |space: &str, id: &str| TeamSpaceAccess {
        id: Some(id.to_string()),
        ..access(space, TeamAccess::Write)
    };
    assert_eq!(
        me.spaces,
        vec![with_id("Design", "2c3d"), with_id("Product", "0a1b")]
    );

    // A new owner link is the same owner with a new key; the old one stops.
    let (again, second) = owner_key(&path, "Someone else").unwrap();
    assert_eq!(again.id, owner.id);
    assert_eq!(read_team(&path).unwrap().members.len(), 1);
    assert!(authenticate(&path, &first).unwrap().is_none());
    assert!(authenticate(&path, &second).unwrap().is_some());

    // The owner is never removed.
    assert!(remove_member(&path, &owner.id).is_err());
    assert!(authenticate(&path, &second).unwrap().is_some());

    // A key the owner's own Wenlan made, given to the server by its SHA-256
    // only, is the same owner's; the earlier key stops.
    let made_by_owner = format!("wlt_{}", "b2".repeat(32));
    let hash = key_sha256(&made_by_owner);
    assert!(is_key_sha256(&hash));
    assert!(!is_owner_hash(&path, &hash).unwrap());
    let same = set_owner_hash(&path, "Owner", &hash).unwrap();
    assert_eq!(same.id, owner.id);
    assert!(is_owner_hash(&path, &hash).unwrap());
    assert!(authenticate(&path, &made_by_owner).unwrap().is_some());
    assert!(authenticate(&path, &second).unwrap().is_none());
    // The key itself, or anything but a hash, is refused.
    assert!(set_owner_hash(&path, "Owner", &made_by_owner).is_err());
    assert!(set_owner_hash(&path, "Owner", &hash.to_uppercase()).is_err());
}

#[test]
fn a_space_that_stops_being_hosted_takes_its_access_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (bob, key) = add_member(&path, "Bob", &[access("Finance", TeamAccess::Read)]).unwrap();
    set_everyone(&path, "Finance", Some(TeamAccess::Write)).unwrap();
    let found = authenticate(&path, &key).unwrap().unwrap();
    assert_eq!(found.access("Finance"), Some(TeamAccess::Read));

    forget_space_access(&path, "Finance").unwrap();
    // A new "Finance" later is not open to Bob because the old one was.
    let found = authenticate(&path, &key).unwrap().unwrap();
    assert_eq!(found.id, bob.id);
    assert_eq!(found.access("Finance"), None);
    // Nothing to forget, or no team file at all: nothing happens.
    forget_space_access(&path, "Finance").unwrap();
    forget_space_access(&dir.path().join("none.json"), "Finance").unwrap();
    assert!(!dir.path().join("none.json").exists());
}

#[test]
fn a_space_name_the_team_uses_is_taken_in_any_letter_case() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    assert!(!space_name_in_use(&path, "Finance", "Money").unwrap());
    let owner = ensure_owner(&path, "Owner").unwrap();
    add_member(&path, "Bob", &[access("Finance", TeamAccess::Read)]).unwrap();
    set_everyone(&path, "Handbook", Some(TeamAccess::Read)).unwrap();
    crate::team_library::Library::new(path.clone(), false)
        .create_group(&owner.id, "Product", false)
        .unwrap();
    for taken in ["finance", "HANDBOOK", "product"] {
        assert!(
            space_name_in_use(&path, "Design", taken).unwrap(),
            "{taken}"
        );
    }
    assert!(!space_name_in_use(&path, "Design", "Money").unwrap());
    // Access of someone who was removed opens nothing and holds no name.
    let (cy, _) = add_member(&path, "Cy", &[access("Legal", TeamAccess::Read)]).unwrap();
    remove_member(&path, &cy.id).unwrap();
    assert!(!space_name_in_use(&path, "Design", "Legal").unwrap());
    // A Space may change only the letter case of its own name.
    assert!(!space_name_in_use(&path, "Finance", "finance").unwrap());
}

#[test]
fn a_renamed_space_keeps_its_access_and_its_share() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (_, key) = add_member(&path, "Bob", &[access("Finance", TeamAccess::Read)]).unwrap();
    set_everyone(&path, "Finance", Some(TeamAccess::Write)).unwrap();
    rename_space_access(&path, "Finance", "Money").unwrap();
    let found = authenticate(&path, &key).unwrap().unwrap();
    assert_eq!(found.access("Money"), Some(TeamAccess::Read));
    assert_eq!(found.access("Finance"), None, "the old name opens nothing");
    assert_eq!(
        read_team(&path).unwrap().everyone["Money"],
        TeamAccess::Write
    );

    let settings = dir.path().join("shared-spaces.json");
    let folder = new_hosted_folder(&settings);
    let money = Scope::Space("Money".into());
    shared_space::join_at(&settings, &money, &folder, "Server").unwrap();
    assert!(shared_space::rename_share(&settings, "Money", "Cash").unwrap());
    assert!(shared_space::share_settings_at(&settings, &money)
        .unwrap()
        .is_none());
    let cash = shared_space::share_settings_at(&settings, &Scope::Space("Cash".into()))
        .unwrap()
        .unwrap();
    assert_eq!(cash.folder, folder.to_string_lossy());
    assert_eq!(hosted_space_id(&folder).unwrap().len(), 32);
    // Not shared: nothing moves. Onto a share: refused.
    assert!(!shared_space::rename_share(&settings, "Other", "Else").unwrap());
    shared_space::join_at(&settings, &money, &folder, "Server").unwrap();
    assert!(shared_space::rename_share(&settings, "Money", "Cash").is_err());
}

#[test]
fn the_listener_address_and_invite_address_are_kept_until_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    set_listen(&path, Some("0.0.0.0:7879"), Some("http://100.80.1.2:7879/")).unwrap();
    let file = read_team(&path).unwrap();
    assert_eq!(file.listen.as_deref(), Some("0.0.0.0:7879"));
    assert_eq!(file.url.as_deref(), Some("http://100.80.1.2:7879"));
    assert!(set_listen(&path, Some("not an address"), None).is_err());

    // Off: the invite address stays for when it is on again.
    set_listen(&path, None, None).unwrap();
    let file = read_team(&path).unwrap();
    assert_eq!(file.listen, None);
    assert_eq!(file.last_port, Some(7879));
    assert_eq!(file.url.as_deref(), Some("http://100.80.1.2:7879"));
    set_url(&path, Some("https://wiki.acme.com")).unwrap();
    assert_eq!(
        read_team(&path).unwrap().url.as_deref(),
        Some("https://wiki.acme.com")
    );
}

#[test]
fn key_hashes_match_only_when_identical() {
    let hash = key_hash("wl_team_example");
    assert!(same_hash(&hash, &key_hash("wl_team_example")));
    assert!(!same_hash(&hash, &key_hash("wl_team_other")));
    assert!(!same_hash(&hash, &hash[..hash.len() - 1]));
    assert!(!same_hash(&hash, ""));
}

// ===== Format 2: tool keys, identities, invites =====

fn bak(path: &Path) -> PathBuf {
    path.with_file_name(V1_BACKUP_FILE)
}

fn raw(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn a_format_1_file_is_read_and_rewritten_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[access("Design", TeamAccess::Write)]).unwrap();
    // Writes that need nothing new keep format 1 and make no backup.
    new_member_key(&path, &amy.id).unwrap();
    rename_team(&path, "Team").unwrap();
    assert!(!bak(&path).exists());
    let before = std::fs::read_to_string(&path).unwrap();
    assert_eq!(raw(&path)["format"], 1);
    for field in ["identities", "keys", "invite"] {
        assert!(!before.contains(field), "{field}");
    }
    // Read and write back through the types: byte-identical.
    let file = read_team(&path).unwrap();
    assert_eq!(file.format, FORMAT);
    assert_eq!(serde_json::to_string_pretty(&file).unwrap(), before);
    // A hand-written format 1 file (as today's code wrote it) reads too.
    let old = r#"{"format":1,"id":"t","members":[{"id":"a","name":"Amy","key_sha256":"00","spaces":{},"added_at":"2026-01-01T00:00:00Z"}]}"#;
    std::fs::write(&path, old).unwrap();
    let file = read_team(&path).unwrap();
    assert_eq!(file.members[0].key_sha256.as_deref(), Some("00"));
    assert_eq!(serde_json::to_string(&file).unwrap(), old);
}

#[test]
fn the_first_tool_key_makes_format_2_and_keeps_a_format_1_backup_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    let v1 = std::fs::read(&path).unwrap();
    assert_eq!(raw(&path)["format"], 1);

    let (id, key) = issue_tool_key(&path, &amy.id, "Cursor").unwrap();
    assert!(wenlan_types::team::is_team_key(&key));
    assert!(key.starts_with("wlt_") && key.len() == 68);
    assert_eq!(raw(&path)["format"], 2);
    assert_eq!(std::fs::read(bak(&path)).unwrap(), v1);
    // Only the hash is kept.
    assert!(!std::fs::read_to_string(&path).unwrap().contains(&key));

    // A later write never replaces the backup.
    issue_tool_key(&path, &amy.id, "Claude").unwrap();
    revoke_tool_key(&path, &amy.id, &id).unwrap();
    assert_eq!(std::fs::read(bak(&path)).unwrap(), v1);
    // This code reads format 2.
    assert_eq!(read_team(&path).unwrap().format, FORMAT_V2);
}

#[test]
fn an_existing_backup_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    std::fs::write(bak(&path), "earlier").unwrap();
    issue_tool_key(&path, &amy.id, "Cursor").unwrap();
    assert_eq!(std::fs::read_to_string(bak(&path)).unwrap(), "earlier");
}

#[test]
fn a_member_without_a_legacy_key_makes_format_2_and_today_s_reader_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    change_team(&path, |file| {
        file.members[0].key_sha256 = None;
        Ok(())
    })
    .unwrap();
    assert_eq!(raw(&path)["format"], 2);
    assert!(bak(&path).exists());
    let file = read_team(&path).unwrap();
    assert_eq!(file.members[0].id, amy.id);
    assert!(file.members[0].key_sha256.is_none());

    // Today's code reads a member as a struct with a required `key_sha256`
    // string, and reads the whole file before looking at the version. One
    // keyless member therefore makes the whole list unreadable to it, which
    // is why the format moves to 2 and the old file is kept.
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct V1Member {
        id: String,
        key_sha256: String,
    }
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct V1File {
        format: u32,
        members: Vec<V1Member>,
    }
    let error = serde_json::from_slice::<V1File>(&std::fs::read(&path).unwrap())
        .err()
        .expect("a format 1 reader cannot parse a keyless member")
        .to_string();
    assert!(error.contains("missing field `key_sha256`"), "{error}");
    // The backup is still readable by it.
    assert!(serde_json::from_slice::<V1File>(&std::fs::read(bak(&path)).unwrap()).is_ok());
}

#[test]
fn a_newer_format_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    std::fs::write(&path, r#"{"format":3,"members":[]}"#).unwrap();
    assert!(read_team(&path).is_err());
}

#[test]
fn a_tool_key_authenticates_until_revoked_or_the_member_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, legacy) = add_member(&path, "Amy", &[access("Design", TeamAccess::Write)]).unwrap();
    let (bo, _) = add_member(&path, "Bo", &[]).unwrap();
    let (id, key) = issue_tool_key(&path, &amy.id, "Cursor").unwrap();
    let (id2, key2) = issue_tool_key(&path, &bo.id, "Cursor").unwrap();

    let found = authenticate(&path, &key).unwrap().unwrap();
    assert_eq!(found.member.id, amy.id);
    assert_eq!(found.credential, Credential::ToolKey { id: id.clone() });
    assert_eq!(found.access("Design"), Some(TeamAccess::Write));
    let by_legacy = authenticate(&path, &legacy).unwrap().unwrap();
    assert_eq!(by_legacy.credential, Credential::LegacyKey);

    revoke_tool_key(&path, &amy.id, &id).unwrap();
    assert!(authenticate(&path, &key).unwrap().is_none());
    assert!(authenticate(&path, &legacy).unwrap().is_some());
    assert!(revoke_tool_key(&path, &amy.id, "nope").is_err());
    // Another member's key id is not theirs to revoke.
    assert!(revoke_tool_key(&path, &amy.id, &id2).is_err());

    assert!(authenticate(&path, &key2).unwrap().is_some());
    remove_member(&path, &bo.id).unwrap();
    assert!(authenticate(&path, &key2).unwrap().is_none());
    assert!(issue_tool_key(&path, &bo.id, "Late").is_err());
}

#[test]
fn reset_compromised_kills_every_credential_and_keeps_the_member() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, old) = add_member(&path, "Amy", &[access("Design", TeamAccess::Write)]).unwrap();
    let (_, tool1) = issue_tool_key(&path, &amy.id, "One").unwrap();
    let (_, tool2) = issue_tool_key(&path, &amy.id, "Two").unwrap();
    change_team(&path, |file| {
        let member = &mut file.members[0];
        member.identities.push(Identity {
            issuer: "https://accounts.google.com".into(),
            subject: "123".into(),
            email: Some("a@example.com".into()),
            linked_at: now(),
        });
        member.invite = Some(Invite {
            token_sha256: "ab".repeat(32),
            email: None,
            expires_at: now(),
            pending: None,
        });
        Ok(())
    })
    .unwrap();

    let (member, fresh) = reset_compromised(&path, &amy.id).unwrap();
    assert_eq!(member.id, amy.id);
    assert!(wenlan_types::team::is_team_key(&fresh));
    for dead in [&old, &tool1, &tool2] {
        assert!(authenticate(&path, dead).unwrap().is_none());
    }
    let found = authenticate(&path, &fresh).unwrap().unwrap();
    assert_eq!(found.member.id, amy.id);
    assert_eq!(found.credential, Credential::LegacyKey);
    assert_eq!(found.access("Design"), Some(TeamAccess::Write));
    let listed = read_team(&path).unwrap();
    let stored = &listed.members[0];
    assert!(stored.identities.is_empty() && stored.invite.is_none());
    assert!(stored.keys.iter().all(|key| key.revoked_at.is_some()));
    assert!(reset_compromised(&path, "missing").is_err());
}

#[test]
fn reset_compromised_works_on_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (owner, old) = owner_key(&path, "Owner").unwrap();
    let (_, tool) = issue_tool_key(&path, &owner.id, "Cursor").unwrap();
    let (again, fresh) = reset_compromised(&path, &owner.id).unwrap();
    assert_eq!(again.id, owner.id);
    assert_eq!(again.role, TeamRole::Owner);
    assert!(authenticate(&path, &old).unwrap().is_none());
    assert!(authenticate(&path, &tool).unwrap().is_none());
    let found = authenticate(&path, &fresh).unwrap().unwrap();
    assert_eq!(found.role, TeamRole::Owner);
}

#[test]
fn unlinking_drops_that_provider_but_never_the_last_way_in() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, key) = add_member(&path, "Amy", &[]).unwrap();
    let link = |issuer: &str, subject: &str| {
        let (issuer, subject) = (issuer.to_string(), subject.to_string());
        change_team(&path, |file| {
            file.members[0].identities.push(Identity {
                issuer: issuer.clone(),
                subject: subject.clone(),
                email: Some("a@example.com".into()),
                linked_at: now(),
            });
            Ok(())
        })
        .unwrap();
    };
    link("https://accounts.google.com", "g1");
    link("https://github.com", "7");

    let left = unlink_provider(&path, &amy.id, "google").unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].provider, "github");
    assert!(
        member_by_identity(&path, "https://accounts.google.com", "g1")
            .unwrap()
            .is_none()
    );
    assert!(unlink_provider(&path, &amy.id, "google").is_err());
    // The key still works after the accounts go.
    assert!(unlink_provider(&path, &amy.id, "github")
        .unwrap()
        .is_empty());
    assert!(authenticate(&path, &key).unwrap().is_some());

    // Someone who signs in only with Google cannot unlink it.
    link("https://accounts.google.com", "g2");
    change_team(&path, |file| {
        file.members[0].key_sha256 = None;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        unlink_provider(&path, &amy.id, "google"),
        Err(WenlanError::Validation(_))
    ));
    assert_eq!(read_team(&path).unwrap().members[0].identities.len(), 1);
}

#[test]
fn member_by_id_sees_a_removed_member_as_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    assert!(member_by_id(&path, &amy.id).unwrap().unwrap().is_active());
    assert!(member_by_id(&path, "nobody").unwrap().is_none());
    remove_member(&path, &amy.id).unwrap();
    assert!(!member_by_id(&path, &amy.id).unwrap().unwrap().is_active());
    assert_eq!(
        Credential::BrowserSession.kind(),
        CredentialKind::BrowserSession
    );
}

fn identity(issuer: &str, subject: &str, email: &str) -> Identity {
    Identity {
        issuer: issuer.into(),
        subject: subject.into(),
        email: Some(email.into()),
        linked_at: String::new(),
    }
}

#[test]
fn an_identity_finds_its_active_member_by_issuer_and_subject_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    let (bo, _) = add_member(&path, "Bo", &[]).unwrap();
    let linked = link_identity(&path, &amy.id, identity("https://i", "s1", "amy@x.org")).unwrap();
    assert_eq!(linked.identities.len(), 1);
    assert!(!linked.identities[0].linked_at.is_empty());
    let found = member_by_identity(&path, "https://i", "s1")
        .unwrap()
        .unwrap();
    assert_eq!(found.id, amy.id);
    // The same email under another subject, or the subject under another
    // issuer, is nobody.
    assert!(member_by_identity(&path, "https://i", "s2")
        .unwrap()
        .is_none());
    assert!(member_by_identity(&path, "https://other", "s1")
        .unwrap()
        .is_none());
    // A second member cannot take the same account.
    let err = link_identity(&path, &bo.id, identity("https://i", "s1", "amy@x.org")).unwrap_err();
    assert!(matches!(err, WenlanError::Conflict(_)), "{err}");
    assert!(member_by_id(&path, &bo.id)
        .unwrap()
        .unwrap()
        .identities
        .is_empty());
    // Linking it again to its own member keeps one entry.
    let again = link_identity(&path, &amy.id, identity("https://i", "s1", "new@x.org")).unwrap();
    assert_eq!(again.identities.len(), 1);
    assert_eq!(again.identities[0].email.as_deref(), Some("new@x.org"));
    // A removed member is not found, and no longer holds the account.
    remove_member(&path, &amy.id).unwrap();
    assert!(member_by_identity(&path, "https://i", "s1")
        .unwrap()
        .is_none());
    link_identity(&path, &bo.id, identity("https://i", "s1", "amy@x.org")).unwrap();
    assert_eq!(
        member_by_identity(&path, "https://i", "s1")
            .unwrap()
            .unwrap()
            .id,
        bo.id
    );
    // An empty subject is refused; a removed member cannot be linked.
    assert!(link_identity(&path, &bo.id, identity("https://i", " ", "e")).is_err());
    assert!(link_identity(&path, &amy.id, identity("https://i", "s9", "e")).is_err());
}

// ===== Sign-in invites =====

fn invited(path: &Path, email: Option<&str>) -> (Member, String) {
    create_invited_member(path, "Dee", email, &[access("Design", TeamAccess::Write)]).unwrap()
}

fn redeem(path: &Path, token: &str, sub: &str, email: &str, trust: EmailTrust) -> InviteOutcome {
    redeem_invite(
        path,
        token,
        identity("https://accounts.google.com", sub, email),
        &[email.to_string()],
        trust,
    )
    .unwrap()
}

/// Moves an invite's expiry, as time passing would.
fn set_expiry(path: &Path, member_id: &str, at: chrono::DateTime<chrono::Utc>) {
    change_team(path, |file| {
        let member = find_mut(file, member_id)?;
        member.invite.as_mut().unwrap().expires_at =
            at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_invited_member_has_no_key_and_only_the_tokens_hash_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, Some("dee@example.com"));
    assert!(wenlan_types::team::is_invite_token(&token));
    assert!(dee.key_sha256.is_none());
    let invite = dee.invite.clone().unwrap();
    assert_eq!(invite.token_sha256, invite_token_sha256(&token));
    assert_eq!(invite.email.as_deref(), Some("dee@example.com"));
    let expires = chrono::DateTime::parse_from_rfc3339(&invite.expires_at).unwrap();
    let left = expires.signed_duration_since(chrono::Utc::now());
    assert!(left > chrono::Duration::days(6) && left <= chrono::Duration::days(7));
    assert!(!std::fs::read_to_string(&path).unwrap().contains(&token));
    assert_eq!(read_team(&path).unwrap().format, FORMAT_V2);
    // Without a key nothing authenticates, and the token is not a key.
    assert!(authenticate(&path, &token).unwrap().is_none());
    assert!(create_invited_member(&path, "X", Some("not an email"), &[]).is_err());
}

#[test]
fn an_invite_is_used_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, Some("dee@example.com"));
    let first = redeem(&path, &token, "s1", "dee@example.com", EmailTrust::Trusted);
    let InviteOutcome::Linked(linked) = first else {
        panic!("expected Linked, got {first:?}");
    };
    assert_eq!(linked.id, dee.id);
    assert!(linked.invite.is_none());
    assert_eq!(linked.identities.len(), 1);
    assert_eq!(
        member_by_identity(&path, "https://accounts.google.com", "s1")
            .unwrap()
            .unwrap()
            .id,
        dee.id
    );
    // The same token, even from the same account, is gone.
    for sub in ["s1", "s2"] {
        assert_eq!(
            redeem(&path, &token, sub, "dee@example.com", EmailTrust::Trusted),
            InviteOutcome::Refused(InviteRefusal::Unknown)
        );
    }
    assert_eq!(read_team(&path).unwrap().members[0].identities.len(), 1);
}

#[test]
fn an_expired_invite_is_refused_and_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, None);
    set_expiry(
        &path,
        &dee.id,
        chrono::Utc::now() - chrono::Duration::seconds(5),
    );
    assert!(!invite_usable(&path, &invite_token_sha256(&token)).unwrap());
    assert_eq!(
        redeem(&path, &token, "s1", "dee@example.com", EmailTrust::Trusted),
        InviteOutcome::Refused(InviteRefusal::Expired)
    );
    let after = member_by_id(&path, &dee.id).unwrap().unwrap();
    assert!(after.identities.is_empty() && after.invite.is_some());
    // A new invite makes it work again, and the member stays the same.
    let (again, fresh) = reissue_invite(&path, &dee.id).unwrap();
    assert_eq!(again.id, dee.id);
    assert!(matches!(
        redeem(&path, &fresh, "s1", "dee@example.com", EmailTrust::Trusted),
        InviteOutcome::Linked(_)
    ));
}

#[test]
fn another_email_is_refused_with_a_masked_address_and_the_invite_survives() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (_, token) = invited(&path, Some("Dee@Example.com"));
    assert_eq!(mask_email("Dee@Example.com"), "D***@Example.com");
    let refused = redeem(&path, &token, "s9", "eve@example.com", EmailTrust::Trusted);
    assert_eq!(
        refused,
        InviteOutcome::Refused(InviteRefusal::EmailMismatch {
            invited: "D***@Example.com".into()
        })
    );
    assert!(read_team(&path).unwrap().members[0].identities.is_empty());
    // The invited address, in any case, still works.
    assert!(matches!(
        redeem(&path, &token, "s1", "dee@example.COM", EmailTrust::Trusted),
        InviteOutcome::Linked(_)
    ));
}

#[test]
fn an_invite_matches_any_one_of_the_verified_emails_and_only_verified_ones_are_passed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, Some("dee@work.example"));
    let gh = |sub: &str| identity("https://github.com", sub, "dee@home.example");
    // None of the verified addresses is the invited one: nothing changes.
    let refused = redeem_invite(
        &path,
        &token,
        gh("5"),
        &[
            "dee@home.example".to_string(),
            "dee@old.example".to_string(),
        ],
        EmailTrust::Trusted,
    )
    .unwrap();
    assert!(matches!(
        refused,
        InviteOutcome::Refused(InviteRefusal::EmailMismatch { .. })
    ));
    // No verified address at all cannot match an invite that names one.
    let none = redeem_invite(&path, &token, gh("5"), &[], EmailTrust::Trusted).unwrap();
    assert!(matches!(
        none,
        InviteOutcome::Refused(InviteRefusal::EmailMismatch { .. })
    ));
    assert!(read_team(&path).unwrap().members[0].identities.is_empty());
    // The invited one is the second of three, in another case: linked at once.
    let linked = redeem_invite(
        &path,
        &token,
        gh("5"),
        &[
            "dee@home.example".to_string(),
            "DEE@Work.Example".to_string(),
            "dee@old.example".to_string(),
        ],
        EmailTrust::Trusted,
    )
    .unwrap();
    let InviteOutcome::Linked(member) = linked else {
        panic!("expected Linked, got {linked:?}");
    };
    assert_eq!(member.id, dee.id);
    assert!(member.invite.is_none());
    assert_eq!(member.identities[0].subject, "5");
}

#[test]
fn an_invite_without_an_email_works_for_whoever_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (_, token) = invited(&path, None);
    // Even an untrusted email: no email was promised, so nothing to approve.
    assert!(matches!(
        redeem(
            &path,
            &token,
            "s1",
            "anyone@corp.example",
            EmailTrust::Untrusted
        ),
        InviteOutcome::Linked(_)
    ));
}

#[test]
fn an_untrusted_matching_email_waits_for_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, Some("dee@corp.example"));
    let outcome = redeem(
        &path,
        &token,
        "s1",
        "dee@corp.example",
        EmailTrust::Untrusted,
    );
    let InviteOutcome::PendingApproval(waiting) = outcome else {
        panic!("expected PendingApproval, got {outcome:?}");
    };
    assert!(waiting.identities.is_empty());
    assert!(
        member_by_identity(&path, "https://accounts.google.com", "s1")
            .unwrap()
            .is_none()
    );
    // Spent: neither the same account nor another can use the token now.
    for sub in ["s1", "s2"] {
        assert_eq!(
            redeem(&path, &token, sub, "dee@corp.example", EmailTrust::Trusted),
            InviteOutcome::Refused(InviteRefusal::Used)
        );
    }
    assert!(!invite_usable(&path, &invite_token_sha256(&token)).unwrap());
    // The owner approves: now the account signs in.
    let approved = approve_pending(&path, &dee.id).unwrap();
    assert_eq!(approved.identities.len(), 1);
    assert!(approved.invite.is_none());
    assert_eq!(
        member_by_identity(&path, "https://accounts.google.com", "s1")
            .unwrap()
            .unwrap()
            .id,
        dee.id
    );
    // Nothing is left to approve.
    assert!(approve_pending(&path, &dee.id).is_err());
}

#[test]
fn a_new_invite_drops_an_account_waiting_for_approval() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, Some("dee@corp.example"));
    redeem(
        &path,
        &token,
        "eve",
        "dee@corp.example",
        EmailTrust::Untrusted,
    );
    let (_, fresh) = reissue_invite(&path, &dee.id).unwrap();
    assert!(approve_pending(&path, &dee.id).is_err());
    assert!(matches!(
        redeem(
            &path,
            &fresh,
            "dee",
            "dee@corp.example",
            EmailTrust::Trusted
        ),
        InviteOutcome::Linked(_)
    ));
}

#[test]
fn an_account_held_by_another_active_member_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    link_identity(
        &path,
        &amy.id,
        identity("https://accounts.google.com", "s1", "amy@example.com"),
    )
    .unwrap();
    let (_, token) = invited(&path, None);
    assert_eq!(
        redeem(&path, &token, "s1", "amy@example.com", EmailTrust::Trusted),
        InviteOutcome::Refused(InviteRefusal::IdentityTaken)
    );
    // Once Amy is removed the account is free, and the invite was not spent.
    remove_member(&path, &amy.id).unwrap();
    assert!(matches!(
        redeem(&path, &token, "s1", "amy@example.com", EmailTrust::Trusted),
        InviteOutcome::Linked(_)
    ));
}

#[test]
fn approval_is_refused_when_the_account_went_to_another_member_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, Some("dee@corp.example"));
    redeem(
        &path,
        &token,
        "s1",
        "dee@corp.example",
        EmailTrust::Untrusted,
    );
    let (amy, _) = add_member(&path, "Amy", &[]).unwrap();
    link_identity(
        &path,
        &amy.id,
        identity("https://accounts.google.com", "s1", "amy@example.com"),
    )
    .unwrap();
    assert!(matches!(
        approve_pending(&path, &dee.id),
        Err(WenlanError::Conflict(_))
    ));
}

#[test]
fn a_removed_member_or_an_unknown_token_gets_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, token) = invited(&path, None);
    assert_eq!(
        redeem(
            &path,
            &format!("inv_{}", "0".repeat(64)),
            "s1",
            "a@b.co",
            EmailTrust::Trusted
        ),
        InviteOutcome::Refused(InviteRefusal::Unknown)
    );
    // A member key is not an invite.
    let (_, key) = add_member(&path, "Amy", &[]).unwrap();
    assert_eq!(
        redeem(&path, &key, "s1", "a@b.co", EmailTrust::Trusted),
        InviteOutcome::Refused(InviteRefusal::Unknown)
    );
    remove_member(&path, &dee.id).unwrap();
    assert_eq!(
        redeem(&path, &token, "s1", "a@b.co", EmailTrust::Trusted),
        InviteOutcome::Refused(InviteRefusal::Unknown)
    );
    assert!(reissue_invite(&path, &dee.id).is_err());
}

#[test]
fn a_new_invite_stops_the_old_token() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (dee, old) = invited(&path, Some("dee@example.com"));
    let (same, fresh) = reissue_invite(&path, &dee.id).unwrap();
    assert_ne!(old, fresh);
    assert_eq!(
        same.invite.unwrap().email.as_deref(),
        Some("dee@example.com")
    );
    assert_eq!(
        redeem(&path, &old, "s1", "dee@example.com", EmailTrust::Trusted),
        InviteOutcome::Refused(InviteRefusal::Unknown)
    );
    assert!(matches!(
        redeem(&path, &fresh, "s1", "dee@example.com", EmailTrust::Trusted),
        InviteOutcome::Linked(_)
    ));
    // The owner is not invited.
    let (owner, _) = owner_key(&path, "Owner").unwrap();
    assert!(reissue_invite(&path, &owner.id).is_err());
}

#[test]
fn two_people_using_one_invite_at_once_only_one_wins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    for round in 0..5 {
        let (dee, token) = invited(&path, None);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|who| {
                let (path, token, barrier) = (path.clone(), token.clone(), barrier.clone());
                let sub = format!("{who}{round}");
                std::thread::spawn(move || {
                    barrier.wait();
                    redeem(&path, &token, &sub, "x@example.com", EmailTrust::Trusted)
                })
            })
            .collect();
        let outcomes: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let linked = outcomes
            .iter()
            .filter(|o| matches!(o, InviteOutcome::Linked(_)))
            .count();
        assert_eq!(linked, 1, "{outcomes:?}");
        assert!(outcomes.contains(&InviteOutcome::Refused(InviteRefusal::Unknown)));
        assert_eq!(
            member_by_id(&path, &dee.id)
                .unwrap()
                .unwrap()
                .identities
                .len(),
            1
        );
    }
}

#[test]
fn the_owners_list_says_how_each_member_signs_in_without_the_whole_email() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);

    // A key and nothing else: nothing to say.
    let (keyed, _) = add_member(&path, "Ben", &[]).unwrap();
    assert_eq!(keyed.to_wire().sign_in, None);

    // An open invite.
    let (invited_member, _) = invited(&path, Some("farah@studio.example"));
    let open = invited_member.to_wire().sign_in.unwrap();
    assert!(open.invited);
    assert!(open.providers.is_empty() && open.waiting_email.is_none());

    // An account waiting for the owner: its email is masked.
    let (eli, token) = invited(&path, Some("eli@studio.example"));
    let outcome = redeem(
        &path,
        &token,
        "s9",
        "eli@studio.example",
        EmailTrust::Untrusted,
    );
    assert!(matches!(outcome, InviteOutcome::PendingApproval(_)));
    let waiting = member_by_id(&path, &eli.id)
        .unwrap()
        .unwrap()
        .to_wire()
        .sign_in
        .unwrap();
    assert_eq!(
        waiting.waiting_email.as_deref(),
        Some("e***@studio.example")
    );
    assert!(!waiting.invited);
    let wire = serde_json::to_string(&waiting).unwrap();
    assert!(!wire.contains("eli@"));

    // Linked: the provider, and the member's own view has the email but no
    // subject id.
    let approved = approve_pending(&path, &eli.id).unwrap();
    let linked = approved.to_wire().sign_in.unwrap();
    assert_eq!(linked.providers, vec!["google".to_string()]);
    assert!(!linked.invited && linked.waiting_email.is_none());
    let me = approved.me(&[]);
    assert_eq!(me.accounts.len(), 1);
    assert_eq!(me.accounts[0].provider, "google");
    assert_eq!(me.accounts[0].email.as_deref(), Some("eli@studio.example"));
    assert!(!serde_json::to_string(&me).unwrap().contains("s9"));
}

/// A team started on this computer (`wenlan team start`, the app's "start a
/// team on this computer") records the person who started it as owner, with
/// no key: they act from this computer, so the host's terminal can publish.
#[test]
fn a_team_started_here_records_its_starter_as_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    rename_team(&path, "Studio").unwrap();
    let library = crate::team_library::Library::new(path.clone(), false);
    assert!(matches!(
        library.owner(),
        Err(crate::team_library::LibraryError::Denied)
    ));

    let owner = ensure_owner(&path, " Qi ").unwrap();
    assert_eq!(owner.role, TeamRole::Owner);
    assert_eq!(owner.name, "Qi");
    assert!(owner.key_sha256.is_none());
    assert_eq!(library.owner().unwrap(), owner.id);
    assert!(has_owner(&path).unwrap());

    // Starting again (or another name) keeps the one owner.
    let again = ensure_owner(&path, "Someone else").unwrap();
    assert_eq!(again.id, owner.id);
    assert_eq!(again.name, "Qi");
    assert_eq!(read_team(&path).unwrap().members.len(), 1);
    assert!(ensure_owner(&path, " ").is_err());

    // A new owner link (a server nobody sits at, started with a new owner
    // link) gives this same owner a key.
    let (keyed, key) = owner_key(&path, "Owner").unwrap();
    assert_eq!(keyed.id, owner.id);
    assert!(authenticate(&path, &key).unwrap().is_some());
}

/// The owner makes a member an admin and back (`set_admin`): the flag is
/// kept in `team.json` only while it is on, never asks for a newer file
/// format (an older Wenlan reads the file and ignores it, so its admins are
/// ordinary members there), and reaches the owner's list and the member's
/// own `/me`. The owner, a removed member and an unknown id are refused.
#[test]
fn the_owner_makes_a_member_an_admin_and_takes_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TEAM_FILE);
    let (owner, _) = owner_key(&path, "Lin").unwrap();
    let (amy, _) = add_member(&path, "Amy", &[access("Design", TeamAccess::Read)]).unwrap();
    let (bo, _) = add_member(&path, "Bo", &[]).unwrap();
    assert!(!amy.admin && !amy.to_wire().admin && !amy.me(&[]).admin);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("admin"));

    let made = set_admin(&path, &amy.id, true).unwrap();
    assert!(made.is_admin() && made.to_wire().admin && made.me(&[]).admin);
    // Being an admin opens no Space and changes no role.
    assert_eq!(made.role, TeamRole::Member);
    assert_eq!(made.access("Design"), Some(TeamAccess::Read));
    assert_eq!(made.access("Other"), None);
    assert_eq!(raw(&path)["format"], 1);
    assert!(!bak(&path).exists());
    let listed = read_team(&path).unwrap();
    let amy_now = listed.members.iter().find(|m| m.id == amy.id).unwrap();
    assert!(amy_now.admin);
    assert!(!listed.members.iter().find(|m| m.id == bo.id).unwrap().admin);
    // On the wire the flag is left out unless it is on.
    let wire = serde_json::to_value(made.to_wire()).unwrap();
    assert_eq!(wire["admin"], true);
    assert!(serde_json::to_value(bo.to_wire())
        .unwrap()
        .get("admin")
        .is_none());

    let back = set_admin(&path, &amy.id, false).unwrap();
    assert!(!back.is_admin());
    assert!(!std::fs::read_to_string(&path).unwrap().contains("admin"));

    let said = |result: Result<Member, WenlanError>| match result.unwrap_err() {
        WenlanError::Validation(text) | WenlanError::NotFound(text) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        said(set_admin(&path, &owner.id, true)),
        "Lin owns the team already."
    );
    assert_eq!(said(set_admin(&path, "nobody", true)), "member nobody");
    set_admin(&path, &bo.id, true).unwrap();
    remove_member(&path, &bo.id).unwrap();
    assert_eq!(
        said(set_admin(&path, &bo.id, false)),
        "Bo is no longer on the team."
    );
    // A removed member is no admin, whatever the file still says.
    let gone = member_by_id(&path, &bo.id).unwrap().unwrap();
    assert!(gone.admin && !gone.is_admin() && !gone.to_wire().admin);
    // A guest given only some Spaces is never an admin.
    let (guest, _) =
        add_member_with_scope(&path, "Gil", &[access("Design", TeamAccess::Read)], true).unwrap();
    assert!(said(set_admin(&path, &guest.id, true)).contains("guest with only some Spaces"));
    assert!(!member_by_id(&path, &guest.id).unwrap().unwrap().admin);
    // A file an older Wenlan wrote has no flag: nobody there is an admin.
    let old = r#"{"format":1,"id":"t","members":[{"id":"a","name":"Amy","key_sha256":"00","spaces":{},"added_at":"2026-01-01T00:00:00Z"}]}"#;
    std::fs::write(&path, old).unwrap();
    assert!(!read_team(&path).unwrap().members[0].is_admin());
}
