// SPDX-License-Identifier: Apache-2.0
//! Reviewing together: an AI tool's change to a locked page of a shared
//! scope waits as a card every member sees, and whoever accepts or rejects
//! it first decides it for everyone.
//!
//! A card staged here by an AI tool is written as a proposal file
//! (`members/<author>/proposals/<page>/<sha>.wlv`, a whole page like a
//! version, with `proposal: true`). Another member's open proposal is staged
//! here as a card naming that member's AI tool. When a card is accepted or
//! dismissed here, a decision file (`members/<me>/decisions/<page>/<sha>.wlv`,
//! `decides: <proposal sha>`) closes the proposal; a decision found in the
//! folder takes the card away here. An accepted change reaches the others as
//! an ordinary version, written by the page step of the next pass.
//!
//! One page shows one card at a time: another member's proposal is staged
//! only while the page has no open card, the newest first.
//!
//! Team Rules use the same proposal format. A signed-in Write member
//! decides on the host, which commits the approved version.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::version::{self, Author, AuthorKind, Decides, PageVersion, VersionMeta};
use super::{now_ts, writer_edited_by, Pass};
use crate::db::member_sync::{MemberSyncInput, MemberSyncOperation, MemberSyncOutcome};
use crate::db::revision_cards::{OpenPageCard, PageCardState};
use crate::error::WenlanError;
use crate::pages::Page;
use crate::post_write::Writer;
use crate::rulesync_team;
use crate::store::format::page::{PageFile, PageKind};
use wenlan_types::team::MemberSyncRefusalReason as Refusal;

/// What this Wenlan shared and staged, by scope.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Review {
    /// Cards an AI tool made here, by card id, and the proposal each was
    /// written as.
    #[serde(default)]
    shared: BTreeMap<String, Card>,
    /// Other members' proposals staged here, by proposal sha.
    #[serde(default)]
    staged: BTreeMap<String, Card>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Card {
    page: String,
    /// The proposal's sha (`shared`) or the card's id (`staged`; `None` while
    /// the proposal waits for the page's open card to be decided).
    #[serde(default)]
    id: Option<String>,
    /// The body digest of the proposed page.
    digest: String,
    /// The page's version the card was staged over.
    #[serde(default)]
    at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stay: Option<String>,
}

fn review_key(key: &str) -> String {
    format!("shared_space.review:{key}")
}

fn proposal_stay(
    proposals: &HashMap<String, Vec<PageVersion>>,
    page: &str,
    sha: &str,
) -> Option<String> {
    proposals
        .get(page)?
        .iter()
        .find(|proposal| proposal.sha == sha)
        .and_then(|proposal| proposal.meta.stay.clone())
}

/// Whether `version` was made in its page's current stay, where `stays`
/// tracks it (a team host); everywhere else every version counts.
fn in_current_stay(
    stays: &HashMap<String, Option<String>>,
    page: &str,
    version: &PageVersion,
) -> bool {
    stays
        .get(page)
        .is_none_or(|stay| stay.is_some() && *stay == version.meta.stay)
}

/// What a losing version's suggestion asks of the page as it stands now: the
/// lines both changed, where the page still has the joined text. `None` when
/// that leaves nothing to ask.
fn suggestion_body(proposal: &PageVersion, history: &[PageVersion], page: &Page) -> Option<String> {
    let losing = history
        .iter()
        .find(|v| Some(&v.sha) == proposal.meta.parent.as_ref())?;
    let winning = history
        .iter()
        .find(|v| proposal.meta.merged.first() == Some(&v.sha))?;
    let joined = match super::together(history, losing, winning, true) {
        super::Together::Merged(joined) | super::Together::Suggestion(joined, _) => joined,
        _ => return None,
    };
    let body = super::merge::merge3_winner(&joined.body, &proposal.page.body, &page.content);
    (body != page.content).then_some(body)
}

