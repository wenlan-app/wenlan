// SPDX-License-Identifier: Apache-2.0

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Value};
use wenlan_format::format::page::Locator;
use wenlan_format::memory_version::MemVersion;
use wenlan_format::version::{self, AuthorKind};
use wenlan_types::page_basis::BasisRef;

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
                grant
                    .sees(memory.file.space.as_deref())
                    .then_some((citation.marker, memory))
            })
            .collect()
    }

    fn basis(&self, grant: &Connection, page: &Page) -> Vec<BasisRef> {
        page.at
            .page
            .basis
            .iter()
            .filter_map(|line| {
                let Locator::Wenlan { id, version } = &line.locator else {
                    return None;
                };
                let other = self.pages.get(id).filter(|p| grant.sees(p.at.space()))?;
                Some(BasisRef {
                    page_id: id.clone(),
                    title: other.at.page.title.clone(),
                    state: if other.revision == *version {
                        "ok".into()
                    } else {
                        "pending".into()
                    },
                    from_version: *version,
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
                        "content": m.file.text,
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
            sources.push(read_source(m));
        }
        let basis = self.basis(grant, page);

        // read_page is the trimmed standard reply. Unlike get_page_sources,
        // its sources carry the link and the memory's visible metadata.
        let mut details = json!({
            "id": file.id,
            "title": file.title,
            "content": file.body,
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
        if !file.tags.is_empty() {
            details["tags"] = json!(file.tags);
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

fn read_source(m: &MemVersion) -> Value {
    let file = &m.file;
    let mut memory = json!({
        "source_id": file.id,
        "title": memory_title(m),
        "content": file.text,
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
            memory[key] = value.as_str().into();
        }
    }
    json!({
        "source": {"memory_source_id": file.id, "linked_at": 0},
        "memory": memory,
    })
}
