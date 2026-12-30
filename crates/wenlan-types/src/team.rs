// SPDX-License-Identifier: Apache-2.0
//! Wire types for a team server: one always-on Wenlan that a team's
//! desktops and AI tools connect to, each person with their own key.
//!
//! The server keeps a member list (`/api/team/*`, on its own computer only)
//! and opens one more listener for the team (`WENLAN_TEAM_ADDR`) that serves
//! nothing but `/health`, `/team/v1/*` (desktops sync a Space's page
//! versions) and `/mcp` (AI tools), every call checked against a member's
//! key. The daemon's own routes are never served there.
//!
//! A member is a person. Every desktop and AI tool of one person uses the
//! same key and is that same member, so their own sentences stay theirs on
//! every computer.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a member may do in one Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamAccess {
    /// Read and change the Space's pages.
    Write,
    /// Read only: what they change on their own computer is not taken.
    Read,
}

/// One Space a member can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSpaceAccess {
    pub space: String,
    pub access: TeamAccess,
    /// The hosted Space's id on the server, the same after it is renamed:
    /// members' computers follow a renamed Space by it. Absent for a Space
    /// the server does not host and from servers before it was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// The team a server is for: one id that never changes, and the name its
/// owner gave it, the same for everyone on the team. Teams are told apart
/// by `id`, never by the server's address, which may change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamInfo {
    pub id: String,
    /// `None` until the owner names the team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// What a person is on a team: the owner sets it up and brings people in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRole {
    Owner,
    #[default]
    Member,
}

impl TeamRole {
    pub fn is_member(&self) -> bool {
        *self == TeamRole::Member
    }
}

/// A member as the server lists them. The key itself is never in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    /// Only to tell members apart; never shown.
    pub id: String,
    pub name: String,
    pub spaces: Vec<TeamSpaceAccess>,
    /// When they were added (RFC 3339).
    pub added_at: String,
    /// When they were removed; their key no longer works. Removed members
    /// stay listed so the history keeps their name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<String>,
    #[serde(default, skip_serializing_if = "TeamRole::is_member")]
    pub role: TeamRole,
    /// The owner made them an admin of the team. Left out when not (and by
    /// an older server, whose admins are ordinary members there).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
    /// How they sign in, for the owner's list. Left out when all they have
    /// is a key (and by an older server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<TeamMemberSignIn>,
    /// Their team-wide access: everything open to the whole team, besides
    /// `spaces`. Left out when they have none (and by an older server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_access: Option<TeamAccess>,
}

/// How a member signs in, as the owner sees it. Never a subject id and
/// never a whole email address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberSignIn {
    /// Providers (`google`, `github`) with an account linked to them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<String>,
    /// An invite is open and nobody has used it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invited: bool,
    /// An account used the invite with an email its provider does not vouch
    /// for and waits for the owner to let it in: the email, already masked
    /// by the server (`a***@example.com`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_email: Option<String>,
    /// How many AI tools (live tool keys) they have connected.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tools: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// `GET /api/team`: the member list and the Spaces this server hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamStatus {
    /// The team this server is for. Left out by an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<TeamInfo>,
    pub members: Vec<TeamMember>,
    /// Spaces this server hosts for the team, by name.
    pub spaces: Vec<String>,
    /// Hosted Spaces every member has, now and when added later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub everyone: Vec<TeamSpaceAccess>,
    /// Where the team listener listens, when it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening: Option<String>,
    /// The address put in invite links, as the owner set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Addresses this computer can likely be reached at by others (a
    /// Tailscale address first, then the local network), for the owner to
    /// pick one when starting a team here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_urls: Vec<String>,
    /// Set when this status is a team server's elsewhere, read for its
    /// owner on this computer: that server's address. Its owner manages it
    /// from here; this computer hosts nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Whether this server signs people in with Google or GitHub (a
    /// provider is set up and its address is `https://`). Left out by an
    /// older server, which has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<bool>,
}

/// `GET /api/team/firewall` on Windows: whether other computers can get
/// through Windows Firewall to this computer's team listener. Off Windows
/// the answer is `null`: nothing here stands in the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamFirewall {
    /// The program the rules are for: this Wenlan's server.
    pub program: String,
    /// Other computers can get through on every network this computer is
    /// on now.
    pub open: bool,
    /// A network this computer is on is set to Public, where Windows blocks
    /// a new program without asking.
    pub public_network: bool,
}

/// Body of `POST /api/team/start`: makes this computer a team's server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamStartRequest {
    /// The team's name, which every member sees.
    pub name: String,
    /// The owner's own name: how the team sees what they write here.
    pub person: String,
    /// The address put in invite links. Left out: the first suggested one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The port the team listener listens on: on every network of this
    /// computer, or on this computer only when `url` is a loopback address
    /// (`127.0.0.1`, `localhost`, `::1`). Left out: [`DEFAULT_TEAM_PORT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// The team listener's port when none is given.
pub const DEFAULT_TEAM_PORT: u16 = 7879;

/// Body of `POST /api/team/membership`: this computer is on the team an
/// invite link is for, even before any Space is open to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMembershipRequest {
    pub code: String,
}

/// `GET /api/team/membership`: one team this computer has joined. The key
/// is never in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMembershipInfo {
    /// The team server's address.
    pub url: String,
    /// The team, as the server last said. `None` until it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<TeamInfo>,
    /// This person owns the team and manages it from this computer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owner: bool,
    /// The team's owner made this person an admin, as the server last said
    /// (`TeamMe::admin`). The server checks it again on every admin call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
    /// Team-only library Spaces open to this person, as the server last
    /// said (`TeamMe::library_spaces`). Not synced here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library_spaces: Vec<TeamSpaceAccess>,
    /// The server answered that it no longer accepts this person's link:
    /// they were removed, or a new link was made for them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub link_ended: bool,
}

/// Body of `PUT /api/team/members/{id}/admin` (and the team server's
/// `PUT /team/v1/admin/members/{id}/admin`): the owner makes a member an
/// admin of the team, or an ordinary member again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAdminRequest {
    pub admin: bool,
}

/// A proposed change, never an answer. The complete list replaces the
/// person's grants, including access inherited from the team.
#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TeamChange {
    Invite {
        person: String,
        spaces: Vec<TeamSpaceAccess>,
    },
    ChangeSpaces {
        person: String,
        spaces: Vec<TeamSpaceAccess>,
    },
    Remove {
        person: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamQuestion {
    Ask {
        id: String,
        version: String,
        lines: Vec<String>,
    },
    Refused(String),
}

/// The host's yes names only what the daemon already holds.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamAnswer {
    pub id: String,
    pub version: String,
    pub source: crate::personal_rules::AiToolAnswerSource,
}

/// May contain the one copy of a new invite link. Never log this.
#[derive(Serialize, Deserialize)]
pub struct TeamChangeReply {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// Body of `POST /api/team/members`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAddMemberRequest {
    pub name: String,
    #[serde(default)]
    pub spaces: Vec<TeamSpaceAccess>,
    /// The address the member's computer reaches this server at, such as
    /// `https://wenlan.example.com` or `http://100.64.1.2:7879`, put in
    /// their join code. Left out, the join code holds the key only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// `POST /api/team/members` and `POST /api/team/members/{id}/key`: the
/// member and their key, shown this once. The server keeps only a hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberKey {
    pub member: TeamMember,
    pub key: String,
    /// `<url>#<key>` when a url was given: one string to paste into
    /// Wenlan on the member's computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_code: Option<String>,
}

/// Body of `POST /team/v1/admin/invites`: a person to invite, who signs in
/// with their own account instead of being handed a key. With an `email`
/// only that address may use the invite; without one, whoever holds the
/// link can.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamInviteRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default)]
    pub spaces: Vec<TeamSpaceAccess>,
}

