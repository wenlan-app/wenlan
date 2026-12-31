// SPDX-License-Identifier: Apache-2.0
//! The pages published to the person's teams, for `wenlan activity`. They live
//! in each team's library and log no event in this one.
use std::collections::HashSet;

use wenlan_types::team::TeamMembershipInfo;
use wenlan_types::team_library::{
    JoinedTeamLibraries, JoinedTeamLibraryState, TeamPageSummary, LINK_ENDED,
};

use super::activity::Entry;
use crate::client::WenlanClient;

/// Who the person is in their teams.
#[derive(Default)]
struct Me {
    /// The team this computer hosts, by id.
    hosts: Option<String>,
    /// Their member ids in the teams they joined.
    members: HashSet<String>,
    memberships: Vec<TeamMembershipInfo>,
}

/// What was published since `since`, and what could not be read.
pub(super) async fn published(client: &WenlanClient, since: i64) -> (Vec<Entry>, Vec<String>) {
    // The titles are the person's own to read, on the computer they keep.
    if !client.is_the_persons_command() || !client.is_local() {
        let (status, joined) = tokio::join!(client.team_status(), client.team_memberships());
        let on_a_team = status.is_ok_and(|status| status.team.is_some())
            || joined.is_ok_and(|joined| !joined.is_empty());
        let own = "pages published to a team: they show only in your own terminal, outside an AI session, on the computer Wenlan runs on";
        let note = on_a_team.then(|| own.to_owned());
        return (Vec::new(), note.into_iter().collect());
    }
    // At once, so a team server that is off is waited for only one time.
    let (status, joined, shared, library) = tokio::join!(
        client.team_status(),
        client.team_memberships(),
        client.shared_list(),
        client.team_joined_library(),
    );
    let me = Me {
        memberships: joined.unwrap_or_default(),
        hosts: status.ok().and_then(|team| team.team).map(|team| team.id),
        members: shared
            .unwrap_or_default()
            .into_iter()
            .map(|shared| shared.member_id)
            .collect(),
    };
    let on_a_team = me.hosts.is_some() || !me.memberships.is_empty();
    match library {
        Ok(library) => entries(&library, &me, since),
        // An older Wenlan has no such list, and someone on no team misses nothing.
        Err(_) if !on_a_team => (Vec::new(), Vec::new()),
        Err(error) => (
            Vec::new(),
            vec![format!("pages published to a team ({error:#})")],
        ),
    }
}

fn entries(library: &JoinedTeamLibraries, me: &Me, since: i64) -> (Vec<Entry>, Vec<String>) {
    let (mut found, mut not_read) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for joined in &library.teams {
        let team = joined.team.as_ref();
        let name = team
            .and_then(|team| team.name.clone())
            .or_else(|| {
                let id = team.map(|team| &team.id);
                let mut matches = me
                    .memberships
                    .iter()
                    .filter(|member| member.team.as_ref().map(|team| &team.id) == id);
                let member = matches.next()?;
                if matches.next().is_some() {
                    return None;
                }
                let url = reqwest::Url::parse(&member.url).ok()?;
                url.host_str().map(str::to_owned)
            })
            .unwrap_or_else(|| "a team".into());
        let hosted = team.is_some_and(|team| Some(&team.id) == me.hosts.as_ref());
        let (spaces, team_pages) = match &joined.library {
            JoinedTeamLibraryState::Ready {
                spaces,
                team_pages,
                truncated,
            } => {
                if *truncated {
                    not_read.push(format!(
                        "every page published to {name} (there are too many)"
                    ));
                }
                (spaces, team_pages)
            }
            JoinedTeamLibraryState::Unreachable { reason } => {
                let why = if reason == LINK_ENDED {
                    "your link to it has ended"
                } else {
                    "its server can't be reached"
                };
                not_read.push(format!("the pages published to {name} ({why})"));
                continue;
            }
        };
        let everyone = team_pages.iter().map(|page| (page, None));
        let in_spaces = spaces.iter().flat_map(|space| {
            let pages = space.pages.iter();
            pages.map(move |page| (page, Some(space.space.name.as_str())))
        });
        for (page, space) in everyone.chain(in_spaces) {
            let Some(at) = published_at(page).filter(|at| *at >= since) else {
                continue;
            };
            if !seen.insert(&page.id) {
                continue;
            }
            let to = space.map_or_else(|| name.clone(), |space| format!("{name}, in {space}"));
            let by = who(page, me, hosted);
            found.push(Entry::published(&page.id, &page.title, at, by, to));
        }
    }
    (found, not_read)
}

fn published_at(page: &TeamPageSummary) -> Option<i64> {
    let at = page.published_at.as_deref()?;
    Some(chrono::DateTime::parse_from_rfc3339(at).ok()?.timestamp())
}

