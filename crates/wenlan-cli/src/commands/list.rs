// SPDX-License-Identifier: Apache-2.0
//! `wenlan memories [--limit N] [--type X] [--pending] [--held] [--project NAME]`: POST /api/memory/list.
//! `wenlan memories --by-project` and `--project NAME --topics`: GET /api/memory/noted-by.

use anyhow::{Context, Result};
use wenlan_types::ai_memory_import::{
    AiMemoryProject, AiMemorySources, MemoryTopicProblem, MIN_MEMORIES_TO_SORT,
};
use wenlan_types::requests::{MemoryProject, MemoryTopic};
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
    topic: Option<String>,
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
            let sources = client.memory_sources().await?;
            let project = project_in(&sources, &name)?;
            let mut req = build_list_request(ask, memory_type, unconfirmed, held);
            req.topic = topic
                .map(|topic| named_topic(project, &topic))
                .transpose()?;
            client.list_project(req, project.project.clone()).await?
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

/// One project's topics (UX-MEM-12).
pub async fn run_topics(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    project: &str,
) -> Result<()> {
    let sources = client.memory_sources().await?;
    let project = project_in(&sources, project)?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&project.topics)?,
        ResolvedFormat::Table => print!("{}", topics_text(project, sources.topics_wait)),
    }
    Ok(())
}

/// Start sorting one project into topics (UX-MEM-12). The daemon sorts in
/// the background; this prints how it stands.
pub async fn run_sort_topics(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    project: &str,
) -> Result<()> {
    let sources = client.memory_sources().await?;
    let project = project_in(&sources, project)?;
    let name = project_label(&project.project).to_string();
    let sort = client.sort_topics(project.project.clone()).await?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&sort)?,
        ResolvedFormat::Table => match sort.problem {
            Some(problem) => println!("{name} was not sorted. {}", problem_text(problem)),
            None => println!(
                "Sorting {name} into topics: {} memories. See them with `wenlan memories --project \"{name}\" --topics`.",
                sort.total
            ),
        },
    }
    Ok(())
}

fn problem_text(problem: MemoryTopicProblem) -> &'static str {
    match problem {
        MemoryTopicProblem::NoModel => {
            "No AI is set up to sort with. Choose one with `wenlan setup`."
        }
        MemoryTopicProblem::NoAnswer => {
            "Your AI gave no answer that could be used. Nothing was changed."
        }
        MemoryTopicProblem::NotSaved => {
            "The topics could not be saved. Nothing was changed."
        }
        MemoryTopicProblem::OnDemand => {
            "Topics do not come by themselves while Steeping is On demand."
        }
        MemoryTopicProblem::TooFew => {
            "Memories on hold, or that look like a secret, are never sent to your AI, and too few are left without them. If any are on hold, decide them with `wenlan memories decide` in your own terminal."
        }
    }
}

fn topic_label(topic: &MemoryTopic) -> &str {
    match topic {
        MemoryTopic::Named(name) => name,
        MemoryTopic::NotFiledYet => "Not filed yet",
    }
}

fn named_topic(project: &AiMemoryProject, name: &str) -> Result<MemoryTopic> {
    let wanted = name.trim().to_lowercase();
    project
        .topics
        .iter()
        .map(|topic| &topic.topic)
        .find(|topic| topic_label(topic).to_lowercase() == wanted)
        .cloned()
        .with_context(|| {
            let project = project_label(&project.project);
            format!("No topic called \"{name}\" in {project}. Run `wenlan memories --project \"{project}\" --topics` to see them.")
        })
}

/// `wait`: why no project is sorted by itself now.
fn topics_text(project: &AiMemoryProject, wait: Option<MemoryTopicProblem>) -> String {
    use std::fmt::Write;
    let name = project_label(&project.project);
    if project.topics.is_empty() {
        if let Some(sort) = project.sort.as_ref().filter(|sort| sort.problem.is_none()) {
            return format!(
                "{name} is being sorted into topics: {} of {} memories so far.\n",
                sort.done, sort.total
            );
        }
        if project.group.count < MIN_MEMORIES_TO_SORT {
            return format!("{name} has too few memories for topics: {}, and they need {MIN_MEMORIES_TO_SORT}. See them with `wenlan memories --project \"{name}\"`.\n", project.group.count);
        }
        let mut out = format!("{name} is not sorted into topics yet. ");
        let stopped = project.sort.as_ref().and_then(|sort| sort.problem);
        if stopped == Some(MemoryTopicProblem::TooFew) {
            return out + problem_text(MemoryTopicProblem::TooFew) + "\n";
        }
        if let Some(problem) = stopped {
            let _ = write!(
                out,
                "The last sort did not finish. {} ",
                problem_text(problem)
            );
        }
        out += match wait {
            Some(problem) => problem_text(problem),
            None if stopped.is_some() => "Wenlan tries again by itself.",
            None => "Topics come by themselves, one project at a time.",
        };
        if wait != Some(MemoryTopicProblem::NoModel) {
            let _ = write!(
                out,
                " To start now: `wenlan memories --project \"{name}\" --sort-topics`."
            );
        }
        return out + "\n";
    }
    let mut out = format!("{name}: {} memories by topic\n", project.group.count);
    for topic in &project.topics {
        let _ = writeln!(
            out,
            "  {:>5}  {}",
            topic.group.count,
            topic_label(&topic.topic)
        );
    }
    let _ = writeln!(
        out,
        "See one with `wenlan memories --project \"{name}\" --topic <name>`."
    );
    out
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
fn named_project<'a>(projects: &'a [AiMemoryProject], name: &str) -> Result<&'a AiMemoryProject> {
    let wanted = name.trim().to_lowercase();
    let mut found: Vec<_> = projects
        .iter()
        .filter(|group| project_label(&group.project).to_lowercase() == wanted)
        .collect();
    found.sort_by_key(|group| {
        (
            !matches!(group.project, MemoryProject::Named(_)),
            project_label(&group.project) != name.trim(),
        )
    });
    found.first().copied().with_context(|| {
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
            group.group.count,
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
        .map(|group| group.group.count)
        .sum::<usize>()
        > sources.total
    {
        out.push_str("A memory noted in two projects is listed under both.\n");
    }
    if let Some(note) = folders_note(sources.folders_unread, &sources.held_folders, NAMES) {
        out.push_str(&note);
        out.push('\n');
    }
    out.push_str("See one with `wenlan memories --project <name>`.\n");
    out
}

const NAMES: &str = "some project names may be wrong or out of date";
const LIST: &str = "this list may be incomplete";

/// Said where a work folder gave no answer: what that means here (`so`) and
/// what helps. Waiting does not help while the system holds a folder back.
fn folders_note(unread: bool, held: &[String], so: &str) -> Option<String> {
    if !held.is_empty() {
        let held = held.join(", ");
        return Some(format!(
            "Wenlan got no answer from {held}, so {so}. On a Mac, look for a window asking whether Wenlan may open that folder, and answer it."
        ));
    }
    unread.then(|| {
        format!("Some work folders did not answer in time, so {so}. Run this again in a minute.")
    })
}

/// The project called `name`, or why it may be missing.
fn project_in<'a>(sources: &'a AiMemorySources, name: &str) -> Result<&'a AiMemoryProject> {
    named_project(&sources.projects, name).map_err(|error| {
        match folders_note(sources.folders_unread, &sources.held_folders, NAMES) {
            Some(note) => anyhow::anyhow!("{error}\n{note}"),
            None => error,
        }
    })
}

