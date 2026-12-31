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
const PLACEHOLDER: &str = "Your online copy is not complete yet. Try again later.";
const ANSWER_TOO_LARGE: &str = "This answer is too large for online access. Try a smaller request.";
const MAX_ANSWER: usize = 250_000;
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
    fn sees(&self, _space: Option<&str>) -> bool {
        // Synced items have a Space name, not the granting computer's Space
        // ID. Names can be reused, and IDs differ between computers. Until the
        // copy carries a reliable binding, only a whole-library grant is safe.
        self.space == "*"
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
    answer_bytes: usize,
    access: Option<Access>,
    pages: BTreeMap<String, Versions<PageVersion>>,
    memories: BTreeMap<String, Versions<MemVersion>>,
}

impl Loading {
    fn add(&mut self, path: &str, bytes: &[u8]) -> Result<(), &'static str> {
        if path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.ends_with(".icloud"))
        {
            return Err(PLACEHOLDER);
        }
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
        self.answer_bytes = self
            .answer_bytes
            .saturating_add(bytes.len())
            .saturating_add(id.len());
        match kind {
            version::PAGES_DIR => {
                let page = version::parse(name, bytes)
                    .ok()
                    .filter(|v| {
                        v.page.id.as_deref() == Some(id)
                            && v.meta.author.member == member
                            && version::file_kind(&v.meta) == kind
                    })
                    .map(|mut v| {
                        truncate_title(&mut v.page.title);
                        v
                    });
                self.pages.entry(id.into()).or_default().add(sha, page);
            }
            version::MEMORIES_DIR => {
                let memory = memory_version::parse(name, bytes)
                    .ok()
                    .filter(|v| v.file.id == id && v.meta.author.member == member)
                    .map(|mut v| {
                        if let Some(title) = &mut v.file.title {
                            truncate_title(title);
                        }
                        v
                    });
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
        memories.retain(|id, m| {
            !id.starts_with("mem_earlier_")
                && !replaced.contains(id)
                && !m.file.other.contains_key("held_reason")
        });
        Ok(Copy {
            access,
            pages,
            memories,
            damaged,
            answer_bytes: self.answer_bytes,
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
    answer_bytes: usize,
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
        if arguments_json.len() > 4096 || sent_at_text.len() > 1000 || !copy.fits_answer() {
            return json!({"error": ANSWER_TOO_LARGE});
        }
        let result = match tool {
            "recall" => copy.recall(grant, arguments_json, sent_at_text),
            "get_page_sources" => copy.page_sources(grant, arguments_json),
            "read_page" if grant.kind == Kind::Write => copy.read_page(grant, arguments_json),
            "list_pages" if grant.kind == Kind::Write => copy.list_pages(grant, arguments_json),
            "read_page" | "list_pages" => Err(DENIED),
            _ => Err(OFFLINE),
        };
        let result = result.unwrap_or_else(|reason| json!({"error": reason}));
        if serde_json::to_vec(&result).map_or(true, |bytes| bytes.len() > MAX_ANSWER) {
            json!({"error": ANSWER_TOO_LARGE})
        } else {
            result
        }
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

fn truncate_title(title: &mut String) {
    if let Some((end, _)) = title.char_indices().nth(500) {
        title.truncate(end);
    }
}

impl Copy {
    // Bound allocations before constructing any JSON. Six bytes per input
    // byte covers JSON escaping; the fixed allowances cover keys and IDs.
    fn fits_answer(&self) -> bool {
        let mut size = 12_000usize.saturating_add(self.answer_bytes.saturating_mul(18));
        let longest_id = self
            .memories
            .keys()
            .chain(self.pages.keys())
            .map(String::len)
            .max()
            .unwrap_or(0);
        for m in self.memories.values() {
            size = size
                .saturating_add(m.file.text.len().saturating_mul(6))
                .saturating_add(
                    m.file
                        .source_text
                        .as_ref()
                        .map_or(0, |s| s.len().saturating_mul(6)),
                )
                .saturating_add(memory_title(m).len().saturating_mul(6))
                .saturating_add(m.file.id.len().saturating_mul(6))
                .saturating_add(1024);
        }
        for p in self.pages.values() {
            let f = &p.at.page;
            size = size
                .saturating_add(f.body.len().saturating_mul(6))
                .saturating_add(f.title.len().saturating_mul(6))
                .saturating_add(
                    f.citations
                        .len()
                        .saturating_mul(2048usize.saturating_add(longest_id.saturating_mul(6))),
                )
                .saturating_add(
                    f.basis
                        .len()
                        .saturating_mul(16_000usize.saturating_add(longest_id.saturating_mul(6))),
                )
                .saturating_add(2048);
        }
        size <= MAX_ANSWER
    }

    fn memory_visible(&self, grant: &Connection, memory: &MemVersion) -> bool {
        let mut todo = vec![memory];
        let mut seen = BTreeSet::new();
        while let Some(m) = todo.pop() {
            if !grant.sees(m.file.space.as_deref()) || !seen.insert(m.file.id.as_str()) {
                return false;
            }
            if m.file.recap {
                let Some(ids) = m
                    .file
                    .fields
                    .as_ref()
                    .and_then(|f| f.get("source_ids"))
                    .and_then(|v| v.as_sequence())
                    .filter(|ids| !ids.is_empty())
                else {
                    return false;
                };
                for id in ids {
                    let Some(source) = id.as_str().and_then(|id| self.memories.get(id)) else {
                        return false;
                    };
                    if source.file.space != m.file.space {
                        return false;
                    }
                    todo.push(source);
                }
            }
        }
        true
    }

    fn redact_links(&self, grant: &Connection, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find("wenlan://") {
            let (before, address) = rest.split_at(at);
            let end = address
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '"' | '\''))
                .unwrap_or(address.len());
            let url = &address[..end];
            let target = url
                .strip_prefix("wenlan://memory/")
                .and_then(|id| self.memories.get(id).map(|m| self.memory_visible(grant, m)))
                .or_else(|| {
                    url.strip_prefix("wenlan://page/")
                        .and_then(|id| self.pages.get(id).map(|p| grant.sees(p.at.space())))
                })
                .unwrap_or(false);
            if target {
                out.push_str(before);
                out.push_str(url);
            } else if before.ends_with("](") && address[end..].starts_with(')') {
                out.push_str(&before[..before.len() - 1]);
                rest = &address[end + 1..];
                continue;
            } else {
                out.push_str(before);
            }
            rest = &address[end..];
        }
        out.push_str(rest);
        out
    }
}