/// The answer to an invite, or to a new one for the same member: the
/// member and the link to give them, shown this once (the server keeps only
/// the token's hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamInviteLink {
    pub member: TeamMember,
    /// `<url>/join#inv_<token>`.
    pub link: String,
}

/// Body of `PUT /api/team`: the team's name, which every member sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRenameRequest {
    pub name: String,
}

/// Body of `PUT /api/team/members/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamUpdateMemberRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<Vec<TeamSpaceAccess>>,
    /// `spaces` is all they can use from now on, so their team-wide access
    /// ends too. Left out by a change to one Space's own people.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_these: bool,
}

/// Who on the team has a hosted Space without being added to it one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamEveryone {
    /// Only the members added to it.
    Nobody,
    /// Every member, now and later, may read it.
    Read,
    /// Every member, now and later, may change it.
    Write,
}

/// Body of `POST /api/team/spaces`: host a Space of this Wenlan. With
/// `everyone`, the Space must be hosted already, and only who has it
/// changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamHostSpaceRequest {
    pub space: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub everyone: Option<TeamEveryone>,
    /// Renames the hosted Space `space` to this, for the whole team: its
    /// access and folder go with it, and members' copies follow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename_to: Option<String>,
}

/// One person a member shares a Space with, as `GET /team/v1/me` lists them
/// (`people`): enough to name who changed a page, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamPerson {
    /// The id their changes are recorded under (`shared_person:<id>`,
    /// `<tool>@team.<id>`).
    pub id: String,
    pub name: String,
    /// The team's owner: the person at the server's own computer, whose
    /// changes are recorded as this computer's person.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owner: bool,
}

/// What a request to `GET /team/v1/me` was signed in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamSignedInWith {
    /// A browser's session cookie, from signing in with an account.
    Browser,
    /// The member's key, as an invite link hands it over.
    Key,
}

/// A Google or GitHub account linked to a member, as they see it: the
/// provider and the email it last showed. Never the account's id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLinkedAccount {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

/// `GET /auth/providers`, asked before anyone has signed in: the providers
/// sign-in offers (empty when it is off) and the team's name, which the
/// invite page already shows to anyone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamProviders {
    pub providers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// `GET /team/v1/me`: who a key belongs to and what they can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMe {
    pub member_id: String,
    pub name: String,
    pub spaces: Vec<TeamSpaceAccess>,
    /// Team-only Spaces in the team library open to this member, each with
    /// its library id. Their pages are read through the team server (AI
    /// tools, the web app); they are not copied to members' computers, so
    /// they are kept apart from `spaces`, which computers sync. Left out
    /// when there are none (and by an older server).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library_spaces: Vec<TeamSpaceAccess>,
    /// Set when this member may use the whole team library, not only the
    /// Spaces listed: their AI tool connects to it even while no Space is
    /// listed yet. Left out otherwise (and by an older server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_access: Option<TeamAccess>,
    /// Whether the legacy web app gate permits only reads. Absent on older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_read_only: Option<bool>,
    /// Whether any available Space or library grants write, before session restrictions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_write_grant: Option<bool>,
    /// The team. Left out by an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<TeamInfo>,
    #[serde(default, skip_serializing_if = "TeamRole::is_member")]
    pub role: TeamRole,
    /// The owner made this member an admin of the team. Left out when not
    /// (and by an older server, which has no admins).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
    /// How this request signed in. Left out by an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in_with: Option<TeamSignedInWith>,
    /// Accounts linked to the member. Left out when there are none (and by
    /// an older server).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<TeamLinkedAccount>,
}

/// `GET /team/v1/spaces/{space}/files`: every file of the Space's shared
/// folder on the server, by path under it (`space.json` and
/// `members/<member>/pages/<page>/<sha256>.md`). Version files never
/// change, so a path a desktop already has is never fetched again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamFileList {
    pub access: TeamAccess,
    pub files: Vec<String>,
    /// Page identities to remove from a member's legacy Space. A server
    /// may withhold an archived snapshot or retire a page from this feed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_pages: Vec<String>,
    /// Terminal refusals for this authenticated member's submitted versions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused_changes: Vec<MemberSyncRefusal>,
    /// The approved Rules page version in the team-wide Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<TeamRulesManifest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberSyncRefusal {
    pub page_id: String,
    pub change: String,
    pub reason: MemberSyncRefusalReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberSyncRefusalReason {
    PageUnavailable,
    InvalidAncestry,
    PageChanged,
    OutsideSpaceFolder,
    CitationsWouldChange,
    ReviewUnavailable,
    Unverifiable,
}

/// An approved Rules page version listed with its shared Space files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesManifest {
    pub team: TeamInfo,
    pub page_id: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<TeamRulesProject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<TeamProjectSkill>,
    /// Decisions on this member's proposals, keyed by proposal id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub proposal_decisions: BTreeMap<String, bool>,
}

/// A project master follows the Space's grant and is rendered for its bound repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesProject {
    pub space: String,
    pub space_id: String,
    /// A digest of the repository identity. Checkout paths and remote credentials stay local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
}

/// An installed project skill's text files, approved by the person on the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamProjectSkill {
    pub name: String,
    pub files: Vec<TeamProjectSkillFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamProjectSkillFile {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesProposal {
    pub id: String,
    pub author: String,
    pub markdown: String,
    pub base: String,
    pub proposed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesDecisionRequest {
    pub accept: bool,
}

/// A pending change to one of the Rules pages kept on the team host:
/// the team-wide page (`space` is `everyone`) or a Space's page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesHostProposal {
    pub space: String,
    /// The proposer's recorded member name. None when no person is
    /// recorded, as for an edit made in a tool's rules file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    /// The member's AI tool sent it, by the member's own key (the member
    /// says so; a label, not a proof). It changes nothing until the owner
    /// accepts it.
    #[serde(default)]
    pub by_ai_tool: bool,
    /// The person who decides it wrote it as a person: on the team host,
    /// the owner's own change (`wenlan team rules propose` or the
    /// shared-rules propose route); on an admin's computer, the admin's own
    /// offer. It still waits for their Accept.
    #[serde(default)]
    pub by_owner: bool,
    /// The page's approved Rules changed after this was offered: it cannot
    /// be accepted, only set aside (Not now) and offered again.
    #[serde(default)]
    pub stale: bool,
    /// Each group of rules it changes, as the Rules tiles read them: before
    /// and after (`""` for a group it adds or takes away). A group whose
    /// change touches a line the tiles do not show (one starting with a
    /// single `#`, a comment) is given as written, those lines included.
    #[serde(default)]
    pub changes: Vec<TeamRuleGroupChange>,
    /// The team's name, on a computer that decides for a team hosted
    /// elsewhere (a remote owner's or an admin's). Left out on the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(flatten)]
    pub proposal: TeamRulesProposal,
}

/// One group of rules (the text under one `##` heading, or before the
/// first) that a change to a Rules page changes. When a text cannot be
/// split the way Markdown reads it, the change is one whole-text entry
/// with no heading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRuleGroupChange {
    /// The group's heading, without `##`; `None` for the text before the
    /// first heading, or for a whole-text change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// The group's rules now; `""` when the change adds the group.
    pub before: String,
    /// The group's rules after the change; `""` when it takes it away.
    pub after: String,
}

/// Body of `POST /team/v1/library/rules/offers` on a team server: a member
/// offers new text for one of the team's Rules pages they may read. It
/// waits for the owner's decision and changes nothing before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRulesOffer {
    /// `everyone` for the team-wide page, else the team Space's name.
    pub space: String,
    /// The page's approved version the member changed
    /// ([`TeamMemberRulesScope::revision`]); `None` for a page with no
    /// rules yet.
    #[serde(default)]
    pub base: Option<String>,
    /// The whole new text of the page.
    pub markdown: String,
    /// The member's AI tool sends it, by the member's own key. Shown to the
    /// owner as "<name>'s AI tool offers a change".
    #[serde(default)]
    pub by_ai_tool: bool,
}

