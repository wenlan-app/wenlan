// SPDX-License-Identifier: Apache-2.0

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use wenlan_format::format::page::Locator;
use wenlan_format::memory_version::MemVersion;
use wenlan_format::version::{self, AuthorKind};

use crate::{arguments, matches_space, memory_title, Connection, Copy, Page, Reply, BAD_ARGUMENTS};

#[derive(Deserialize)]
struct PageArgs {
    page_id: String,
}

#[derive(Deserialize)]
struct ListArgs {
    #[serde(alias = "domain")]
    space: Option<String>,
    status: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Serialize)]
struct BasisRef<'a> {
    page_id: &'a str,
    title: &'a str,
    state: &'static str,
    from_version: i64,
    to_version: Option<i64>,
    minor_only: bool,
}

impl Page {
    pub(super) fn modified(&self) -> &str {
        self.at.page.modified.as_deref().unwrap_or(&self.at.meta.ts)
    }

    fn creation_kind(&self) -> &'static str {
        match self.at.meta.author.kind {
            AuthorKind::Ai => "distilled",
            _ => "authored",
        }
    }
}

// The sync writer also emits unversioned wenlan:<id> for older citations.
fn target(locator: &Locator) -> Option<&str> {
    match locator {
        Locator::Wenlan { id, .. } => Some(id),
        Locator::Other(text) => text.strip_prefix("wenlan:"),
    }
}

impl Copy {
    fn page(&self, grant: &Connection, args: &str) -> Result<&Page, &'static str> {
        let args: PageArgs = arguments(args)?;
        self.pages
            .get(&args.page_id)
            .filter(|page| grant.sees(page.at.space()))
            .ok_or("No page with that id. Search again to find it.")
    }

    /// Resolve only against visible heads. The label in the file may name an
    /// old or private source. Never copy it, or an unresolved locator, out.
    fn sources<'a>(&'a self, grant: &Connection, page: &Page) -> BTreeMap<u32, &'a MemVersion> {
        page.at
            .page
            .citations
            .iter()
            .filter_map(|citation| {
                let memory = self.memories.get(target(&citation.locator)?)?;
                (memory.file.space.as_deref() == page.at.space()
                    && self.memory_visible(grant, memory))
                .then_some((citation.marker, memory))
            })
            .collect()
    }

    fn basis<'a>(&'a self, grant: &Connection, page: &'a Page) -> Vec<BasisRef<'a>> {
        page.at
            .page
            .basis
            .iter()
            .filter_map(|line| {
                let (id, version) = match &line.locator {
                    Locator::Wenlan { id, version } => (id.as_str(), *version),
                    // The synced form deliberately drops the local version.
                    // It cannot establish a basis state or confirmed version.
                    Locator::Other(_) => return None,
                };
                let other = self.pages.get(id).filter(|p| grant.sees(p.at.space()))?;
                Some(BasisRef {
                    page_id: id,
                    title: &other.at.page.title,
                    state: if other.revision == version {
                        "ok"
                    } else {
                        "pending"
                    },
                    from_version: version,
                    to_version: Some(other.revision),
                    minor_only: false,
                })
            })
            .collect()
    }

    pub(super) fn page_sources(&self, grant: &Connection, args: &str) -> Reply {
        let page = self.page(grant, args)?;
        let sources: Vec<_> = unique(self.sources(grant, page).into_values())
            .map(|m| {
                json!({
                    "source_id": m.file.id,
                    "memory": {
                        "title": memory_title(m),
                        "content": self.redact_links(grant, &m.file.text),
                        "is_archived": false,
                        "pending_revision": false,
                    }
                })
            })
            .collect();
        Ok(json!({"page_id": page.at.page.id, "sources": sources}))
    }

    pub(super) fn read_page(&self, grant: &Connection, args: &str) -> Reply {
        let page = self.page(grant, args)?;
        let file = &page.at.page;
        let by_marker = self.sources(grant, page);
        let citations = citations(&file.body, &by_marker);
        let mut ids = Vec::new();
        let mut sources = Vec::new();
        for m in unique(by_marker.into_values()) {
            ids.push(&m.file.id);
            sources.push(read_source(self, grant, m));
        }
        let basis = self.basis(grant, page);

        // read_page is the trimmed standard reply. Unlike get_page_sources,
        // its sources carry the link and the memory's visible metadata.
        let mut details = json!({
            "id": file.id,
            "title": file.title,
            "content": self.redact_links(grant, &file.body),
            "source_memory_ids": ids,
            "version": page.revision,
            "status": "active",
            "created_at": file.created.as_deref().unwrap_or(&page.at.meta.ts),
            "last_compiled": page.modified(),
            "last_modified": page.modified(),
            "sources_updated_count": 0,
            "user_edited": page.at.meta.author.kind == AuthorKind::Person,
            "creation_kind": page.creation_kind(),
            "review_status": "unconfirmed",
            "review_required": page.at.meta.locked,
            "source_count": ids.len(),
            "basis_count": basis.len(),
        });
        if let Some(space) = page.at.space() {
            details["space"] = space.into();
        }
        let tags = page_tags(&file.tags, &file.body);
        if !tags.is_empty() {
            details["tags"] = json!(tags);
        }
        if !citations.is_empty() {
            details["citations"] = Value::Array(citations);
        }
        let mut reply = json!({"page": details, "okf": null, "sources": sources});
        if !basis.is_empty() {
            reply["basis"] = json!(basis);
        }
        Ok(reply)
    }

    pub(super) fn list_pages(&self, grant: &Connection, args: &str) -> Reply {
        let args: ListArgs = arguments(args)?;
        let limit = args.limit.unwrap_or(50);
        let offset = args.offset.unwrap_or(0);
        if !(1..=200).contains(&limit) {
            return Err("limit must be between 1 and 200");
        }
        let mut pages: Vec<_> = self
            .pages
            .values()
            .filter(|p| {
                args.status.as_deref().unwrap_or("active") == "active"
                    && grant.sees(p.at.space())
                    && matches_space(p.at.space(), args.space.as_deref())
            })
            .collect();
        pages.sort_by_key(|p| Reverse(p.modified()));
        let rows: Vec<_> = pages
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|page| {
                let count = unique(self.sources(grant, page).into_values()).count();
                let mut row = json!({
                    "page_id": page.at.page.id,
                    "title": page.at.page.title,
                    "summary": null,
                    "space": page.at.space(),
                    "status": "active",
                    "last_modified": page.modified(),
                    "stale_reason": null,
                    "storage_path": null,
                    "creation_kind": page.creation_kind(),
                    "source_count": count,
                    "review_required": page.at.meta.locked,
                });
                let mut basis = self.basis(grant, page);
                basis.retain(|line| line.state != "ok");
                if !basis.is_empty() {
                    row["basis_pending"] = basis.len().into();
                    row["basis"] = json!(basis);
                }
                row
            })
            .collect();
        let count = rows.len();
        let end = offset.checked_add(count).ok_or(BAD_ARGUMENTS)?;
        let mut reply = json!({"count": count, "pages": rows});
        if count == limit {
            reply["total_at_least"] = end.into();
            reply["next_offset"] = end.into();
        } else if count > 0 || offset == 0 {
            reply["total"] = end.into();
        } else {
            reply["total_at_most"] = offset.into();
        }
        Ok(reply)
    }
}

