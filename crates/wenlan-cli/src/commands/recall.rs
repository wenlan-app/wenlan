// SPDX-License-Identifier: Apache-2.0
//! `wenlan recall <query>` — POST /api/memory/search.

use anyhow::Result;
use wenlan_types::receipt::OpenItem;
use wenlan_types::responses::SearchMemoryResponse;

use crate::client::WenlanClient;
use crate::output::{print_json, ResolvedFormat};

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    query: String,
    limit: usize,
) -> Result<()> {
    let response = client.recall(query.clone(), limit).await?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&response)?,
        ResolvedFormat::Table => {
            print!("{}", format_table(&response, client.base_url()));
            if response.results.is_empty()
                && response
                    .supplemental_pages
                    .as_ref()
                    .is_none_or(Vec::is_empty)
                && response.linked_pages.as_ref().is_none_or(Vec::is_empty)
                && reads_one_space(client)
            {
                // Best effort: a failed look adds nothing.
                if let Ok(wider) = client
                    .recall_outside_space(query.clone(), OTHER_SPACES_PROBE)
                    .await
                {
                    if let Some(line) = other_spaces_hint(&query, wider.results.len()) {
                        println!("{line}");
                    }
                }
            }
        }
    }
    Ok(())
}

/// How many matches outside the Space the zero-result hint asks for.
const OTHER_SPACES_PROBE: usize = 5;

/// A terminal pinned to one Space with `WENLAN_SPACE` chose not to see others.
fn reads_one_space(client: &WenlanClient) -> bool {
    client.is_space_scoped()
        && std::env::var("WENLAN_SPACE")
            .map(|space| space.trim().is_empty())
            .unwrap_or(true)
}

/// The line after "(no recalled memories)" when other Spaces may hold related ones.
fn other_spaces_hint(query: &str, found: usize) -> Option<String> {
    (found > 0).then(|| {
        format!(
            "Nothing in this Space. Other Spaces have possibly related memories: `wenlan --all-spaces recall {query:?}` shows them."
        )
    })
}