/// What `POST /team/v1/library/rules/offers` recorded. Offering the same
/// text on the same version again answers the same `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesOfferReceipt {
    pub id: String,
    pub space: String,
}

/// Why a team server refused a Rules offer (or taking one back); nothing
/// was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRulesOfferCode {
    /// No such Rules page, or one this member may not read: the two read
    /// the same. For taking back: no open offer of theirs with that id.
    NotFound,
    /// The page's approved Rules changed since the member read them.
    Stale,
    /// The text is the page's approved text already.
    SameText,
    /// A line looks like a password or key.
    LooksLikeKey,
    /// A version of the page is not on the server's disk yet, so its newest
    /// text is not known.
    Unreadable,
    /// The text is larger than one stored page version may be.
    TooLarge,
}

/// The refusal body of the team server's Rules offer routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesOfferRefusal {
    pub code: TeamRulesOfferCode,
    /// What happened and what to do next, in plain words.
    pub error: String,
    /// With `stale`: the page's approved version now (`None` while it has
    /// none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<String>,
}

/// One of the member's own offers in [`TeamMemberRules`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesOwnOffer {
    pub id: String,
    /// `everyone` for the team-wide page, else the team Space's name.
    pub space: String,
    pub offered_at: String,
    pub state: TeamRulesOfferState,
}

/// Where one of a member's offers stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRulesOfferState {
    /// Waiting for the owner.
    Open,
    /// The owner made it the page's Rules.
    Accepted,
    /// The owner set it aside; the Rules did not change.
    NotNow,
    /// Still waiting, but the page's Rules changed after it was offered, so
    /// it cannot be accepted as it is. Offer it again on the new version.
    Stale,
}

/// Body of `POST /api/team/rules/propose` on the team host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRulesHostProposeRequest {
    pub space: String,
    pub markdown: String,
}

/// Answer to `POST /api/team/rules/proposals/{id}/decision`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesHostDecision {
    pub space: String,
    pub accepted: bool,
    /// Set when an accepted change did not reach the tool files it goes to:
    /// no repository is bound yet, this computer has no checkout of it, or
    /// the files were not (all) updated, with the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A share whose heading was already on the team's page there put the
    /// person's text in place of it ("Updated" rather than "Shared").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
}

/// Body of `POST /api/team/join` on a member's computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamJoinRequest {
    /// The join code (`<url>#<key>`), or the server's url when `key` is
    /// given apart.
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// `POST /api/team/join`: the server's Spaces this person can use. Nothing
/// is joined yet; `POST /api/spaces/{space}/shared/sync` with `host` joins
/// one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamJoinResponse {
    /// The server's address, without the key.
    pub url: String,
    pub me: TeamMe,
}

/// The separator between an AI tool's name and the member it writes for,
/// in the agent name the team server records (`claude-code@team.<member>`).
pub const TEAM_AGENT_SEPARATOR: &str = "@team.";

/// The agent name a team member's AI tool writes under on the server.
pub fn team_agent_name(agent: &str, member: &str) -> String {
    format!("{agent}{TEAM_AGENT_SEPARATOR}{member}")
}

/// The AI tool and the member from a team agent name; `None` for any other
/// agent name.
pub fn split_team_agent(agent: &str) -> Option<(&str, &str)> {
    let (tool, member) = agent.rsplit_once(TEAM_AGENT_SEPARATOR)?;
    let safe = !member.is_empty()
        && member.len() <= 128
        && member
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (safe && !tool.is_empty()).then_some((tool, member))
}

/// The path an invite link opens on the team server: `<url>/join#<key>`.
pub const JOIN_PATH: &str = "/join";

/// The invite link for a member: `<url>/join#<key>`. The key stays after
/// `#`, so a browser never sends it to the server.
pub fn invite_link(url: &str, key: &str) -> String {
    format!("{}{JOIN_PATH}#{key}", url.trim().trim_end_matches('/'))
}

/// Splits an invite link (`<url>/join#<key>`, or the older `<url>#<key>`)
/// into the server's url (no trailing slash, no `/join`) and the key.
/// `None` when it is not one.
pub fn split_join_code(code: &str) -> Option<(String, String)> {
    let (url, key) = code.trim().split_once('#')?;
    let key = key.trim();
    if !is_team_key(key) {
        return None;
    }
    let url = url.trim().trim_end_matches('/');
    let url = url
        .strip_suffix(JOIN_PATH)
        .unwrap_or(url)
        .trim_end_matches('/');
    Some((url.to_string(), key.to_string()))
}

