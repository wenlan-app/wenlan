// SPDX-License-Identifier: Apache-2.0
//! One synced copy, supplied by the host as relative paths and bytes.
//! Finish the whole copy before calling any tools. A refusal is permanent
//! for this instance. A new copy needs a new library.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Value};
use wenlan_format::memory_version::{self, MemVersion};
use wenlan_format::version::{self, PageVersion, Versioned};

mod pages;
mod recall;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(target_arch = "wasm32")]
mod wasm;

const MAX_ITEMS: usize = 10_000;
const MAX_FILE: usize = 5_000_000;
const MAX_BYTES: usize = 300_000_000;
const TOO_LARGE: &str = "This library is too large for online access.";
const DENIED: &str = "This connection cannot read this online copy.";
const OFFLINE: &str = "Your computer is off. Nothing was saved. Try again when it is on.";
const INCOMPLETE: &str = "The library did not arrive whole. Try again.";
const ACCESS_FILE: &str = "wenlan-online.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    link: String,
    connections: Vec<Connection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    id: String,
    space: String,
    kind: Kind,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Read,
    Write,
}

impl Access {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let access: Self = serde_json::from_slice(bytes).ok()?;
        let mut ids = BTreeSet::new();
        if access.link.trim().is_empty()
            || access
                .connections
                .iter()
                .any(|c| c.id.trim().is_empty() || c.space.trim().is_empty() || !ids.insert(&c.id))
        {
            return None;
        }
        Some(access)
    }
}

impl Connection {
    fn sees(&self, space: Option<&str>) -> bool {
        self.space == "*" || space == Some(self.space.as_str())
    }
}

struct Versions<V> {
    whole: Vec<V>,
    broken: BTreeSet<String>,
}

impl<V> Default for Versions<V> {
    fn default() -> Self {
        Self {
            whole: Vec::new(),
            broken: BTreeSet::new(),
        }
    }
}

impl<V: Versioned> Versions<V> {
    fn add(&mut self, sha: &str, version: Option<V>) {
        if let Some(version) = version {
            self.whole.push(version);
        } else {
            self.broken.insert(sha.to_owned());
        }
    }

    fn newest(mut self, damaged: &mut bool) -> Option<(V, Vec<V>)> {
        // A good copy of a file or a successor naming it settles a damaged
        // version. Otherwise it might be the head. Never fall back to old text.
        for v in &self.whole {
            self.broken.remove(v.sha());
            for parent in v.parents() {
                self.broken.remove(parent);
            }
        }
        if !self.broken.is_empty() {
            *damaged = true;
            return None;
        }
        let winner = version::head_of(&self.whole)?.winner;
        let index = self.whole.iter().position(|v| std::ptr::eq(v, winner))?;
        Some((self.whole.swap_remove(index), self.whole))
    }
}

#[derive(Default)]
struct Loading {
    bytes: usize,
    access: Option<Access>,
    pages: BTreeMap<String, Versions<PageVersion>>,
    memories: BTreeMap<String, Versions<MemVersion>>,
}

impl Loading {
    fn add(&mut self, path: &str, bytes: &[u8]) -> Result<(), &'static str> {
        if bytes.len() > MAX_FILE || bytes.len() > MAX_BYTES - self.bytes {
            return Err(TOO_LARGE);
        }
        self.bytes += bytes.len();
        if path == ACCESS_FILE {
            if self.access.is_some() {
                return Err(DENIED);
            }
            self.access = Some(Access::parse(bytes).ok_or(DENIED)?);
            return Ok(());
        }

        // A library can have a folder prefix such as "Sync data". Only the
        // access file must be at the root. Ignore other files, including
        // proposals, decisions and personal rules, after charging their bytes.
        let parts: Vec<_> = path.split('/').collect();
        let [.., version::MEMBERS_DIR, member, kind, id, name] = parts[..] else {
            return Ok(());
        };
        let (Some(sha), Some(id), Some(member)) = (
            version::version_sha(name),
            version::folder_id(id),
            version::folder_id(member),
        ) else {
            return Ok(());
        };
        match kind {
            version::PAGES_DIR => {
                let page = version::parse(name, bytes).ok().filter(|v| {
                    v.page.id.as_deref() == Some(id)
                        && v.meta.author.member == member
                        && version::file_kind(&v.meta) == kind
                });
                self.pages.entry(id.into()).or_default().add(sha, page);
            }
            version::MEMORIES_DIR => {
                let memory = memory_version::parse(name, bytes)
                    .ok()
                    .filter(|v| v.file.id == id && v.meta.author.member == member);
                self.memories.entry(id.into()).or_default().add(sha, memory);
            }
            _ => return Ok(()),
        }
        if self.pages.len() + self.memories.len() > MAX_ITEMS {
            return Err(TOO_LARGE);
        }
        Ok(())
    }

    fn finish(self) -> Result<Copy, &'static str> {
        let access = self.access.ok_or(DENIED)?;
        let mut damaged = false;
        let pages = self
            .pages
            .into_iter()
            .filter_map(|(id, versions)| {
                let (at, history) = versions.newest(&mut damaged)?;
                (!at.meta.archived).then(|| (id, Page::from_history(at, &history)))
            })
            .collect();
        let mut memories: BTreeMap<_, _> = self
            .memories
            .into_iter()
            .filter_map(|(id, versions)| {
                let (memory, _) = versions.newest(&mut damaged)?;
                (!memory.meta.deleted && memory.file.supersede_mode.as_deref() != Some("evicted"))
                    .then_some((id, memory))
            })
            .collect();
        // Resolve replacements globally too. A move must never bring the
        // superseded memory back through a narrower connection.
        let replaced: BTreeSet<_> = memories
            .values()
            .filter_map(|m| m.file.supersedes.clone())
            .collect();
        memories
            .retain(|id, m| !replaced.contains(id) && !m.file.other.contains_key("held_reason"));
        Ok(Copy {
            access,
            pages,
            memories,
            damaged,
        })
    }
}

