// SPDX-License-Identifier: Apache-2.0
//! `wenlan memories [--limit N] [--type X] [--pending] [--held] [--project NAME]`: POST /api/memory/list.
//! `wenlan memories --by-project`: GET /api/memory/noted-by.

use anyhow::{Context, Result};
use wenlan_types::ai_memory_import::{AiMemoryProject, AiMemorySources};
use wenlan_types::requests::MemoryProject;
use wenlan_types::responses::ListMemoriesResponse;

use crate::client::{build_list_request, WenlanClient};
use crate::output::{print_json, ResolvedFormat};

#[allow(clippy::too_many_arguments)]
pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    limit: usize,
    memory_type: Option<String>,
    pending: bool,
    held: bool,
    project: Option<String>,
) -> Result<()> {
    anyhow::ensure!(
        limit > 0,
        "--limit must be at least 1. Leave it out to see the latest 20."
    );
    // Ask for one more than shown, to know whether the list was cut short.
    let ask = Some(limit.saturating_add(1));
    let unconfirmed = pending.then_some(false);
    let in_project = project.is_some();
    let mut resp = match project {
        Some(name) => {
            let project = named_project(&client.memory_sources().await?.projects, &name)?;
            client
                .list_project(
                    build_list_request(ask, memory_type, unconfirmed, held),
                    project,
                )
                .await?
        }
        None => client.list(ask, memory_type, unconfirmed, held).await?,
    };
    let more = resp.memories.len() > limit;
    resp.memories.truncate(limit);
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&resp)?,
        ResolvedFormat::Table if held && !in_project && resp.memories.is_empty() => {
            println!("No memories are on hold: Wenlan gives every memory to your AI tools.")
        }
        ResolvedFormat::Table => print!("{}", table_text(&resp, more)),
    }
    Ok(())
}

pub async fn run_by_project(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let sources = client.memory_sources().await?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&sources.projects)?,
        ResolvedFormat::Table => print!("{}", projects_text(&sources)),
    }
    Ok(())
}

fn project_label(project: &MemoryProject) -> &str {
    match project {
        MemoryProject::Named(name) => name,
        MemoryProject::CodexChats => "Codex chats",
        MemoryProject::NoProject => "No project",
    }
}

/// The project printed as `name`; a folder called like one of the other
/// groups comes before that group.
fn named_project(projects: &[AiMemoryProject], name: &str) -> Result<MemoryProject> {
    let wanted = name.trim().to_lowercase();
    let mut found: Vec<_> = projects
        .iter()
        .map(|group| &group.project)
        .filter(|project| project_label(project).to_lowercase() == wanted)
        .collect();
    found.sort_by_key(|project| {
        (
            !matches!(project, MemoryProject::Named(_)),
            project_label(project) != name.trim(),
        )
    });
    found
        .first()
        .map(|project| (*project).clone())
        .with_context(|| {
            format!("No project called \"{name}\". Run `wenlan memories --by-project` to see them.")
        })
}

fn projects_text(sources: &AiMemorySources) -> String {
    use std::fmt::Write;
    if sources.projects.is_empty() {
        return "No memories yet. Your AI tools save them as you work. `wenlan sources ai-memory start` brings in what Claude Code and Codex already remember, and `wenlan capture \"<text>\"` saves one yourself.\n".into();
    }
    let mut out = format!("{} memories by project\n", sources.total);
    for group in &sources.projects {
        let tools: Vec<&str> = sources
            .tools
            .iter()
            .filter(|tool| group.tools.contains(&tool.tool))
            .map(|tool| tool.tool_name.as_str())
            .collect();
        let _ = write!(
            out,
            "  {:>5}  {}",
            group.count,
            project_label(&group.project)
        );
        if !tools.is_empty() {
            let _ = write!(out, " ({})", tools.join(", "));
        }
        out.push('\n');
    }
    if sources
        .projects
        .iter()
        .map(|group| group.count)
        .sum::<usize>()
        > sources.total
    {
        out.push_str("A memory noted in two projects is listed under both.\n");
    }
    out.push_str("See one with `wenlan memories --project <name>`.\n");
    out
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
        if let Some(reason) = &m.on_hold {
            let _ = writeln!(out, "  [{mtype}] {title_disp}");
            let _ = writeln!(
                out,
                "    {}",
                // What Wenlan has is the line above; said again only
                // where that line was cut short.
                wenlan_types::memory::on_hold_line_listed(reason, cut.then_some(title))
            );
        } else {
            let _ = writeln!(out, "  {} [{}] {}", m.source_id, mtype, title_disp);
        }
    }
    if more {
        out.push_str("There are more. Add --limit <number> to see more of them.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{named_project, projects_text, run, table_text};
    use wenlan_types::requests::MemoryProject;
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
            None,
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
        assert!(!text.contains("mem_1"));
        assert!(text.contains("  [fact] Use pnpm\n    On hold: Codex remembers it differently. Wenlan has the memory above; Codex now says: use npm. No AI tool gets it until you decide: run `wenlan memories decide` in your own terminal.\n"), "{text}");
        assert!(
            text.ends_with("There are more. Add --limit <number> to see more of them.\n"),
            "{text}"
        );
        assert!(!table_text(&one, false).contains("--limit"));
    }
    #[test]
    fn ux_mem_11_projects_print_under_the_name_that_opens_them() {
        let group = |project: serde_json::Value, count: usize, tools: &[&str]| {
            serde_json::json!({"project": project, "count": count, "held": 0, "tools": tools,
                "newest": [], "both": 0, "only": {}})
        };
        let empty = projects_text(
            &serde_json::from_value(serde_json::json!({
                "tools": [], "memories": {}, "both": 0, "held": 0, "left_out": []
            }))
            .unwrap(),
        );
        assert!(empty.starts_with("No memories yet."), "{empty}");
        assert!(
            empty.contains("`wenlan sources ai-memory start`"),
            "{empty}"
        );
        let sources = serde_json::from_value(serde_json::json!({
            "tools": [{"tool": "codex", "tool_name": "Codex", "folder": "", "only": 2}],
            "memories": {}, "both": 0, "held": 0, "left_out": [], "total": 7,
            "projects": [group("no_project".into(), 5, &[]),
                group(serde_json::json!({"named": "Shop"}), 2, &["codex"])]
        }))
        .unwrap();
        assert_eq!(
            projects_text(&sources),
            "7 memories by project\n      5  No project\n      2  Shop (Codex)\nSee one with `wenlan memories --project <name>`.\n"
        );
        let found = |name| named_project(&sources.projects, name);
        assert_eq!(found("shop").unwrap(), MemoryProject::Named("Shop".into()));
        assert_eq!(found("no project").unwrap(), MemoryProject::NoProject);
        assert!(found("x").unwrap_err().to_string().contains("--by-project"));
    }
}