/// The shape of a member key: `wlt_` and 64 hex digits.
pub fn is_team_key(key: &str) -> bool {
    key.strip_prefix("wlt_")
        .is_some_and(|rest| rest.len() == 64 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The shape of a sign-in invite token: `inv_` and 64 hex digits.
pub fn is_invite_token(token: &str) -> bool {
    token
        .strip_prefix("inv_")
        .is_some_and(|rest| rest.len() == 64 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_team_1_the_answer_cannot_supply_a_new_change() {
        let answer = serde_json::json!({"id":"one","version":"v","source":"host_prompt"});
        assert!(serde_json::from_value::<TeamAnswer>(answer.clone()).is_ok());
        let mut changed = answer;
        changed["action"] = serde_json::json!("remove");
        assert!(serde_json::from_value::<TeamAnswer>(changed).is_err());
        let plain = serde_json::json!({"action":"invite","person":"Amy","spaces":[],"yes":true});
        assert!(serde_json::from_value::<TeamChange>(plain).is_err());
    }

    #[test]
    fn an_invite_token_has_its_own_shape() {
        assert!(is_invite_token(&format!("inv_{}", "a".repeat(64))));
        assert!(!is_invite_token(&format!("wlt_{}", "a".repeat(64))));
        assert!(!is_invite_token("inv_short"));
        assert!(!is_invite_token(&format!("inv_{}g", "a".repeat(63))));
    }

    #[test]
    fn team_agent_names_round_trip() {
        let name = team_agent_name("claude-code", "a1b2");
        assert_eq!(name, "claude-code@team.a1b2");
        assert_eq!(split_team_agent(&name), Some(("claude-code", "a1b2")));
        assert_eq!(split_team_agent("claude-code"), None);
        assert_eq!(split_team_agent("x@team."), None);
        assert_eq!(split_team_agent("x@team.../etc"), None);
    }

    #[test]
    fn join_codes_split_into_url_and_key() {
        let key = format!("wlt_{}", "a".repeat(64));
        assert_eq!(
            split_join_code(&format!("https://wenlan.example.com/#{key}")),
            Some(("https://wenlan.example.com".into(), key.clone()))
        );
        assert_eq!(
            split_join_code(&invite_link("https://wenlan.example.com/", &key)),
            Some(("https://wenlan.example.com".into(), key.clone()))
        );
        assert_eq!(
            invite_link("https://wenlan.example.com", &key),
            format!("https://wenlan.example.com/join#{key}")
        );
        assert_eq!(split_join_code("https://wenlan.example.com"), None);
        assert_eq!(split_join_code("https://x#wlt_short"), None);
    }

    #[test]
    fn sign_in_fields_are_optional_for_older_servers_and_never_hold_an_id() {
        // An older server's member and `me` answers have none of the new fields.
        let member: TeamMember = serde_json::from_str(
            r#"{"id":"m","name":"Amy","spaces":[],"added_at":"2026-11-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(member.sign_in, None);
        let me: TeamMe =
            serde_json::from_str(r#"{"member_id":"m","name":"Amy","spaces":[]}"#).unwrap();
        assert_eq!((me.signed_in_with, me.accounts.len()), (None, 0));
        let status: TeamStatus = serde_json::from_str(r#"{"members":[],"spaces":[]}"#).unwrap();
        assert_eq!(status.sign_in, None);
        // And a member with nothing to say sends nothing new.
        let text = serde_json::to_string(&member).unwrap();
        assert!(!text.contains("sign_in"));
        let waiting = TeamMemberSignIn {
            waiting_email: Some("e***@studio.io".into()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&waiting).unwrap(),
            r#"{"waiting_email":"e***@studio.io"}"#
        );
        assert_eq!(
            serde_json::to_string(&TeamSignedInWith::Browser).unwrap(),
            r#""browser""#
        );
    }

    #[test]
    fn team_file_list_accepts_older_servers_and_carries_deleted_page_ids() {
        let old: TeamFileList =
            serde_json::from_str(r#"{"access":"write","files":["space.json"]}"#).unwrap();
        assert!(old.deleted_pages.is_empty());
        assert!(old.refused_changes.is_empty());

        let current = TeamFileList {
            access: TeamAccess::Write,
            files: vec!["space.json".into()],
            deleted_pages: vec!["page-gone".into()],
            refused_changes: vec![MemberSyncRefusal {
                page_id: "page-plan".into(),
                change: "a".repeat(64),
                reason: MemberSyncRefusalReason::CitationsWouldChange,
            }],
            rules: None,
        };
        let value: serde_json::Value = serde_json::to_value(current).unwrap();
        assert_eq!(value["deleted_pages"], serde_json::json!(["page-gone"]));
        assert_eq!(
            value["refused_changes"][0]["reason"],
            "citations_would_change"
        );
        let decoded: TeamFileList = serde_json::from_value(value).unwrap();
        assert_eq!(
            decoded.refused_changes[0].reason,
            MemberSyncRefusalReason::CitationsWouldChange
        );
        let empty = serde_json::to_value(TeamFileList {
            access: TeamAccess::Write,
            files: vec!["space.json".into()],
            deleted_pages: Vec::new(),
            refused_changes: Vec::new(),
            rules: None,
        })
        .unwrap();
        assert!(empty.get("deleted_pages").is_none());
        assert!(empty.get("refused_changes").is_none());
    }
}

/// One of a member's AI tools: a tool key, never the key itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamToolKey {
    pub id: String,
    /// The name the tool was connected under, as the person typed it.
    pub name: String,
    pub created_at: String,
}

/// `POST /auth/device`: an AI tool asks to be connected. `tool` is the
/// name the person sees on the consent screen; whoever asks chose it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDeviceRequest {
    pub tool: String,
}

/// The answer to [`TeamDeviceRequest`]: the long `device_code` only the
/// asking program knows, and the short `user_code` the person types at
/// `verification_uri`. The short code alone never yields a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDeviceStart {
    pub device_code: String,
    /// `ABCD-EFGH`.
    pub user_code: String,
    pub verification_uri: String,
    /// Seconds until both codes stop working.
    pub expires_in: u64,
    /// Seconds to wait between polls.
    pub interval: u64,
}

/// `POST /auth/device/token`: the asking program polls with its code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDevicePoll {
    pub device_code: String,
}

/// The key, once the person allowed it. Given this once only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDeviceGrant {
    pub key: String,
    pub key_id: String,
    /// The Spaces the member can use now, each at `/mcp/<Space>`.
    pub spaces: Vec<TeamSpaceAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<TeamInfo>,
}

/// `POST /auth/device/lookup` with a short code: which tool asks, and what
/// it will be able to use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDeviceLookup {
    pub tool: String,
    pub spaces: Vec<TeamSpaceAccess>,
}

/// `POST /auth/device/approve` (and `deny`): the short code the person typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDeviceDecision {
    pub user_code: String,
}

/// `POST /team/v1/account/desktop-link`: a one-time link with a new member
/// key, for the desktop app. Given this once only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDesktopLink {
    pub link: String,
}

/// The shape of a short device code: 8 characters of [`DEVICE_CODE_ALPHABET`],
/// with or without the dash after the fourth. Returns it without the dash.
pub fn normalize_user_code(code: &str) -> Option<String> {
    let bare: String = code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (bare.len() == 8 && bare.bytes().all(|b| DEVICE_CODE_ALPHABET.contains(&b))).then_some(bare)
}

/// The short code's characters: no `0 O 1 I L`, which are easy to misread.
pub const DEVICE_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// `GET /api/team/my-tools`: this person's AI tools on one team they joined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamToolsOnServer {
    /// The team server's address.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<TeamInfo>,
    pub tools: Vec<TeamToolKey>,
    /// Why the list could not be read from that server, when it could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Approved Rules held by this team host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamRulesShared {
    pub team: String,
    pub scopes: Vec<TeamRulesSharedScope>,
    /// The team's list of locked rules could not be read, so `locked` is
    /// empty on every page whatever is locked. A lock or an unlock is
    /// refused until it can be read ([`team_lock::LOCKS_UNREADABLE`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locks_unreadable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamRulesSharedScope {
    pub space: String,
    pub markdown: String,
    /// The approved version read; `null` while the page has none.
    pub head: Option<String>,
    /// A version of the page is not on this computer yet (still
    /// downloading), so `markdown` may be behind and a change there is
    /// refused (`unreadable`).
    #[serde(default)]
    pub unreadable: bool,
    /// The person's own rules whose heading the page has once with other
    /// text: what sharing each again would replace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replacing: Vec<TeamRuleReplace>,
    /// The rule groups on this page the owner or an admin locked, each by
    /// its `##` heading, with why, who and when (UX-RULE-SHARE-8). Only
    /// locks whose group stands once on `markdown` and that hold for
    /// teammates; left out when none. A heading the list of locks holds
    /// twice is listed once per copy, and is unlocked on this computer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<TeamRuleLock>,
    /// Locks the team server still keeps on this page that do not hold:
    /// the page stopped reading the same way as Markdown and as rule
    /// groups (an underlined heading, an open code block), so teammates
    /// receive these as ordinary rules. The owner can still unlock one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inactive: Vec<TeamRuleLock>,
}

/// What sharing one of the person's own rules again would do to the team's
/// copy of it, read before the person's yes ("Replace the team's …?").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRuleReplace {
    /// The rule's heading, without `##`.
    pub heading: String,
    /// The person's rule as their tile shows it: the text a share sends.
    pub text: String,
    /// From the team's copy to `text`, as a line diff (the form the Rules
    /// review's "See changes" reads).
    pub diff: String,
    /// Teammates' changes the owner accepted into the team's copy that
    /// `text` would drop, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undoes: Vec<TeamRuleUndone>,
}

/// A teammate's change in the team's copy of a rule that a share again
/// would drop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRuleUndone {
    /// The teammate who offered it; `None` when no person is recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    /// When the owner accepted it (RFC 3339).
    pub accepted_at: String,
}

/// Answer to `GET /team/v1/library/rules` on a team server: the team's
/// approved Rules pages this member may read. Changes waiting for a
/// decision are never sent, nor a page that is still its empty first
/// version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberRules {
    /// The team's name; empty until the owner names it.
    pub team: String,
    /// The same value as the response's `ETag`: a digest of the pages and
    /// versions below. A member sends it back in `If-None-Match`.
    pub etag: String,
    /// The team-wide page (`space` is `everyone`) first, then each team
    /// Space's page by name.
    pub scopes: Vec<TeamMemberRulesScope>,
    /// This member's own offers on those pages and where each stands,
    /// oldest first. A decision changes the ETag too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<TeamRulesOwnOffer>,
    /// The skills the team's owner shared, one entry per place that has
    /// any: Everywhere first, then each team Space by name. Kept apart from
    /// `scopes`, so a place with skills and no rules never reaches a
    /// computer as a Rules page with no text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_scopes: Vec<TeamMemberSkillScope>,
    /// This member's own offers of a change to a shared skill and where
    /// each stands, oldest first (UX-SKILL-SHARE-4). A decision changes
    /// the ETag too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_offers: Vec<TeamSkillOwnOffer>,
}