/// What the table prints; `more` says the daemon holds more than shown.
fn table_text(resp: &ListMemoriesResponse, more: bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if let Some(note) = folders_note(resp.folders_unread, &resp.held_folders, LIST) {
        let _ = writeln!(out, "{note}");
    }
    if resp.memories.is_empty() {
        out.push_str("(no memories)\n");
        return out;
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
    use super::{
        named_project, named_topic, project_in, projects_text, run, table_text, topics_text,
    };
    use wenlan_types::ai_memory_import::{AiMemoryProject, MemoryTopicProblem};
    use wenlan_types::requests::{MemoryProject, MemoryTopic};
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
        let sources: wenlan_types::ai_memory_import::AiMemorySources = sources;
        let found =
            |name| named_project(&sources.projects, name).map(|group| group.project.clone());
        assert_eq!(found("shop").unwrap(), MemoryProject::Named("Shop".into()));
        let mut unread = sources.clone();
        unread.folders_unread = true;
        assert!(projects_text(&unread).contains("may be wrong or out of date"));
        let missing = project_in(&unread, "x").unwrap_err().to_string();
        assert!(missing.contains("may be wrong or out of date"), "{missing}");
        let missing = project_in(&sources, "x").unwrap_err().to_string();
        assert!(
            !missing.contains("may be wrong or out of date"),
            "{missing}"
        );
        let empty: ListMemoriesResponse =
            serde_json::from_value(serde_json::json!({"memories": [], "folders_unread": true}))
                .unwrap();
        let empty = table_text(&empty, false);
        assert!(empty.contains("may be incomplete"), "{empty}");
        // A folder the system holds back is named, and waiting is no advice.
        let mut held = sources.clone();
        held.held_folders = vec!["Documents".into()];
        let held = projects_text(&held);
        assert!(held.contains("no answer from Documents"), "{held}");
        assert!(!held.contains("in a minute"), "{held}");
        let list: ListMemoriesResponse = serde_json::from_value(
            serde_json::json!({"memories": [], "held_folders": ["Documents"]}),
        )
        .unwrap();
        let list = table_text(&list, false);
        assert!(
            list.contains("Documents, so this list may be incomplete"),
            "{list}"
        );
        assert_eq!(found("no project").unwrap(), MemoryProject::NoProject);
        assert!(found("x").unwrap_err().to_string().contains("--by-project"));
    }

    #[test]
    fn ux_mem_12_topics_print_under_the_name_that_opens_them() {
        let group = |topic: serde_json::Value, count: usize| serde_json::json!({"topic": topic, "count": count, "held": 0, "newest": [], "both": 0, "only": {}});
        let mut project: AiMemoryProject = serde_json::from_value(serde_json::json!({
            "project": {"named": "Shop"}, "count": 24, "held": 0, "tools": [], "newest": [],
            "both": 0, "only": {},
            "topics": [group(serde_json::json!({"named": "Tills"}), 20), group("not_filed_yet".into(), 4)]
        }))
        .unwrap();
        assert_eq!(
            topics_text(&project, None),
            "Shop: 24 memories by topic\n     20  Tills\n      4  Not filed yet\nSee one with `wenlan memories --project \"Shop\" --topic <name>`.\n"
        );
        let found = |name| named_topic(&project, name);
        assert_eq!(found("tills").unwrap(), MemoryTopic::Named("Tills".into()));
        assert_eq!(found("not filed yet").unwrap(), MemoryTopic::NotFiledYet);
        assert!(found("x").unwrap_err().to_string().contains("--topics"));
        project.topics.clear();
        let waiting = topics_text(&project, None);
        assert!(waiting.contains("by themselves") && waiting.contains("--sort-topics"));
        let on_demand = topics_text(&project, Some(MemoryTopicProblem::OnDemand));
        assert!(on_demand.contains("On demand") && on_demand.contains("--sort-topics"));
        project.group.count = 19;
        assert!(topics_text(&project, None).contains("too few"));
    }
}