fn page_tags(front: &[String], body: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |tag: &str| {
        let tag = tag.trim().trim_start_matches('#').trim_end_matches('/');
        if !tag.is_empty()
            && tag
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))
            && !tag.chars().all(|c| c.is_ascii_digit())
            && seen.insert(tag.to_lowercase())
        {
            tags.push(tag.to_owned());
        }
    };
    for tag in front {
        add(tag);
    }
    let mut fence = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let mut inline = false;
        for (at, c) in line.char_indices() {
            if c == '`' {
                inline = !inline;
                continue;
            }
            if c != '#'
                || inline
                || !line[..at]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace)
            {
                continue;
            }
            let rest = &line[at + 1..];
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/')))
                .unwrap_or(rest.len());
            add(&rest[..end]);
        }
    }
    tags
}

fn unique<'a>(
    sources: impl Iterator<Item = &'a MemVersion>,
) -> impl Iterator<Item = &'a MemVersion> {
    let mut seen = BTreeSet::new();
    sources.filter(move |m| seen.insert(m.file.id.as_str()))
}

/// Markers index the original prose, even when a hidden citation is skipped.
fn citations(body: &str, sources: &BTreeMap<u32, &MemVersion>) -> Vec<Value> {
    let mut results = Vec::new();
    let mut occurrence = 0;
    for tail in body.split('[').skip(1) {
        let Some((number, _)) = tail.split_once(']') else {
            continue;
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        occurrence += 1;
        if let Some((marker, memory)) = number
            .parse::<u32>()
            .ok()
            .and_then(|n| sources.get(&n).map(|m| (n, m)))
        {
            results.push(json!({
                "occurrence": occurrence,
                "marker": marker,
                "source_kind": "memory",
                "locator": memory.file.id,
                "status": "unevaluated",
            }));
        }
    }
    results
}

fn read_source(copy: &Copy, grant: &Connection, m: &MemVersion) -> Value {
    let file = &m.file;
    let mut memory = json!({
        "source_id": file.id,
        "title": memory_title(m),
        "content": copy.redact_links(grant, &file.text),
        "confirmed": file.confirmed,
        "pinned": file.pinned,
        "last_modified": version::ts_key(&m.meta.ts).map_or(0, |ts| ts.timestamp()),
        "is_archived": false,
        "is_recap": file.recap,
        "pending_revision": false,
    });
    for (key, value) in [
        ("memory_type", &file.kind),
        ("space", &file.space),
        ("source_agent", &file.agent),
        ("source_text", &file.source_text),
        ("session_id", &file.session),
    ] {
        if let Some(value) = value {
            memory[key] = if key == "source_text" {
                copy.redact_links(grant, value).into()
            } else {
                value.as_str().into()
            };
        }
    }
    if let Some(fields) = &file.fields {
        if let Ok(fields) = serde_json::to_string(fields) {
            memory["structured_fields"] = fields.into();
        }
    }
    json!({
        "source": {"memory_source_id": file.id, "linked_at": 0},
        "memory": memory,
    })
}