/// The skills shared in one place, in [`TeamMemberRules`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberSkillScope {
    /// `everyone` for Everywhere, else the team Space's name.
    pub space: String,
    /// The team Space's id on the server; `None` for Everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// A digest of the repository the team server linked this Space to, when
    /// it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    /// The skills shared here, by name.
    pub skills: Vec<TeamSharedSkill>,
}

/// One approved Rules page in [`TeamMemberRules`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberRulesScope {
    /// `everyone` for the team-wide page, else the team Space's name.
    pub space: String,
    /// The team Space's id on the server; `None` for the team-wide page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// A digest of the repository the team server linked this Space to, when
    /// it did. Checkout paths and remote addresses stay on the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    pub markdown: String,
    /// The approved version.
    pub revision: String,
    /// When this version was approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// The rule groups on this page the team's owner or an admin locked,
    /// each by its `##` heading. Left out when none; a computer on an older
    /// Wenlan ignores it and keeps them as ordinary team rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<TeamRuleLock>,
}

/// Why a team rule is locked: a lock is only for a safety or a permission
/// rule, and the person who locks it says which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamLockReason {
    Safety,
    Permissions,
}

impl TeamLockReason {
    /// The word for it, as on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safety => "safety",
            Self::Permissions => "permissions",
        }
    }
}

/// One locked rule group on a team Rules page, as members receive it with
/// the page ([`TeamMemberRulesScope::locked`]): which group, why, who
/// locked it and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRuleLock {
    /// The group's `##` heading, exactly as on the approved page.
    pub heading: String,
    pub reason: TeamLockReason,
    /// The name of the owner or admin who locked it, when the team still
    /// lists them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// When it was locked (RFC 3339).
    pub at: String,
}

/// Body of `POST /api/team/rules/locks` on the team host or on an admin's
/// (or a remote owner's) computer, and of the team server's
/// `POST /team/v1/library/rules/locks`: lock one rule group on a team
/// Rules page, for safety or for permissions. Only the approved text can
/// be locked: `head` is the approved version the person read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRuleLockRequest {
    /// The team's name or address, on a computer that decides for more
    /// than one team. Never sent to a team server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// `everyone` for the team-wide page, else the team Space's name.
    pub space: String,
    /// The group's `##` heading.
    pub heading: String,
    pub reason: TeamLockReason,
    /// The page's approved version the person read.
    pub head: String,
    /// The lock the person saw when they asked: when it was set
    /// ([`TeamRuleLock::at`], [`TeamRuleLockAnswer::at`]), or empty for no
    /// lock. Required: the change is refused if the lock is not like that
    /// now, so it never replaces or undoes a lock someone else set since.
    pub undo: String,
}

/// Body of `POST /api/team/rules/unlock` (and the team server's
/// `POST /team/v1/library/rules/unlock`): take the lock off one rule group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRuleUnlockRequest {
    /// As in [`TeamRuleLockRequest::team`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    pub space: String,
    pub heading: String,
    /// The lock the person saw when they asked: when it was set
    /// ([`TeamRuleLock::at`], [`TeamRuleLockAnswer::at`]), or empty for no
    /// lock. Required: the change is refused if the lock is not like that
    /// now, so it never replaces or undoes a lock someone else set since.
    pub undo: String,
    /// Only from the person on the computer that hosts the team, for a
    /// heading the team's list holds more than one lock for
    /// ([`TeamRulesSharedScope::locked`] lists every copy): when each copy
    /// they saw was set. Every copy comes off only while the list still
    /// holds exactly these; `undo` is not compared then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<String>,
}

/// What a lock or an unlock did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRuleLockAnswer {
    /// `everyone`, or the team Space's name.
    pub space: String,
    pub heading: String,
    /// Whether the group is locked now.
    pub locked: bool,
    /// Why it is locked, while it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<TeamLockReason>,
    /// It already was as asked: nothing changed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
    /// One plain sentence to tell the person, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The team's name, on a computer that locks for a team hosted
    /// elsewhere. Left out on the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// When the lock now on the group was set (RFC 3339), while it is
    /// locked: what an Undo of this change sends back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Why the group was locked just before this change; left out when it
    /// was not locked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<TeamLockReason>,
}

/// One skill the team's owner shared with the team: only text files
/// (`SKILL.md` with its name and description, and `.md`/`.txt` files).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSharedSkill {
    pub name: String,
    /// The approved version on the team server.
    pub revision: String,
    /// When this version was approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    pub files: Vec<TeamProjectSkillFile>,
}

/// Answer to `GET /api/team/skills/shared` on the computer that hosts a
/// team: the skills its owner shares with the team, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillsShared {
    pub team: String,
    pub skills: Vec<TeamSkillsSharedRow>,
    /// Changes teammates offer to the shared skills, waiting for the
    /// owner's Accept or Not now, oldest first (UX-SKILL-SHARE-4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<TeamSkillHostOffer>,
}

/// One skill the owner shares with the team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillsSharedRow {
    pub name: String,
    /// `everyone` (Everywhere) or the team Space's name.
    pub space: String,
    /// The team's approved version.
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// The owner's own copy changed outside Wenlan (in an AI tool's folder)
    /// since it was shared; the team's copy is not updated until the owner
    /// shares it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed_since_shared: bool,
    /// The owner no longer holds a skill of this name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_held: bool,
    /// The team's copy is a teammate's change the owner accepted, and the
    /// owner has not shared their own copy since: it differs from the
    /// owner's own skill, and sharing again replaces it only after the
    /// owner says yes (`replace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teammate_change: Option<TeamSkillTeammateChange>,
}

/// Whose accepted change the team's copy of a shared skill holds, and when
/// the owner accepted it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillTeammateChange {
    /// The member's recorded name, when one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    /// The member's AI tool sent the change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_ai_tool: bool,
    /// When the owner accepted it.
    pub accepted_at: String,
}

/// Body of `POST /api/team/skills/share` and `/api/team/skills/unshare`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillShareRequest {
    /// The skill's name, as the person's skills list shows it.
    pub name: String,
    /// `everyone` (Everywhere) or a team Space's name. Stop sharing leaves
    /// it out: a skill is shared in one place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The person said yes to replacing a team's copy that holds a
    /// teammate's accepted change; without it such a share is refused
    /// (`teammate_change`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replace: bool,
}

/// Answer to a skill share or stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillShareAnswer {
    pub name: String,
    pub space: String,
    /// `shared`, `updated` (a new version of a skill already shared there),
    /// `unchanged` (the team's copy already reads so) or `stopped`.
    pub outcome: String,
}

// ── A teammate offers a change to a shared skill (UX-SKILL-SHARE-4) ────

/// Body of `POST /team/v1/library/skills/offers` on a team server: a
/// member offers the whole new copy of one skill the team's owner shares in
/// a place they may read. It waits for the owner's decision and changes
/// nothing before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamSkillOffer {
    /// The shared skill's name.
    pub name: String,
    /// The team's version the member changed ([`TeamSharedSkill::revision`]).
    #[serde(default)]
    pub base: Option<String>,
    /// Every file of the new copy, by path.
    pub files: Vec<TeamProjectSkillFile>,
    /// The member's AI tool sends it, by the member's own key: a label for
    /// the owner, not a proof.
    #[serde(default)]
    pub by_ai_tool: bool,
}

/// What a skill offer recorded, or which one was taken back. Offering the
/// same copy on the same version again answers the same `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillOfferReceipt {
    pub id: String,
    pub name: String,
    /// `everyone` (Everywhere) or the team Space's name.
    pub space: String,
}