/// "you" for the person's own, as the web says it.
fn who(page: &TeamPageSummary, me: &Me, hosted: bool) -> String {
    match &page.published_by {
        Some(by) if (hosted && by.owner) || me.members.contains(&by.id) => "you".into(),
        Some(by) if !by.name.trim().is_empty() => by.name.clone(),
        _ => "a teammate".into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn page(title: &str, by: serde_json::Value, at: &str) -> serde_json::Value {
        json!({"id": title, "title": title, "space": null, "published_by": by, "published_at": at})
    }

    #[test]
    fn a_page_joined_through_two_addresses_is_listed_once() {
        let old = page("Tide times", json!(null), "2026-12-01T10:00:00Z");
        let tide = page("Tide times", json!(null), "2026-12-30T10:00:00Z");
        let library: JoinedTeamLibraries = serde_json::from_value(json!({"teams": [
            {"team": {"id": "crew", "name": "Harbour crew"}, "library": {
                "state": "ready", "team_pages": [old], "spaces": [], "truncated": false
            }},
            {"team": {"id": "crew", "name": "Crew"}, "library": {
                "state": "ready", "team_pages": [tide], "spaces": [], "truncated": false
            }},
            {"team": {"id": "off", "name": "Night shift"}, "library": {"state": "unreachable", "reason": "timed out"}},
            {"team": {"id": "ex", "name": "Old crew"}, "library": {"state": "unreachable", "reason": LINK_ENDED}},
        ]}))
        .unwrap();
        let (found, not_read) = entries(&library, &Me::default(), 0);
        assert_eq!(
            not_read,
            [
                "the pages published to Night shift (its server can't be reached)",
                "the pages published to Old crew (your link to it has ended)",
            ]
        );
        let rows = serde_json::to_value(found).unwrap();
        assert_eq!(rows[0]["published_to"], "Harbour crew");
        assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");

        let since = published_at(&serde_json::from_value(tide).unwrap()).unwrap();
        let (found, _) = entries(&library, &Me::default(), since);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn unnamed_teams_use_only_an_unambiguous_server_host() {
        let tide = page("Tide times", json!(null), "2026-12-30T10:00:00Z");
        let library: JoinedTeamLibraries = serde_json::from_value(json!({"teams": [
            {"team": {"id": "crew"}, "library": {
                "state": "ready", "team_pages": [tide], "spaces": [], "truncated": false
            }},
            {"team": {"id": "off"}, "library": {"state": "unreachable", "reason": LINK_ENDED}},
            {"library": {"state": "unreachable", "reason": LINK_ENDED}},
            {"team": {"id": "both"}, "library": {"state": "unreachable", "reason": LINK_ENDED}},
            {"team": {"id": "bad"}, "library": {"state": "unreachable", "reason": LINK_ENDED}},
            {"team": {"id": "missing"}, "library": {"state": "unreachable", "reason": LINK_ENDED}},
        ]}))
        .unwrap();
        let me = Me {
            memberships: serde_json::from_value(json!([
                {"url": "https://night.example/private", "team": {"id": "off"}},
                {"url": "https://unknown.example/path"},
                {"url": "https://user:pass@crew.example:8443/private?q=secret", "team": {"id": "crew"}},
                {"url": "https://one.example", "team": {"id": "both"}},
                {"url": "https://two.example", "team": {"id": "both"}},
                {"url": "invalid", "team": {"id": "bad"}},
            ]))
            .unwrap(),
            ..Me::default()
        };
        let (found, not_read) = entries(&library, &me, 0);
        assert_eq!(
            serde_json::to_value(found).unwrap()[0]["published_to"],
            "crew.example"
        );
        assert_eq!(
            not_read,
            [
                "the pages published to night.example (your link to it has ended)",
                "the pages published to unknown.example (your link to it has ended)",
                "the pages published to a team (your link to it has ended)",
                "the pages published to a team (your link to it has ended)",
                "the pages published to a team (your link to it has ended)",
            ]
        );
    }

    #[test]
    fn ux_cli_20_a_page_published_to_a_team_is_listed_by_who_published_it() {
        let ana = json!({"id": "ana", "name": "Ana", "owner": true});
        let ben = json!({"id": "ben", "name": "Ben", "owner": false});
        let day = "2026-12-30T10:00:00Z";
        let library: JoinedTeamLibraries = serde_json::from_value(json!({"teams": [
            {"team": {"id": "crew", "name": "Harbour crew"}, "library": {
                "state": "ready",
                "team_pages": [page("Tide times", ana.clone(), day), page("Old", ana, "2026-12-01T10:00:00Z")],
                "spaces": [{"space": {"id": "s", "name": "Harbour", "restricted": false}, "pages": [page("Packing list", ben, day)]}],
                "truncated": true,
            }},
            {"team": {"id": "off", "name": "Night shift"}, "library": {"state": "unreachable", "reason": "timed out"}},
            {"team": {"id": "ex", "name": "Old crew"}, "library": {"state": "unreachable", "reason": LINK_ENDED}},
        ]}))
        .unwrap();
        let since = published_at(&serde_json::from_value(page("", json!(null), day)).unwrap());
        let said = |me: Me| {
            let (found, not_read) = entries(&library, &me, since.unwrap());
            let found = serde_json::to_value(found).unwrap();
            let rows: Vec<_> = found
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    [
                        &row["what"],
                        &row["name"],
                        &row["tool"],
                        &row["published_to"],
                    ]
                    .map(|v| v.as_str().unwrap().to_owned())
                    .join(" | ")
                })
                .collect();
            (rows, not_read)
        };
        let host = Me {
            hosts: Some("crew".into()),
            ..Me::default()
        };
        let (rows, not_read) = said(host);
        assert_eq!(
            rows,
            [
                "page published | Tide times | you | Harbour crew",
                "page published | Packing list | Ben | Harbour crew, in Harbour",
            ]
        );
        assert_eq!(
            not_read,
            [
                "every page published to Harbour crew (there are too many)",
                "the pages published to Night shift (its server can't be reached)",
                "the pages published to Old crew (your link to it has ended)",
            ]
        );
        let mate = Me {
            members: ["ben".to_owned()].into(),
            ..Me::default()
        };
        assert_eq!(
            said(mate).0,
            [
                "page published | Tide times | Ana | Harbour crew",
                "page published | Packing list | you | Harbour crew, in Harbour",
            ]
        );
    }
}
