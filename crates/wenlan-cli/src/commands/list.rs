// SPDX-License-Identifier: Apache-2.0
//! `wenlan memories [--limit N] [--type X] [--pending] [--held]` — POST /api/memory/list.

use anyhow::Result;
use wenlan_types::responses::ListMemoriesResponse;

use crate::client::WenlanClient;
use crate::output::{print_json, ResolvedFormat};

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    limit: usize,
    memory_type: Option<String>,
    pending: bool,
    held: bool,
) -> Result<()> {
    anyhow::ensure!(
        limit > 0,
        "--limit must be at least 1. Leave it out to see the latest 20."
    );
    // Ask for one more than shown, to know whether the list was cut short.
    let mut resp = client
        .list(
            Some(limit.saturating_add(1)),
            memory_type,
            pending.then_some(false),
            held,
        )
        .await?;
    let more = resp.memories.len() > limit;
    resp.memories.truncate(limit);
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&resp)?,
        ResolvedFormat::Table if held && resp.memories.is_empty() => {
            println!("No memories are on hold: Wenlan gives every memory to your AI tools.")
        }
        ResolvedFormat::Table => print!("{}", table_text(&resp, more)),
    }
    Ok(())
}

/// What the table prints; `more` says the daemon holds more than shown.
fn table_text(resp: &ListMemoriesResponse, more: bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if resp.memories.is_empty() {
        return "(no memories)\n".into();
    }
    let _ = writeln!(
        out,
        "{} memor{}",
        resp.memories.len(),
        if resp.memories.len() == 1 { "y" } else { "ies" }
    );
    for m in &resp.memories {
        let title: &str = if m.title.is_empty() {
            "(no title)"
        } else {
            &m.title
        };
        let cut = title.chars().count() > 60;
        let title_disp = if cut {
            format!("{}...", title.chars().take(57).collect::<String>())
        } else {
            title.to_string()
        };
        let mtype = m.memory_type.as_deref().unwrap_or("-");
        let _ = writeln!(out, "  {} [{}] {}", m.source_id, mtype, title_disp);
        if let Some(reason) = &m.on_hold {
            let _ = writeln!(
                out,
                "    {}",
                // What Wenlan has is the line above; said again only
                // where that line was cut short.
                wenlan_types::memory::on_hold_line_listed(reason, cut.then_some(title))
            );
        }
    }
    if more {
        out.push_str("There are more. Add --limit <number> to see more of them.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{run, table_text};
    use wenlan_types::responses::ListMemoriesResponse;

    #[tokio::test]
    async fn a_zero_limit_is_refused_before_asking_the_daemon() {
        let client = crate::client::WenlanClient::for_test("http://127.0.0.1:1");
        let error = run(
            &client,
            crate::output::ResolvedFormat::Json,
            false,
            0,
            None,
            false,
            false,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("at least 1"), "{error}");
    }

    #[test]
    fn a_cut_short_list_says_there_is_more_and_how_to_see_it() {
        let one: ListMemoriesResponse = serde_json::from_value(serde_json::json!({"memories": [{
            "source_id": "mem_1", "title": "Use pnpm", "source": "memory", "url": null,
            "chunk_count": 1, "last_modified": 0, "summary": null, "memory_type": "fact",
            "source_agent": null, "confidence": null, "confirmed": true, "stability": null,
            "pinned": false, "on_hold": "Codex remembers it differently: use npm"
        }]}))
        .unwrap();
        let text = table_text(&one, true);
        // UX-MEM-7: the hold speaks to you and names both versions; the id
        // is only at the start of the entry, never in the hold line.
        assert!(text.contains("  mem_1 [fact] Use pnpm\n    On hold: Codex remembers it differently. Wenlan has the memory above; Codex now says: use npm. No AI tool gets it until you decide: to keep it, run `wenlan memories confirm` with the id at the start of this entry; or correct or forget it.\n"), "{text}");
        assert!(
            text.ends_with("There are more. Add --limit <number> to see more of them.\n"),
            "{text}"
        );
        assert!(!table_text(&one, false).contains("--limit"));
    }
}