/// Why a skill offer (or taking one back) was refused; nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamSkillOfferCode {
    /// No shared skill of that name the member may read; for taking back,
    /// no open offer of theirs with that id.
    NotFound,
    /// The team's copy changed since the member received it.
    Stale,
    /// The copy is the team's copy already.
    SameText,
    /// A version of the skill is not on the server's disk yet.
    Unreadable,
    /// With the new copy, the place would hold more text than it may.
    PlaceFull,
    /// This computer has no copy of the skill to offer (on the member's
    /// computer only).
    NoCopy,
    /// This computer has more than one changed copy, and they differ (on
    /// the member's computer only).
    CopiesDiffer,
    /// No top-level `SKILL.md`.
    NoSkillMd,
    /// A file that can run.
    RunnableFile,
    /// A file that is not `.md` or `.txt` text.
    NotText,
    /// A file whose path leaves the skill's folder.
    UnsafePath,
    /// Characters a reader cannot see.
    HiddenText,
    /// `SKILL.md` sets more than its name and description.
    ExtraSettings,
    /// `SKILL.md` has no front matter with its name and a description.
    FrontMatter,
    /// A line looks like a password or key.
    LooksLikeKey,
    /// More files or text than a shared skill may hold.
    TooLarge,
}

/// The refusal body of the team server's skill offer routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillOfferRefusal {
    pub code: TeamSkillOfferCode,
    /// What happened and what to do next, in plain words.
    pub error: String,
    /// With `stale`: the team's version now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<String>,
}

/// One of the member's own skill offers and where it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillOwnOffer {
    pub id: String,
    /// The skill's name.
    pub name: String,
    /// `everyone` (Everywhere) or the team Space's name.
    pub space: String,
    pub offered_at: String,
    pub state: TeamRulesOfferState,
}

/// A change a teammate offers to one of the skills the owner shares, as
/// the owner's list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillHostOffer {
    pub id: String,
    /// The skill's name.
    pub name: String,
    /// `everyone` (Everywhere) or the team Space's name.
    pub space: String,
    /// The member's recorded name, when one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    /// The member's AI tool sent it (the member says so).
    #[serde(default)]
    pub by_ai_tool: bool,
    /// The owner made it as a person: their own change, not a teammate's.
    #[serde(default)]
    pub by_owner: bool,
    /// The team's copy changed after this was offered (or is no longer
    /// shared): it can only be set aside.
    #[serde(default)]
    pub stale: bool,
    /// The skill is no longer shared: `changes` is empty, and it can only
    /// be set aside.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_shared: bool,
    pub offered_at: String,
    /// Each file it changes: before and after (`""` for a file it adds or
    /// takes away).
    pub changes: Vec<TeamSkillFileChange>,
}

/// One file a skill offer changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillFileChange {
    pub path: String,
    /// The file now; `""` when the offer adds it.
    pub before: String,
    /// The file after; `""` when the offer takes it away.
    pub after: String,
}

/// Answer to `POST /api/team/skills/offers/{id}/decision` on the computer
/// that hosts the team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillOfferDecision {
    pub name: String,
    /// `everyone` (Everywhere) or the team Space's name.
    pub space: String,
    pub accepted: bool,
}

/// Body of `POST /api/team/skills/offer` on a teammate's computer: offer
/// the team's owner a new copy of one shared skill. The person or their AI
/// tool may send it; it changes nothing until the owner accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamSkillOfferRequest {
    /// The team's name or address; needed when this computer is on more
    /// than one team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The shared skill's name.
    pub name: String,
    /// The new copy's files. Left out, the copy on this computer: the
    /// person's own skill of that name, else the team's copy they changed
    /// in an AI tool's skills folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<TeamProjectSkillFile>>,
}

/// What the team server did with a skill offer, or with taking one back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TeamSkillOfferOutcome {
    /// The offer waits for the owner's decision.
    Sent {
        id: String,
        name: String,
        space: String,
    },
    /// The member's own waiting offer is gone.
    Withdrawn {
        id: String,
        name: String,
        space: String,
    },
    /// Nothing was written on the team server.
    Refused {
        code: TeamSkillOfferCode,
        /// What happened and what to do next.
        error: String,
        /// With `stale`: the team's copy now, as this computer just
        /// received it, to redraft from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current_files: Option<Vec<TeamProjectSkillFile>>,
    },
}

/// Answer to `POST /api/team/skills/offer` and its withdraw route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSkillOfferAnswer {
    /// The team's name, as the server last said. `None` until it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The team server's address.
    pub url: String,
    /// The offer went as the person's AI tool.
    #[serde(default)]
    pub by_ai_tool: bool,
    #[serde(flatten)]
    pub outcome: TeamSkillOfferOutcome,
}

/// Answer to `GET /api/team/rules/received` on a member's computer: the
/// team Rules this computer last received from each team it is on. A
/// team's Everywhere rules go into the person's AI tools' own rule files
/// unless switched off; each project's rules go into the local rule files
/// Wenlan keeps for a copy of that project's repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesReceived {
    pub teams: Vec<TeamRulesReceivedTeam>,
    /// This computer is a team's server (or set up to be one). It receives
    /// nothing from its own team; its Rules are the host's own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hosts_team: bool,
    /// Tool sync is off on this computer, so no team rules reach the AI
    /// tools' files. Wenlan never turns it on by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tool_sync_off: bool,
}

/// One team's Rules as this computer last received them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesReceivedTeam {
    /// The team's name, as the server last said. `None` until it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The team server's address.
    pub url: String,
    /// When the server last answered with the team's Rules; `None` when it
    /// never has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    /// Whether the server could be reached the last time this computer
    /// asked. When it could not, `scopes` are the ones received before.
    pub reachable: bool,
    /// This computer has not asked the server yet, so `reachable` says
    /// nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_asked: bool,
    /// As [`TeamMembershipInfo::link_ended`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub link_ended: bool,
    pub scopes: Vec<TeamRulesReceivedScope>,
    /// Pages this computer did not take, with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<TeamRulesRefusedScope>,
    /// The person switched this team's Everywhere rules off on this
    /// computer: they are still received and listed, but kept out of the
    /// AI tools' files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub everywhere_off: bool,
    /// This member's own offers to the team's Rules and where each stands,
    /// as last received.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<TeamRulesOwnOffer>,
    /// This member's own offers of a change to a shared skill and where
    /// each stands, as last received (UX-SKILL-SHARE-4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_offers: Vec<TeamSkillOwnOffer>,
    /// The skills the team's owner shared, by name, and where each applies
    /// (UX-SKILL-SHARE-2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<TeamRulesReceivedSkill>,
    /// Shared skills this computer did not take, with why; never their
    /// files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused_skills: Vec<TeamRulesRefusedSkill>,
}

/// One skill a team's owner shared that this computer received.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesReceivedSkill {
    pub name: String,
    pub place: TeamRulesPlace,
    /// Why the team's skill is not put where it applies on this computer,
    /// when it is not; `None` when nothing holds it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<TeamSkillHeld>,
    /// What the skill says it does: its SKILL.md description, when it
    /// has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its SKILL.md text, for the person to read the team's skill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// When the team's owner shared this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// The repository a team Space's skill goes to. Not sent: the daemon
    /// uses it to match what each copy of that repository here did.
    #[serde(skip)]
    pub repo_id: Option<String>,
}

/// Why a received team skill is not put where it applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamSkillHeld {
    /// The person (or, for a project, the repository) already has a skill
    /// of that name, and theirs is used.
    YoursUsed,
    /// Another team, or another team Space for the same repository, shares
    /// a skill of the same name, so neither is put there.
    SameName,
    /// A skills folder where it would go could not be read (a linked or
    /// unreadable folder), so Wenlan put nothing there.
    FolderUnreadable,
}

/// A shared skill this computer kept out, without its name or files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesRefusedSkill {
    pub place: TeamRulesPlace,
    pub reason: TeamSkillRefusal,
}

/// Why a received shared skill was kept out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamSkillRefusal {
    /// A line, path or its name looks like a password or key.
    KeyLike,
    /// It is not plain text in the shared skill format (a file that can
    /// run, settings beyond a name and description, a file that is not
    /// .md or .txt, or one too large).
    NotText,
    /// The place already holds as many skills, or as much text, as one
    /// place may share.
    PlaceFull,
}