struct Page {
    at: PageVersion,
    /// A computer's local revision number isn't synced. Count the winning
    /// parent chain in the copy, excluding concurrent edits.
    revision: i64,
}

impl Page {
    fn from_history(at: PageVersion, history: &[PageVersion]) -> Self {
        let mut parents: BTreeMap<_, _> = history
            .iter()
            .map(|v| (v.sha.as_str(), v.meta.parent.as_deref()))
            .collect();
        let mut revision = 1;
        let mut next = at.meta.parent.as_deref();
        while let Some(parent) = next.and_then(|sha| parents.remove(sha)) {
            revision += 1;
            next = parent;
        }
        Self { at, revision }
    }
}

struct Copy {
    access: Access,
    pages: BTreeMap<String, Page>,
    memories: BTreeMap<String, MemVersion>,
    damaged: bool,
}

enum State {
    Loading(Loading),
    Ready(Copy),
    Refused(&'static str),
}

pub struct Library {
    state: State,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            state: State::Loading(Loading::default()),
        }
    }
}

impl Library {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, path: &str, bytes: &[u8]) -> Result<(), &'static str> {
        let result = match &mut self.state {
            State::Loading(loading) => loading.add(path, bytes),
            State::Ready(_) => Err(INCOMPLETE),
            State::Refused(reason) => Err(*reason),
        };
        if let Err(reason) = result {
            self.state = State::Refused(reason);
        }
        result
    }

    pub fn finish(&mut self) -> Result<(), &'static str> {
        let loading = match std::mem::replace(&mut self.state, State::Refused(INCOMPLETE)) {
            State::Loading(loading) => loading,
            State::Ready(copy) => {
                self.state = State::Ready(copy);
                return Ok(());
            }
            State::Refused(reason) => {
                self.state = State::Refused(reason);
                return Err(reason);
            }
        };
        match loading.finish() {
            Ok(copy) => {
                self.state = State::Ready(copy);
                Ok(())
            }
            Err(reason) => {
                self.state = State::Refused(reason);
                Err(reason)
            }
        }
    }

    /// The tool's JSON, or a single `error` string for the host to return as
    /// a tool error. Requests cannot supply or widen a connection's grant.
    pub fn answer(
        &self,
        link: &str,
        connection: &str,
        tool: &str,
        arguments_json: &str,
        sent_at_text: &str,
    ) -> Value {
        let copy = match &self.state {
            State::Ready(copy) => copy,
            State::Refused(reason) => return json!({"error": reason}),
            State::Loading(_) => return json!({"error": INCOMPLETE}),
        };
        let Some(grant) = copy
            .access
            .connections
            .iter()
            .find(|c| copy.access.link == link && c.id == connection)
        else {
            return json!({"error": DENIED});
        };
        let result = match tool {
            "recall" => copy.recall(grant, arguments_json, sent_at_text),
            "get_page_sources" => copy.page_sources(grant, arguments_json),
            "read_page" if grant.kind == Kind::Write => copy.read_page(grant, arguments_json),
            "list_pages" if grant.kind == Kind::Write => copy.list_pages(grant, arguments_json),
            "read_page" | "list_pages" => Err(DENIED),
            _ => Err(OFFLINE),
        };
        result.unwrap_or_else(|reason| json!({"error": reason}))
    }
}

type Reply = Result<Value, &'static str>;
const BAD_ARGUMENTS: &str = "Check the tool arguments and try again.";

fn arguments<'a, T: Deserialize<'a>>(json: &'a str) -> Result<T, &'static str> {
    serde_json::from_str(json).map_err(|_| BAD_ARGUMENTS)
}

fn matches_space(space: Option<&str>, requested: Option<&str>) -> bool {
    requested
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none_or(|s| space == Some(s))
}

fn memory_title(memory: &MemVersion) -> &str {
    memory.file.title.as_deref().unwrap_or_else(|| {
        let text = memory.file.text.trim();
        text.char_indices()
            .nth(80)
            .map_or(text, |(end, _)| &text[..end])
    })
}