impl Pass<'_> {
    /// Shares the AI tools' cards, stages the others' proposals, and writes
    /// a decision for each card decided here. Runs after the page steps, so
    /// an accepted card's page is already written as a version.
    pub(super) async fn review(
        &self,
        read: version::FolderRead,
        heads: &HashMap<String, String>,
        team_approvals: Vec<(String, String)>,
    ) -> Result<(), WenlanError> {
        let version::FolderRead {
            pages,
            proposals,
            decisions,
            ..
        } = read;
        let key = review_key(&self.scope.key());
        let mut review: Review = match self.db.get_app_metadata(&key).await? {
            Some(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            None => Review::default(),
        };
        let before = review.clone();
        // On a team host a member's proposal or decision counts only in the
        // page's current stay: one from before the page left the Space and
        // came back is ignored.
        let mut stays: HashMap<String, Option<String>> = HashMap::new();
        if self.settings.hosted && !self.library {
            let page_ids: HashSet<_> = decisions.keys().chain(proposals.keys()).cloned().collect();
            for page in page_ids {
                if rulesync_team::is_master_page(&page) {
                    continue;
                }
                let stay = match self.reload_hosted(&page).await? {
                    Some(here) => self.db.shared_page_stay_token(&here, &self.space).await?,
                    None => None,
                };
                stays.insert(page, stay);
            }
        }
        // A decision closes a card only for the page it is filed under.
        let mut decided: HashMap<String, HashSet<String>> = HashMap::new();
        for (page, proposal) in team_approvals {
            decided.entry(page).or_default().insert(proposal);
        }
        if !self.settings.hosted {
            for (page, versions) in &decisions {
                for decision in versions {
                    if let Some(decision) = &decision.meta.decides {
                        decided
                            .entry(page.clone())
                            .or_default()
                            .insert(decision.proposal.clone());
                    }
                }
            }
        }
        if self.settings.hosted {
            let writer = self.member_writer();
            let empty = Vec::new();
            for (page_id, changes) in decisions.iter() {
                if rulesync_team::is_master_page(page_id) {
                    continue;
                }
                for decision in changes.iter() {
                    if self.refused.contains(&decision.sha) {
                        continue;
                    }
                    let Some(sha) = decision
                        .meta
                        .decides
                        .as_ref()
                        .map(|decision| decision.proposal.as_str())
                    else {
                        continue;
                    };
                    let Some(proposal) = proposals
                        .get(page_id)
                        .and_then(|list| list.iter().find(|proposal| proposal.sha == sha))
                    else {
                        writer.refuse(decision, Refusal::ReviewUnavailable).await?;
                        continue;
                    };
                    let Some(page) = self
                        .db
                        .get_shared_page_scoped(page_id, &self.member_scope())
                        .await?
                    else {
                        writer.refuse(decision, Refusal::PageUnavailable).await?;
                        continue;
                    };
                    let card = review
                        .staged
                        .get(sha)
                        .filter(|card| card.page == *page_id)
                        .and_then(|card| Some((card.id.as_deref()?, card.stay.as_deref())))
                        .or_else(|| {
                            review
                                .shared
                                .iter()
                                .find(|(_, card)| {
                                    card.page == *page_id && card.id.as_deref() == Some(sha)
                                })
                                .map(|(id, card)| (id.as_str(), card.stay.as_deref()))
                        });
                    if let MemberSyncOutcome::Applied { .. } = writer
                        .write(MemberSyncInput {
                            change: decision,
                            page: Some(&page),
                            history: pages.get(page_id).unwrap_or(&empty),
                            operation: MemberSyncOperation::Decide { proposal, card },
                        })
                        .await?
                    {
                        decided
                            .entry(page_id.clone())
                            .or_default()
                            .insert(sha.to_owned());
                    }
                }
            }
        }

        // Proposals of others staged here.
        let staged: Vec<(String, Card)> = review.staged.clone().into_iter().collect();
        for (sha, card) in staged {
            if decided
                .get(&card.page)
                .is_some_and(|shas| shas.contains(&sha))
            {
                if let Some(id) = card.id.as_ref().filter(|_| !self.settings.hosted) {
                    self.close_card(id).await?;
                }
                review.staged.remove(&sha);
                continue;
            }
            if self.settings.hosted && !self.current_card_stay(&card).await? {
                review.staged.remove(&sha);
                continue;
            }
            let Some(id) = &card.id else { continue };
            match self.db.page_card_state(id).await? {
                PageCardState::Open => {}
                // A newer proposal made here took its place: staged again
                // once that one is decided.
                PageCardState::Replaced => {
                    if let Some(kept) = review.staged.get_mut(&sha) {
                        kept.id = None;
                    }
                }
                PageCardState::Closed => {
                    let accepted = self.accepted(&card).await?;
                    self.decide(
                        &card.page,
                        &sha,
                        accepted,
                        proposal_stay(&proposals, &card.page, &sha),
                    )
                    .await?;
                    decided.entry(card.page).or_default().insert(sha.clone());
                    review.staged.remove(&sha);
                }
            }
        }

        // Cards made here and shared.
        let shared: Vec<(String, Card)> = review.shared.clone().into_iter().collect();
        for (card_id, card) in shared {
            let Some(sha) = card.id.as_deref() else {
                review.shared.remove(&card_id);
                continue;
            };
            if decided
                .get(&card.page)
                .is_some_and(|shas| shas.contains(sha))
            {
                if !self.settings.hosted {
                    self.close_card(&card_id).await?;
                }
                review.shared.remove(&card_id);
                continue;
            }
            if self.settings.hosted && !self.current_card_stay(&card).await? {
                review.shared.remove(&card_id);
                continue;
            }
            match self.db.page_card_state(&card_id).await? {
                PageCardState::Open => {}
                // The AI tool proposed again; its newer card is shared
                // below and this proposal is closed.
                PageCardState::Replaced => {
                    self.decide(
                        &card.page,
                        sha,
                        false,
                        proposal_stay(&proposals, &card.page, sha),
                    )
                    .await?;
                    decided
                        .entry(card.page.clone())
                        .or_default()
                        .insert(sha.to_string());
                    review.shared.remove(&card_id);
                }
                PageCardState::Closed => {
                    let accepted = self.accepted(&card).await?;
                    self.decide(
                        &card.page,
                        sha,
                        accepted,
                        proposal_stay(&proposals, &card.page, sha),
                    )
                    .await?;
                    decided
                        .entry(card.page.clone())
                        .or_default()
                        .insert(sha.to_string());
                    review.shared.remove(&card_id);
                }
            }
        }

        if self.library {
            for (page_id, list) in &proposals {
                let Some(shas) = decided.get_mut(page_id) else {
                    continue;
                };
                let parents: HashSet<_> = list
                    .iter()
                    .filter(|p| !p.meta.locked && shas.contains(&p.sha))
                    .filter_map(|p| p.meta.parent.clone())
                    .collect();
                shas.extend(
                    list.iter()
                        .filter(|p| {
                            !p.meta.locked
                                && p.meta.parent.as_ref().is_some_and(|p| parents.contains(p))
                        })
                        .map(|p| p.sha.clone()),
                );
            }
            let staged: Vec<_> = review.staged.clone().into_iter().collect();
            for (sha, card) in staged {
                let Some(proposal) = proposals
                    .get(&card.page)
                    .and_then(|list| list.iter().find(|p| p.sha == sha && !p.meta.locked))
                else {
                    continue;
                };
                let decided = decided
                    .get(&card.page)
                    .is_some_and(|shas| shas.contains(&sha));
                // A card the person reworded here is left as they made it.
                let reworded = match &card.id {
                    Some(id) => (self.db.staged_card_body(id).await?)
                        .is_some_and(|body| version::body_digest(&body) != card.digest),
                    None => false,
                };
                let page = self.db.get_page(&card.page).await?;
                let history = pages.get(&card.page).map(Vec::as_slice).unwrap_or_default();
                let obsolete = page
                    .as_ref()
                    .is_none_or(|page| suggestion_body(proposal, history, page).is_none());
                if decided || (obsolete && !reworded) {
                    if let Some(id) = &card.id {
                        self.close_card(id).await?;
                    }
                    review.staged.remove(&sha);
                }
            }
        }

        let open = if self.settings.hosted {
            self.db.open_shared_page_cards(&self.space).await?
        } else {
            self.db.open_page_cards().await?
        };
        let staged_ids: HashSet<String> = review
            .staged
            .values()
            .filter_map(|card| card.id.clone())
            .collect();
        let mut pages_with_card: HashSet<String> = HashSet::new();
        for card in &open {
            if self.space_pages.contains_key(&card.page_id) {
                pages_with_card.insert(card.page_id.clone());
            }
        }

        // An AI tool's new card here becomes a proposal. A Read member
        // may propose changes to the team Rules page only.
        {
            for card in &open {
                if review.shared.contains_key(&card.card_id)
                    || staged_ids.contains(&card.card_id)
                    || !self.space_pages.contains_key(&card.page_id)
                    || (self.settings.read_only && !rulesync_team::is_master_page(&card.page_id))
                    || !shareable(card)
                {
                    continue;
                }
                let page = if self.settings.hosted {
                    self.reload_hosted(&card.page_id).await?
                } else {
                    self.db.get_page(&card.page_id).await?
                };
                let Some(page) = page else {
                    continue;
                };
                if page.status != "active" || !page.review_required {
                    continue;
                }
                let Some(body) = self.db.staged_card_body(&card.card_id).await? else {
                    continue;
                };
                let author = self.card_author(card);
                let stay = heads
                    .get(&page.id)
                    .and_then(|sha| pages.get(&page.id)?.iter().find(|v| &v.sha == sha))
                    .and_then(|version| version.meta.stay.clone());
                if let Some(sha) = self
                    .propose(&page, &body, heads.get(&page.id), author, stay.clone())
                    .await?
                {
                    review.shared.insert(
                        card.card_id.clone(),
                        Card {
                            page: page.id.clone(),
                            id: Some(sha),
                            digest: version::body_digest(&body),
                            at: card.page_version,
                            stay,
                        },
                    );
                }
            }
        }

        // The newest open proposal of each page, from anyone but this
        // Wenlan, waits as a card here. A member who may only read decides
        // nothing, so is shown none.
        if !self.settings.read_only {
            let mine: HashSet<&str> = review
                .shared
                .values()
                .filter_map(|card| card.id.as_deref())
                .collect();
            let mut changes: Vec<(String, Card)> = Vec::new();
            for (page_id, list) in proposals.iter() {
                // The authoritative team Rules card is decided on the
                // host by a Write member's authenticated person session.
                if rulesync_team::is_master_page(page_id) {
                    continue;
                }
                if self.settings.hosted {
                    let writer = self.member_writer();
                    for proposal in list.iter() {
                        if !self.refused.contains(&proposal.sha)
                            && !in_current_stay(&stays, page_id, proposal)
                            && !mine.contains(proposal.sha.as_str())
                        {
                            writer.refuse(proposal, Refusal::InvalidAncestry).await?;
                        }
                    }
                }
                if !self.space_pages.contains_key(page_id) {
                    continue;
                }
                let page = if self.settings.hosted {
                    self.reload_hosted(page_id).await?
                } else {
                    self.db.get_page(page_id).await?
                };
                let Some(page) = page else {
                    continue;
                };
                if page.status != "active" {
                    continue;
                }
                let history = pages.get(page_id).map(Vec::as_slice).unwrap_or_default();
                let newest = list
                    .iter()
                    .filter(|proposal| {
                        (page.review_required || (self.library && !proposal.meta.locked))
                            && (proposal.meta.locked
                                || !self.library
                                || suggestion_body(proposal, history, &page).is_some())
                            && in_current_stay(&stays, page_id, proposal)
                            && !self.refused.contains(&proposal.sha)
                            && !decided
                                .get(page_id)
                                .is_some_and(|shas| shas.contains(&proposal.sha))
                            && !mine.contains(proposal.sha.as_str())
                    })
                    .max_by(|a, b| (&a.meta.ts, &a.sha).cmp(&(&b.meta.ts, &b.sha)));
                let Some(proposal) = newest else { continue };
                let mut staged_proposal = proposal.clone();
                if self.library && !proposal.meta.locked {
                    staged_proposal.page.body = suggestion_body(proposal, history, &page).unwrap();
                }
                let digest = version::body_digest(&staged_proposal.page.body);
                let shown = review.staged.get(&proposal.sha).cloned();
                let card_id = match &shown {
                    // Still the card it was staged as, over the page as it
                    // is: nothing to do.
                    Some(Card {
                        id: Some(id),
                        at: Some(at),
                        ..
                    }) if *at == page.version => continue,
                    // The page moved since: staged again over it, so the
                    // card can still be accepted (it replaces the page with
                    // the proposal, as the person chooses).
                    Some(Card { id: Some(id), .. }) => Some(id.clone()),
                    _ if pages_with_card.contains(page_id) => continue,
                    _ => None,
                };
                if let Some(id) = &card_id {
                    // A card the person reworded here is left as they made it.
                    let body = self.db.staged_card_body(id).await?;
                    if body.is_none_or(|body| {
                        version::body_digest(&body) != shown.as_ref().unwrap().digest
                    }) {
                        continue;
                    }
                }
                if let Some(id) = self.stage(&page, &staged_proposal, history).await? {
                    changes.push((
                        proposal.sha.clone(),
                        Card {
                            page: page.id.clone(),
                            id: Some(id),
                            digest,
                            at: Some(page.version),
                            stay: proposal.meta.stay.clone(),
                        },
                    ));
                }
            }
            review.staged.extend(changes);
        }

        if review != before {
            self.db
                .set_app_metadata(&key, &serde_json::to_string(&review)?)
                .await?;
        }
        Ok(())
    }

    /// The card's change is on the page: the page has the proposed body, or
    /// was last changed by accepting a card after it was staged (accepted
    /// with the person's own edits).
    async fn accepted(&self, card: &Card) -> Result<bool, WenlanError> {
        let page = if self.settings.hosted {
            self.reload_hosted(&card.page).await?
        } else {
            self.db.get_page(&card.page).await?
        };
        let Some(page) = page else {
            return Ok(false);
        };
        if version::body_digest(&page.content) == card.digest {
            return Ok(true);
        }
        let since = card.at.unwrap_or(i64::MAX);
        let history = if self.settings.hosted {
            self.db
                .list_shared_page_history(&card.page, &self.member_scope(), 20)
                .await?
        } else {
            self.db.list_page_history(&card.page, 20).await?
        };
        Ok(history
            .iter()
            .any(|row| row.version > since && row.edited_by == "revision_accept"))
    }

    async fn current_card_stay(&self, card: &Card) -> Result<bool, WenlanError> {
        let Some(page) = self.reload_hosted(&card.page).await? else {
            return Ok(false);
        };
        let Some(stay) = self.db.shared_page_stay_token(&page, &self.space).await? else {
            return Ok(false);
        };
        Ok(card.stay.as_deref() == Some(&stay))
    }

    /// Takes a card away here because it was decided elsewhere. A card the
    /// person already decided here is gone; nothing else is done.
    async fn close_card(&self, card_id: &str) -> Result<(), WenlanError> {
        if self.db.page_card_state(card_id).await? == PageCardState::Open {
            self.db.delete_by_source_id("memory", card_id).await?;
        }
        Ok(())
    }

    /// Who made a card, as its proposal names them: on a team server, the
    /// member whose AI tool wrote through the team listener; else this
    /// person's AI tool.
    fn card_author(&self, card: &OpenPageCard) -> Author {
        let proposer = card.proposer.as_deref();
        if self.settings.hosted {
            if let Some((tool, member)) = proposer.and_then(wenlan_types::team::split_team_agent) {
                if self.names.contains_key(member) {
                    return Author {
                        member: member.to_string(),
                        kind: AuthorKind::Ai,
                        agent: Some(tool.to_string()),
                    };
                }
            }
        }
        Author {
            member: self.settings.member_id.clone(),
            kind: AuthorKind::Ai,
            agent: proposer.map(|agent| {
                wenlan_types::team::split_team_agent(agent)
                    .map(|(tool, _)| tool.to_string())
                    .unwrap_or_else(|| agent.to_string())
            }),
        }
    }

    /// Keeps a losing version as a suggestion.
    pub(super) async fn propose_losing_version(
        &self,
        page_id: &str,
        losing: &PageVersion,
        winning: &PageVersion,
        joined: &super::Merged,
        suggested: &str,
    ) -> Result<(), WenlanError> {
        let mut file = PageFile::new(&joined.title, suggested);
        file.id = Some(page_id.to_string());
        file.kind = PageKind::Page;
        file.citations = joined.citations.clone();
        let meta = VersionMeta {
            parent: Some(losing.sha.clone()),
            merged: vec![winning.sha.clone()],
            body_digest: version::body_digest(suggested),
            author: losing.meta.author.clone(),
            ts: losing.meta.ts.clone(),
            archived: false,
            locked: false,
            proposal: true,
            decides: None,
            device: None,
            stay: None,
        };
        self.write_kind(
            &meta.author.member,
            version::PROPOSALS_DIR,
            page_id,
            version::render(&file, &meta),
        )
        .await?;
        Ok(())
    }

    /// Writes `body` as a proposal for `page`, made over `head`.
    async fn propose(
        &self,
        page: &Page,
        body: &str,
        head: Option<&String>,
        author: Author,
        stay: Option<String>,
    ) -> Result<Option<String>, WenlanError> {
        if rulesync_team::is_master_page(&page.id) {
            let Some(head) = head else { return Ok(None) };
            return self
                .propose_team_rules(&page.id, body, head, author, now_ts())
                .await;
        }
        if !version::is_safe_id(&page.id) {
            return Ok(None);
        }
        let mut file = PageFile::new(&page.title, body);
        file.id = Some(page.id.clone());
        file.kind = PageKind::Page;
        let meta = VersionMeta {
            parent: head.cloned(),
            merged: Vec::new(),
            body_digest: version::body_digest(body),
            author,
            ts: now_ts(),
            archived: false,
            locked: true,
            proposal: true,
            decides: None,
            device: None,
            stay,
        };
        let text = if self.settings.hosted || self.settings.host.is_some() {
            crate::member_view::MemberSnapshot::new(&file, &meta, &self.space_pages).render()
        } else {
            version::render(&file, &meta)
        };
        let name = version::version_file_name(&version::sha256_hex(text.as_bytes()));
        match version::parse(&name, text.as_bytes()) {
            Ok(read) if read.page.body == body => {}
            _ => {
                log::warn!(
                    "[shared_space] a proposal for {} does not read back as written; not shared",
                    page.id
                );
                return Ok(None);
            }
        }
        let member = meta.author.member.clone();
        if self.settings.hosted {
            let Some(stay) = meta.stay.as_deref() else {
                return Ok(None);
            };
            return self
                .member_writer()
                .publish_current_review(
                    page,
                    stay,
                    &self.folder,
                    &member,
                    version::PROPOSALS_DIR,
                    &text,
                )
                .await;
        }
        self.write_kind(&member, version::PROPOSALS_DIR, &page.id, text)
            .await
            .map(Some)
    }

    pub(super) async fn propose_team_rules(
        &self,
        page: &str,
        body: &str,
        head: &str,
        author: Author,
        timestamp: String,
    ) -> Result<Option<String>, WenlanError> {
        let member = if self.settings.hosted && author.member == self.settings.member_id {
            let Some(owner) = &self.team_owner else {
                return Ok(None);
            };
            owner.clone()
        } else {
            author.member
        };
        let folder = self.folder.clone();
        let page = page.to_string();
        let body = body.to_string();
        let head = head.to_string();
        let result = tokio::task::spawn_blocking(move || {
            rulesync_team::write_proposal(
                &folder,
                &page,
                &member,
                author.kind,
                &head,
                &body,
                &timestamp,
            )
        })
        .await
        .map_err(|error| WenlanError::Generic(format!("team Rules proposal task: {error}")))?;
        match result {
            Ok(sha) => Ok(Some(sha)),
            Err(WenlanError::Validation(_)) => {
                log::warn!("[shared_space] a team Rules edit could not be shared as a proposal");
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Stages `proposal` as a card on `page`, naming the member whose AI
    /// tool made it. Returns the card's id.
    async fn stage(
        &self,
        page: &Page,
        proposal: &PageVersion,
        history: &[PageVersion],
    ) -> Result<Option<String>, WenlanError> {
        if self.settings.hosted {
            return match self
                .member_writer()
                .write(MemberSyncInput {
                    change: proposal,
                    page: Some(page),
                    history,
                    operation: MemberSyncOperation::Stage,
                })
                .await?
            {
                MemberSyncOutcome::Applied { card, .. } => Ok(card),
                MemberSyncOutcome::Refused => Ok(None),
            };
        }
        let author = &proposal.meta.author;
        let edited_by = writer_edited_by(author, &self.settings.member_id);
        let source_revision = self.db.get_page_source_revision(&page.id).await?;
        let staged = crate::post_write::stage_page_revision_card_proposed_by(
            self.db,
            page,
            &proposal.page.body,
            &page.source_memory_ids,
            source_revision,
            &edited_by,
            author.agent.as_deref(),
            None,
            &[],
            None,
        )
        .await;
        match staged {
            Ok(result) => Ok(result.revision_card_id),
            Err(error) => {
                log::warn!(
                    "[shared_space] proposal {} not shown on {}: {error}",
                    proposal.sha,
                    page.id
                );
                Ok(None)
            }
        }
    }

    /// Writes this person's decision on proposal `sha`.
    async fn decide(
        &self,
        page_id: &str,
        sha: &str,
        accepted: bool,
        stay: Option<String>,
    ) -> Result<(), WenlanError> {
        if self.settings.read_only
            || !version::is_safe_id(page_id)
            || rulesync_team::is_master_page(page_id)
        {
            return Ok(());
        }
        let mut file = PageFile::new("", "");
        file.id = Some(page_id.to_string());
        file.kind = PageKind::Page;
        let meta = VersionMeta {
            parent: None,
            merged: Vec::new(),
            body_digest: version::body_digest(""),
            author: Author {
                member: self.settings.member_id.clone(),
                kind: AuthorKind::Person,
                agent: None,
            },
            ts: now_ts(),
            archived: false,
            locked: false,
            proposal: false,
            decides: Some(Decides {
                proposal: sha.to_string(),
                accepted,
            }),
            device: None,
            stay,
        };
        let text = version::render(&file, &meta);
        let member = self.settings.member_id.clone();
        if self.settings.hosted {
            let (Some(page), Some(stay)) =
                (self.reload_hosted(page_id).await?, meta.stay.as_deref())
            else {
                return Ok(());
            };
            self.member_writer()
                .publish_current_review(
                    &page,
                    stay,
                    &self.folder,
                    &member,
                    version::DECISIONS_DIR,
                    &text,
                )
                .await?;
            return Ok(());
        }
        self.write_kind(&member, version::DECISIONS_DIR, page_id, text)
            .await?;
        Ok(())
    }
}

/// A card made here by an AI tool, not one staged from another member's
/// proposal or another of this person's computers, nor one that stays here.
fn shareable(card: &OpenPageCard) -> bool {
    !card.local_only && matches!(Writer::classify(&card.edited_by), Writer::Agent(_))
}