/// `PUT /api/team/rules/everywhere`: keep one team's Everywhere rules in
/// this computer's AI tools' files, or keep them out. `team` is the team's
/// name or address; it may be left out when this computer is on one team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesEverywhereRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    pub on: bool,
}

/// What `PUT /api/team/rules/everywhere` changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesEverywhereAnswer {
    /// The team's name, as the server last said. `None` until it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The team server's address.
    pub url: String,
    pub on: bool,
    /// Tool sync is off on this computer, so nothing reaches the AI tools'
    /// files either way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tool_sync_off: bool,
    /// How many of the team's Everywhere rules are locked: they stay in the
    /// AI tools' files even with the switch off (UX-RULE-SHARE-9).
    #[serde(default, skip_serializing_if = "is_no_count")]
    pub locked_stay: usize,
}

fn is_no_count(count: &usize) -> bool {
    *count == 0
}

/// The team server's plain refusals of an admin's review of offered
/// changes. An admin's own Wenlan passes on only these words; anything else
/// a team server says is logged and replaced by one of them.
pub mod team_review {
    /// The refusal to a member who is neither the owner nor an admin.
    pub const NOT_GOVERNOR: &str = "Only the team's owner or an admin decides offered changes to the team's rules. To change a rule, offer a change: wenlan team rules offer --space NAME FILE";
    /// A change that is not waiting on a page the caller may decide.
    pub const NO_SUCH_CHANGE: &str = "No change with that ID is waiting on the team's rules you decide. See the waiting changes with: wenlan team rules proposals";
    pub const ALREADY_DECIDED: &str =
        "This change was already decided. See the waiting changes with: wenlan team rules proposals";
    pub const CHANGED_SINCE: &str = "The team's rules changed after this was offered, so it cannot be accepted. Choose Not now, and the change can be offered again on the new rules.";
    pub const LOOKS_LIKE_KEY: &str = "This change has a line that looks like a password or key, so it cannot be accepted. Choose Not now.";
    pub const NOT_ACCEPTABLE: &str =
        "This change cannot be accepted as it is, so nothing changed. Choose Not now.";
    pub const PAGE_UNREADABLE: &str = "The team's Rules page for this change cannot be read right now, so nothing changed. Try again in a minute.";

    /// Whether `reason` is exactly one of the refusals above.
    pub fn is_known(reason: &str) -> bool {
        [
            NOT_GOVERNOR,
            NO_SUCH_CHANGE,
            ALREADY_DECIDED,
            CHANGED_SINCE,
            LOOKS_LIKE_KEY,
            NOT_ACCEPTABLE,
            PAGE_UNREADABLE,
            LOCKED_RULE_REMOVED,
            super::team_lock::LOCKS_UNREADABLE,
        ]
        .contains(&reason)
    }

    /// An accept that would take a locked rule off the page.
    pub const LOCKED_RULE_REMOVED: &str = super::team_lock::LOCKED_RULE_REMOVED;
}

/// The plain refusals and notes of locking or unlocking a team rule. They
/// name no team, rule or text, so an admin's own Wenlan passes on only
/// these words and an AI tool may be told them as they are; anything else a
/// team server says is logged and replaced by one of them.
pub mod team_lock {
    /// To an AI tool, or any caller on this computer but the person.
    pub const ONLY_THE_PERSON: &str = "Only the person can lock or unlock a team rule. They run: wenlan team rules lock \"HEADING\" --space everyone --reason safety (to unlock: wenlan team rules unlock \"HEADING\" --space everyone)";
    /// To a member who is neither the team's owner nor an admin.
    pub const NOT_GOVERNOR: &str = "Only the team's owner or an admin can lock or unlock a team rule. To change it, offer a change: wenlan team rules offer --space NAME FILE";
    /// To an AI tool's own key on the team server.
    pub const TOOL_KEY: &str = "An AI tool's own key cannot lock or unlock a team rule. The person does it from their own computer.";
    /// To a browser session older than a few minutes.
    pub const SIGN_IN_AGAIN: &str =
        "To lock or unlock a team rule, sign in again on this page, then choose again.";
    /// The text before the first heading, or no heading at all.
    pub const NO_HEADING: &str = "Only a rule under a ## heading can be locked. Give it a heading in the team's rules first.";
    /// A heading longer than one line of 200 characters.
    pub const HEADING_TOO_LONG: &str =
        "A rule's heading is one line of at most 200 characters, so nothing was locked.";
    pub const LOOKS_LIKE_KEY: &str =
        "That heading looks like a password or key, so it cannot be locked.";
    /// The page has no approved version, or no page by that name is kept.
    pub const NO_RULES_THERE: &str = "The team has no approved rules there to lock. See the team's rules with: wenlan team rules received (on the computer that hosts the team: wenlan team rules shared)";
    /// The approved page has no group under that heading.
    pub const NOT_ON_PAGE: &str = "The team's approved rules there have no rule under that heading, so nothing was locked. See the team's rules with: wenlan team rules received (on the computer that hosts the team: wenlan team rules shared)";
    pub const REPEATED: &str = "That heading appears more than once in the team's rules there, so Wenlan cannot tell which rule to lock. Give each its own heading first.";
    /// The approved page moved on since the person read it.
    pub const STALE: &str = "The team's rules changed since you read them, so nothing was locked. See them again with: wenlan team rules received (on the computer that hosts the team: wenlan team rules shared)";
    /// The page reads one way as Markdown and another as rule groups (an
    /// underlined heading, an open code block), so a lock would not hold.
    pub const PAGE_UNCLEAR: &str = "Wenlan cannot tell where each rule on that page ends, so a lock there would not hold and nothing was locked. Write every heading in the team's rules as a line that starts with # or ##, close any open code block, then lock again.";
    /// A lock, an unlock or an Undo, after someone else locked or unlocked
    /// the same rule.
    pub const CHANGED_SINCE: &str = "Someone else locked or unlocked this rule since you last saw it, so nothing changed. See how it is now with: wenlan team rules received (on the computer that hosts the team: wenlan team rules shared)";
    /// A lock or unlock request that cannot be read, or does not say what
    /// lock the person saw.
    pub const INCOMPLETE: &str = "This request to lock or unlock a team rule does not say what lock the person saw, so nothing changed. Update Wenlan on the computer that sent it, then try again.";
    /// The team server's list holds more than one lock for that heading.
    pub const LOCKED_TWICE: &str = "The team's list of locks holds this rule more than once, so nothing changed. The team's owner takes every copy off on the computer that hosts the team with: wenlan team rules unlock \"HEADING\" --space NAME";
    /// The team server's list of locks is damaged or cannot be read.
    pub const LOCKS_UNREADABLE: &str = "The team server cannot read its list of locked rules, so nothing changed. The team's owner checks the computer that hosts the team, then tries again.";
    /// An accept (or a take-back) that would take a locked group off the
    /// page, as a team server says it to an admin's own Wenlan.
    pub const LOCKED_RULE_REMOVED: &str =
        "This change takes out a locked rule. Unlock it first, then accept.";
    /// Told once with each new lock.
    pub const OLDER_MEMBERS: &str =
        "Teammates on an older Wenlan get it as an ordinary team rule until they update.";
    /// A team server from before rules could be locked.
    pub const TEAM_SERVER_TOO_OLD: &str = "The team server is too old to lock rules, so nothing changed. The team's owner updates Wenlan on the computer that hosts the team, then tries again.";

    /// Whether `reason` is exactly one of the team server's refusals above.
    pub fn is_known(reason: &str) -> bool {
        [
            NOT_GOVERNOR,
            TOOL_KEY,
            SIGN_IN_AGAIN,
            NO_HEADING,
            HEADING_TOO_LONG,
            LOOKS_LIKE_KEY,
            NO_RULES_THERE,
            NOT_ON_PAGE,
            REPEATED,
            STALE,
            LOCKS_UNREADABLE,
            PAGE_UNCLEAR,
            CHANGED_SINCE,
            LOCKED_TWICE,
            INCOMPLETE,
        ]
        .contains(&reason)
    }
}