fn format_table(response: &SearchMemoryResponse, base_url: &str) -> String {
    let opener = super::receipt::opener(base_url);
    let mut output = String::new();
    let titles = super::format_search_titles(&response.results);
    for (result, title) in response.results.iter().zip(titles.lines()) {
        output.push_str(title);
        output.push('\n');
        let item = match result.source.as_str() {
            "page" => Some(OpenItem::Page(&result.source_id)),
            "memory" => Some(OpenItem::Memory(&result.source_id)),
            _ => None,
        };
        if let Some((_, Some(line))) = item.map(|item| opener.open_parts(&item)) {
            output.push_str("  ");
            output.push_str(&line);
            output.push('\n');
        }
    }
    let mut pages = String::new();
    let supplemental = response.supplemental_pages.as_deref().unwrap_or_default();
    let titles = super::format_search_titles(supplemental);
    for (page, title) in supplemental.iter().zip(titles.lines()) {
        pages.push_str(title);
        pages.push('\n');
        if let (_, Some(line)) = opener.open_parts(&OpenItem::Page(&page.source_id)) {
            pages.push_str("  ");
            pages.push_str(&line);
            pages.push('\n');
        }
    }
    let sections = |pages: &Option<Vec<wenlan_types::responses::LinkedPage>>| -> String {
        pages
            .iter()
            .flatten()
            .map(|page| {
                let mut section = page
                    .title
                    .lines()
                    .next()
                    .unwrap_or("(no title)")
                    .to_string();
                super::push_day(
                    &mut section,
                    page.updated.as_deref(),
                    page.waiting_for_update,
                );
                section.push('\n');
                if let (_, Some(line)) = opener.open_parts(&OpenItem::Page(&page.id)) {
                    section.push_str("  ");
                    section.push_str(&line);
                    section.push('\n');
                }
                section
            })
            .collect()
    };
    let linked = sections(&response.linked_pages);
    let unfinished = sections(&response.unfinished_pages);
    // A label only when there is more than one kind of result to tell apart; a
    // page still being written always says so.
    const UNFINISHED: &str = "Still being written:";
    for (label, section) in [
        ("Pages:", pages),
        ("Linked pages:", linked),
        (UNFINISHED, unfinished),
    ] {
        if section.is_empty() {
            continue;
        }
        if !output.is_empty() {
            output.push_str(&format!("\n{label}\n"));
        } else if label == UNFINISHED {
            output.push_str(&format!("{label}\n"));
        }
        output.push_str(&section);
    }
    if output.is_empty() {
        output.push_str("(no recalled memories)\n");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::{format_table, other_spaces_hint};

    #[test]
    fn zero_results_hint_does_not_claim_the_memory_exists() {
        assert_eq!(other_spaces_hint("pnpm", 0), None);
        let hint = other_spaces_hint("pnpm", 2).unwrap();
        assert!(hint.contains("possibly related"), "{hint}");
        assert!(
            hint.contains("`wenlan --all-spaces recall \"pnpm\"`"),
            "{hint}"
        );
        assert!(!hint.contains("was saved"), "{hint}");
    }

    use wenlan_types::responses::SearchMemoryResponse;

    #[test]
    fn lists_compiled_pages_when_no_memory_matched() {
        let response = SearchMemoryResponse {
            linked_pages: None,
            results: Vec::new(),
            took_ms: 3.0,
            unfinished_pages: None,
            supplemental_pages: Some(vec![super::super::tests::page(
                "Trip plan",
                "page-source-1",
            )]),
        };
        assert_eq!(
            format_table(&response, "http://127.0.0.1:7878"),
            "Trip plan\n  Open http://127.0.0.1:7878/#/page/page-source-1\n"
        );
    }

    #[test]
    fn ux_find_5_lists_the_pages_compiled_pages_link_to() {
        let mut memory = super::super::tests::page("Travel dates", "mem_1");
        memory.source = "memory".to_string();
        let response = SearchMemoryResponse {
            results: vec![memory],
            took_ms: 3.0,
            unfinished_pages: None,
            supplemental_pages: Some(vec![super::super::tests::page(
                "Trip plan",
                "page-source-1",
            )]),
            linked_pages: Some(vec![wenlan_types::responses::LinkedPage {
                id: "page-tickets".to_string(),
                title: "Tickets".to_string(),
                point: "Buy them in March.".to_string(),
                linked_from: vec!["Trip plan".to_string()],
                space: None,
                confirmed: true,
                updated: Some("2025-11-16".to_string()),
                waiting_for_update: true,
            }]),
        };
        assert_eq!(
            format_table(&response, "http://127.0.0.1:7878"),
            "Travel dates\n  Open http://127.0.0.1:7878/#/memory/mem_1\n\nPages:\nTrip plan\n  Open http://127.0.0.1:7878/#/page/page-source-1\n\nLinked pages:\nTickets (2025-11-16, waiting for an update)\n  Open http://127.0.0.1:7878/#/page/page-tickets\n"
        );
    }

    #[test]
    fn a_page_still_being_written_says_so_even_when_it_is_the_only_result() {
        let response = SearchMemoryResponse {
            linked_pages: None,
            unfinished_pages: Some(vec![wenlan_types::responses::LinkedPage {
                id: "page-kitchen".to_string(),
                title: "Kitchen plan".to_string(),
                point: "Paint it green, and then".to_string(),
                linked_from: Vec::new(),
                space: None,
                confirmed: true,
                updated: Some("2025-11-16".to_string()),
                waiting_for_update: false,
            }]),
            results: Vec::new(),
            took_ms: 3.0,
            supplemental_pages: None,
        };
        assert_eq!(
            format_table(&response, "http://127.0.0.1:7878"),
            "Still being written:\nKitchen plan (2025-11-16)\n  Open http://127.0.0.1:7878/#/page/page-kitchen\n"
        );
    }

    #[test]
    fn says_so_when_nothing_matched_at_all() {
        let response = SearchMemoryResponse {
            linked_pages: None,
            results: Vec::new(),
            took_ms: 3.0,
            unfinished_pages: None,
            supplemental_pages: None,
        };
        assert_eq!(
            format_table(&response, "http://127.0.0.1:7878"),
            "(no recalled memories)\n"
        );
    }
}