/// The fixed refusals of choosing a team on this computer (`--team`), of
/// an offer on the team's own host, and of an offer the team server did not
/// take. They name no team, address or text,
/// so an AI tool may be told them as they are.
pub mod team_choice {
    pub const ON_NO_TEAM: &str =
        "This computer is on no team. Join one with: wenlan team join <INVITE LINK>";
    pub const SEVERAL_TEAMS: &str = "This computer is on more than one team. Name one with --team.";
    pub const NO_SUCH_TEAM: &str =
        "This computer is on no team of that name. See your teams with: wenlan team rules received";
    pub const NAME_CLASH: &str =
        "More than one team has that name. Name it by its address instead.";
    /// An offer on the computer that hosts the team: its Rules change there.
    pub const OFFER_ON_THE_HOST: &str = "This computer hosts the team, so its rules change here: wenlan team rules propose --space NAME FILE";
    /// An offer the team server refused because this computer's member key
    /// was removed or replaced.
    pub const MEMBER_KEY_REVOKED: &str = "The team server no longer accepts this computer's member key, so nothing was sent. The person asks the team's owner for a new invite, then joins again with: wenlan team join <INVITE LINK>";
    /// An offer that did not reach the team server, or got no usable answer.
    pub const TEAM_SERVER_UNREACHABLE: &str = "The team server could not be reached or did not answer, so nothing was sent. Try again later.";
    /// An offer to a team server from before members could send offers.
    pub const TEAM_SERVER_TOO_OLD: &str = "The team server is too old to take rule change offers, so nothing was sent. The team's owner updates Wenlan on the computer that hosts the team; then offer the change again.";
    /// A skill offer on the computer that hosts the team: its skills
    /// change there.
    pub const SKILL_OFFER_ON_THE_HOST: &str = "This computer hosts the team, so its skills change here: wenlan team skills share NAME --everywhere";
    /// A skill offer to a team server from before members could offer
    /// skill changes.
    pub const SKILL_TEAM_SERVER_TOO_OLD: &str = "The team server is too old to take skill change offers, so nothing was sent. The team's owner updates Wenlan on the computer that hosts the team; then offer the change again.";

    /// A decision (or the list of waiting changes) for a team server from
    /// before an admin, or an owner on their own computer, could decide.
    pub const TEAM_SERVER_TOO_OLD_TO_DECIDE: &str = "The team server is too old to take an admin's decisions, so nothing changed. The team's owner updates Wenlan on the computer that hosts the team; until then the owner decides there.";
    /// The waiting changes of a team server that could not be reached.
    pub const REVIEW_UNREACHABLE: &str = "The team server could not be reached or did not answer, so its waiting changes are not shown and nothing changed. Try again later.";
    /// A decision or list refused because this computer's member key was
    /// removed or replaced.
    pub const REVIEW_KEY_REVOKED: &str = "The team server no longer accepts this computer's member key, so nothing changed. The person asks the team's owner for a new invite, then joins again with: wenlan team join <INVITE LINK>";

    /// Whether `reason` is exactly one of the refusals above.
    pub fn is_fixed(reason: &str) -> bool {
        [
            ON_NO_TEAM,
            SEVERAL_TEAMS,
            NO_SUCH_TEAM,
            NAME_CLASH,
            OFFER_ON_THE_HOST,
            MEMBER_KEY_REVOKED,
            TEAM_SERVER_UNREACHABLE,
            TEAM_SERVER_TOO_OLD,
            SKILL_OFFER_ON_THE_HOST,
            SKILL_TEAM_SERVER_TOO_OLD,
            TEAM_SERVER_TOO_OLD_TO_DECIDE,
            REVIEW_UNREACHABLE,
            REVIEW_KEY_REVOKED,
            super::team_lock::TEAM_SERVER_TOO_OLD,
        ]
        .contains(&reason)
    }
}

/// Body of `POST /api/team/rules/offer` on a teammate's computer: offer the
/// whole new text of one of a team's Rules pages to its owner. The person
/// or their AI tool may send it; it changes nothing until the owner
/// accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRulesOfferRequest {
    /// The team's name or address; needed when this computer is on more
    /// than one team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// `everyone` for the team-wide page, else the team Space's name.
    pub space: String,
    /// The whole new text of the page.
    pub markdown: String,
}

/// Body of `POST /api/team/rules/offer/{id}/withdraw`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamRulesOfferWithdrawRequest {
    /// The team's name or address; needed only when this computer is on
    /// more than one team and has not received the offer in its list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// What the team server did with an offer, or with taking one back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TeamRulesOfferOutcome {
    /// The offer waits for the owner's decision.
    Sent { id: String, space: String },
    /// The member's own waiting offer is gone.
    Withdrawn { id: String, space: String },
    /// Nothing was written on the team server.
    Refused {
        code: TeamRulesOfferCode,
        /// The team server's own words.
        error: String,
        /// With `stale`: the page's approved text now, as this computer
        /// just received it, to redraft from. `None` when it could not be
        /// read, or the page has no rules.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current_markdown: Option<String>,
    },
}

/// Answer to `POST /api/team/rules/offer` and its withdraw route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesOfferAnswer {
    /// The team's name, as the server last said. `None` until it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The team server's address.
    pub url: String,
    /// The offer went as the person's AI tool (the request was not the
    /// person's own).
    #[serde(default)]
    pub by_ai_tool: bool,
    #[serde(flatten)]
    pub outcome: TeamRulesOfferOutcome,
}

/// One received Rules page and where its rules apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesReceivedScope {
    pub place: TeamRulesPlace,
    pub markdown: String,
    /// When this version was approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// The approved version received. The team's owner or an admin names
    /// it to lock a rule on this page from this computer
    /// ([`TeamRuleLockRequest::head`]). `None` for a page that came without
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The rule groups on this page the team locked, each by its `##`
    /// heading, with why, who and when (UX-RULE-SHARE-9). They are written
    /// last in the AI tools' files, say they win, and stay on when the
    /// team's Everywhere rules are off here. Only locks whose group stands
    /// once on `markdown` are listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<TeamRuleLock>,
    /// Locks the team sent that do not hold on `markdown`, listed only for
    /// the team's owner or an admin, who can still take them off. Members
    /// receive those groups as ordinary rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inactive: Vec<TeamRuleLock>,
}

/// Where a team's Rules page applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TeamRulesPlace {
    /// The team-wide page: in every project.
    Everywhere,
    /// One team Space's page: in the repository the team linked to it.
    Project {
        space: String,
        repository: TeamRulesRepository,
    },
}

/// Whether this computer has the repository a team Space's Rules go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRulesRepository {
    /// The team server linked no repository to this Space yet.
    NotLinked,
    /// A copy of the repository is on this computer.
    Here,
    /// No copy of the repository is on this computer that Wenlan knows of.
    NotHere,
}

/// A received Rules page this computer kept out, without its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRulesRefusedScope {
    pub place: TeamRulesPlace,
    pub reason: TeamRulesRefusal,
}

/// Why a received Rules page was kept out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRulesRefusal {
    /// A line (or the Space's name) looks like a password or key.
    KeyLike,
    /// The page is larger than a stored page version may be.
    TooLarge,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamRulesShareRequest {
    pub space: String,
    pub heading: String,
    /// The page's `head` from the read the person decided on; the change is
    /// refused (`changed`) once the page moved on. `null` for a page that
    /// had no version.
    #[serde(default)]
    pub head: Option<String>,
    /// The rule's text under its heading as the person saw it (the tile's
    /// body). A share needs it and is refused (`rule_changed`) when the
    /// rule no longer reads so; stop sharing leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}
