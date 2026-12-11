// SPDX-License-Identifier: Apache-2.0
//! `wenlan sources ai-memory`: what your AI tools remember (what Claude Code
//! and Codex keep on this computer, brought into Wenlan), without the app. Status for anyone; turning it on or
//! off, Undo for one tool and following a tool again are the person's own
//! (the daemon refuses them to an AI tool).

use anyhow::Result;
use wenlan_types::ai_memory_import::{AiMemoryImportStatus, AiMemoryImportSummary};

use crate::client::WenlanClient;
use crate::output::{print_json, ResolvedFormat};

/// One of the AI tools whose memory Wenlan follows.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    ClaudeCode,
    Codex,
}

impl Tool {
    fn id(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "claude-code",
            Tool::Codex => "codex",
        }
    }
}

#[derive(clap::Subcommand, Debug)]
pub enum AiMemoryAction {
    /// Turn it on (or, when it is on, read the tools again).
    Start,
    /// Turn it off: what it brought in and you did not edit is taken back. Asks first.
    Stop {
        /// Do not ask.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Take back what came in from one tool, and stop following that tool
    /// (with nothing in from it, only stop following it); the others are
    /// still followed. Asks first.
    Undo {
        tool: Tool,
        /// Do not ask.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Follow a tool you stopped following again.
    Follow { tool: Tool },
}

/// How a tool is named to the person.
fn tool_name(id: &str) -> &str {
    match id {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        other => other,
    }
}

fn memories(n: usize) -> String {
    format!("{n} memor{}", if n == 1 { "y" } else { "ies" })
}

/// What Undo for one tool says it did: the same words as the app's
/// "Took back 3 memories from Codex.", then how to follow it again. With
/// nothing to take back it only stopped following the tool, and says so.
fn took_back_line(tool: &str, taken_back: usize) -> String {
    if taken_back == 0 {
        return format!(
            "Stopped following {}. Nothing from it was in Wenlan to take back; `wenlan sources ai-memory follow {tool}` follows it again.",
            tool_name(tool)
        );
    }
    format!(
        "Took back {} from {}. Stopped following it: `wenlan sources ai-memory follow {tool}` follows it again.",
        memories(taken_back),
        tool_name(tool)
    )
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    action: Option<AiMemoryAction>,
) -> Result<()> {
    match action {
        None => {
            let status = client.ai_memory_status().await?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => print_json(&status)?,
                ResolvedFormat::Table => print!("{}", status_text(&status)),
            }
        }
        Some(AiMemoryAction::Start) => {
            let summary = client.ai_memory_start().await?;
            show(format, quiet, &summary, "What your AI tools remember: on. They are read in the background, now or right after a read already running; `wenlan sources ai-memory` shows what came in.")?;
        }
        Some(AiMemoryAction::Stop { yes }) => {
            let question = "Turn off what your AI tools remember? What it brought in and you did not edit is taken back.";
            if !super::page_tools::confirm(question, yes, "stop")? {
                if !quiet {
                    println!("Nothing changed.");
                }
                return Ok(());
            }
            let undone = client.ai_memory_stop().await?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => print_json(&undone)?,
                ResolvedFormat::Table => println!(
                    "{}",
                    if undone.undone.is_some() {
                        "What your AI tools remember: off. What it brought in is taken back; `wenlan sources ai-memory start` turns it on again."
                    } else {
                        "What your AI tools remember was already off."
                    }
                ),
            }
        }
        Some(AiMemoryAction::Undo { tool, yes }) => {
            let name = tool_name(tool.id());
            let question = format!(
                "Take back what came in from {name}? Wenlan also stops reading what {name} remembers. Memories you edited stay, and your other AI tools are still read."
            );
            if !super::page_tools::confirm(&question, yes, "undo")? {
                if !quiet {
                    println!("Nothing changed.");
                }
                return Ok(());
            }
            let undone = client.ai_memory_undo_tool(tool.id()).await?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => print_json(&undone)?,
                ResolvedFormat::Table => {
                    println!("{}", took_back_line(tool.id(), undone.taken_back))
                }
            }
        }
        Some(AiMemoryAction::Follow { tool }) => {
            let summary = client.ai_memory_follow_tool(tool.id()).await?;
            let said = format!(
                "Following {} again. It is read in the background, now or right after a read already running.",
                tool_name(tool.id())
            );
            show(format, quiet, &summary, &said)?;
        }
    }
    Ok(())
}

fn show(
    format: ResolvedFormat,
    quiet: bool,
    summary: &AiMemoryImportSummary,
    said: &str,
) -> Result<()> {
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(summary),
        ResolvedFormat::Table => {
            println!("{said}");
            Ok(())
        }
    }
}

/// How to set up the model that reads the tools' memories.
const NO_MODEL_NEXT: &str =
    "`wenlan steep status` shows what is missing; `wenlan steep configure` sets one up.";

/// What `wenlan sources ai-memory` prints: what each tool keeps, whether it
/// is followed, and what came in from each tool with how to take it back.
fn status_text(status: &AiMemoryImportStatus) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if status.found.is_empty() {
        out.push_str("No AI tool keeps memories on this computer.\n");
    } else {
        let kept: Vec<String> = status
            .found
            .iter()
            .map(|f| format!("{} keeps {}", tool_name(&f.tool), memories(f.memories)))
            .collect();
        let _ = writeln!(out, "On this computer: {}.", kept.join(", "));
    }
    let Some(import) = &status.import else {
        if status.ready {
            out.push_str(
                "What your AI tools remember: off. `wenlan sources ai-memory start` turns it on.\n",
            );
        } else {
            let _ = writeln!(
                out,
                "What your AI tools remember: off, and no AI is set up to read them yet. {NO_MODEL_NEXT}"
            );
        }
        return out;
    };
    out.push_str("What your AI tools remember: on.\n");
    // Every followed tool gets its line, as in the app: what it brought in,
    // or that it is being read, not read yet, or read with nothing kept.
    let mut followed: Vec<&str> = Vec::new();
    for tool in status
        .found
        .iter()
        .chain(&import.brought_in)
        .map(|t| t.tool.as_str())
    {
        if !followed.contains(&tool) && !import.stopped.iter().any(|s| s == tool) {
            followed.push(tool);
        }
    }
    for tool in followed {
        let n = import
            .brought_in
            .iter()
            .find(|b| b.tool == tool)
            .map_or(0, |b| b.memories);
        // Memories the last read left for a model to read, said beside what
        // came in (not while a read runs: it may read them now).
        let waiting = import
            .waiting_by_tool
            .iter()
            .find(|w| w.tool == tool)
            .map_or(0, |w| w.memories);
        let _ = if n > 0 {
            let more = if waiting > 0 && !status.reading {
                format!(", {waiting} more waiting for background AI")
            } else {
                String::new()
            };
            writeln!(
                out,
                "{} brought in from {}{more}. Take back: `wenlan sources ai-memory undo {tool}`",
                memories(n),
                tool_name(tool),
            )
        } else {
            // Nothing in from it: being read, not read yet, or read and
            // nothing kept (or the person forgot all of it). Undo then only
            // stops following it, as the app's Stop following on its row.
            // Memories still waiting for a model are not read: the tool is
            // never called read while some wait.
            let state = if status.reading {
                "reading now".to_string()
            } else if waiting > 0 {
                format!("{} waiting for background AI", memories(waiting))
            } else if import.last_at == 0 || !import.by_tool.iter().any(|b| b.tool == tool) {
                "not read yet".to_string()
            } else {
                "read, nothing kept".to_string()
            };
            writeln!(
                out,
                "{}: {state}. Stop following it: `wenlan sources ai-memory undo {tool}`",
                tool_name(tool)
            )
        };
    }
    // The lines above count everything still in Wenlan from each tool; the
    // pass counts are only the last read's, so say which is which: a read
    // with nothing new does not undo what came in before.
    if import.last_at > 0 && !status.reading {
        let counts = &import.counts;
        if counts.added > 0 {
            let _ = writeln!(out, "The last read brought in {}.", memories(counts.added));
        }
        if counts.waiting > 0 {
            let _ = writeln!(
                out,
                "The last read left {} waiting for background AI.",
                memories(counts.waiting)
            );
            if !status.ready {
                let _ = writeln!(out, "No AI is set up to read them yet. {NO_MODEL_NEXT}");
            }
        }
        if counts.added == 0 && counts.waiting == 0 {
            let _ = writeln!(out, "The last read found nothing new.");
        }
    }
    for tool in &import.stopped {
        let _ = writeln!(
            out,
            "{}: not followed. `wenlan sources ai-memory follow {tool}` follows it again.",
            tool_name(tool)
        );
    }
    if let Some(problem) = &status.problem {
        let _ = writeln!(out, "{problem}");
    }
    out
}

/// Memories on hold that `wenlan status` counts at most; past it, it says
/// "more than" (the same list `wenlan memories --held` reads).
const HELD_COUNTED: usize = 100;

/// The one line `wenlan status` gives what your AI tools remember: on with
/// what came in and what is on hold, off, or waiting for background AI.
/// `held` is how many memories are on hold, when the daemon said.
pub fn status_line(status: &AiMemoryImportStatus, held: Option<usize>) -> String {
    let Some(import) = &status.import else {
        return "What your AI tools remember: off".into();
    };
    let state = if status.ready {
        "on"
    } else {
        "waiting for background AI"
    };
    // What is in Wenlan now from the tools still followed, as the app's
    // Sources row counts it.
    let brought_in: usize = import
        .brought_in
        .iter()
        .filter(|b| !import.stopped.contains(&b.tool))
        .map(|b| b.memories)
        .sum();
    let mut line = format!("What your AI tools remember: {state} · {brought_in} brought in");
    match held {
        Some(0) | None => {}
        Some(n) if n > HELD_COUNTED => line.push_str(&format!(
            " · more than {HELD_COUNTED} on hold (`{}`)",
            wenlan_types::memory::HELD_LIST_COMMAND
        )),
        Some(n) => line.push_str(&format!(
            " · {n} on hold (`{}`)",
            wenlan_types::memory::HELD_LIST_COMMAND
        )),
    }
    line
}

/// Prints `status_line` for `wenlan status`; says nothing when the daemon
/// cannot tell (not running, or too old to know).
pub async fn print_status_line(client: &WenlanClient) {
    let Ok(status) = client.ai_memory_status().await else {
        return;
    };
    let held = if status.import.is_some() {
        client
            .list(Some(HELD_COUNTED + 1), None, None, true)
            .await
            .ok()
            .map(|list| list.memories.len())
    } else {
        None
    };
    println!("{}", status_line(&status, held));
}

#[cfg(test)]
mod tests {
    use super::{status_line, status_text, took_back_line};
    use wenlan_types::ai_memory_import::{
        AiMemoryImportStatus, AiMemoryImportSummary, AiMemoryToolCount,
    };

    fn count(tool: &str, memories: usize) -> AiMemoryToolCount {
        AiMemoryToolCount {
            tool: tool.into(),
            memories,
        }
    }

    /// Told after (UX-MEM-9): what came in from each tool, and the command
    /// that takes it back; a stopped tool says how to follow it again.
    #[test]
    fn ux_mem_9_status_says_what_came_in_from_each_tool_and_how_to_undo_it() {
        let status = AiMemoryImportStatus {
            found: vec![count("claude-code", 120), count("codex", 1)],
            ready: true,
            import: Some(AiMemoryImportSummary {
                brought_in: vec![count("claude-code", 12), count("codex", 3)],
                stopped: vec!["codex".into()],
                ..Default::default()
            }),
            problem: None,
            reading: false,
        };
        let text = status_text(&status);
        assert!(
            text.contains(
                "On this computer: Claude Code keeps 120 memories, Codex keeps 1 memory."
            ),
            "{text}"
        );
        assert!(text.contains("12 memories brought in from Claude Code. Take back: `wenlan sources ai-memory undo claude-code`"), "{text}");
        assert!(!text.contains("brought in from Codex"), "{text}");
        assert!(
            text.contains(
                "Codex: not followed. `wenlan sources ai-memory follow codex` follows it again."
            ),
            "{text}"
        );
    }

    /// After Follow again a tool keeps its line, as in the app: reading
    /// while the tools are read, then what came in or that nothing did.
    #[test]
    fn ux_mem_9_a_followed_tool_keeps_its_line_while_it_is_read() {
        let mut status = AiMemoryImportStatus {
            found: vec![count("claude-code", 120), count("codex", 1)],
            ready: true,
            import: Some(AiMemoryImportSummary {
                brought_in: vec![count("claude-code", 12)],
                ..Default::default()
            }),
            problem: None,
            reading: true,
        };
        let text = status_text(&status);
        assert!(
            text.contains("12 memories brought in from Claude Code."),
            "{text}"
        );
        assert!(text.contains("Codex: reading now."), "{text}");
        status.reading = false;
        let text = status_text(&status);
        assert!(text.contains("Codex: not read yet."), "{text}");
        assert!(!text.contains("reading"), "{text}");
    }

    /// A followed tool with nothing in says the truth as the app does: not
    /// read yet before any read finished, then "read, nothing kept"
    /// (a read kept nothing, or the person forgot all of it), never "yet"
    /// forever; and it names the command that stops following just it.
    #[test]
    fn ux_mem_9_a_tool_with_nothing_in_says_whether_it_was_read_and_how_to_stop() {
        let mut status = AiMemoryImportStatus {
            found: vec![count("claude-code", 120), count("codex", 1)],
            ready: true,
            import: Some(AiMemoryImportSummary {
                brought_in: vec![count("claude-code", 12)],
                ..Default::default()
            }),
            problem: None,
            reading: false,
        };
        let stop = "Stop following it: `wenlan sources ai-memory undo codex`";
        let text = status_text(&status);
        assert!(
            text.contains(&format!("Codex: not read yet. {stop}")),
            "{text}"
        );
        // A read that did not cover Codex (it was stopped, or came later)
        // does not make it look read.
        status.import.as_mut().unwrap().last_at = 10;
        status.import.as_mut().unwrap().by_tool = vec![count("claude-code", 120)];
        let text = status_text(&status);
        assert!(
            text.contains(&format!("Codex: not read yet. {stop}")),
            "{text}"
        );
        status
            .import
            .as_mut()
            .unwrap()
            .by_tool
            .push(count("codex", 1));
        let text = status_text(&status);
        assert!(
            text.contains(&format!("Codex: read, nothing kept. {stop}")),
            "{text}"
        );
        assert!(!text.contains("yet"), "{text}");
    }

    /// What came in from each tool is counted over every read; the last
    /// read's own count is said apart, so "1 brought in from Codex" next to
    /// a read that found nothing new does not read as a contradiction.
    #[test]
    fn ux_mem_9_status_tells_the_last_read_apart_from_what_came_in() {
        let mut status = AiMemoryImportStatus {
            found: vec![count("codex", 1)],
            ready: true,
            import: Some(AiMemoryImportSummary {
                last_at: 10,
                brought_in: vec![count("codex", 1)],
                ..Default::default()
            }),
            problem: None,
            reading: false,
        };
        let text = status_text(&status);
        assert!(text.contains("1 memory brought in from Codex."), "{text}");
        assert!(text.contains("The last read found nothing new."), "{text}");
        status.import.as_mut().unwrap().counts.added = 1;
        let text = status_text(&status);
        assert!(
            text.contains("The last read brought in 1 memory."),
            "{text}"
        );
        status.import.as_mut().unwrap().last_at = 0;
        assert!(!status_text(&status).contains("The last read"));
    }

    /// With no model set up, a followed tool whose memories wait for one is
    /// not called read, the last read does not claim it found nothing new,
    /// and the next step says how to set one up.
    #[test]
    fn ux_mem_9_a_tool_whose_memories_wait_for_a_model_is_not_called_read() {
        let mut status = AiMemoryImportStatus {
            found: vec![count("codex", 12)],
            ready: false,
            import: Some(AiMemoryImportSummary {
                last_at: 10,
                by_tool: vec![count("codex", 12)],
                waiting_by_tool: vec![count("codex", 12)],
                ..Default::default()
            }),
            problem: None,
            reading: false,
        };
        let counts = &mut status.import.as_mut().unwrap().counts;
        counts.read = 12;
        counts.waiting = 12;
        let text = status_text(&status);
        assert!(
            text.contains("Codex: 12 memories waiting for background AI. Stop following it:"),
            "{text}"
        );
        assert!(!text.contains("read, nothing kept"), "{text}");
        assert!(!text.contains("found nothing new"), "{text}");
        assert!(
            text.contains("The last read left 12 memories waiting for background AI."),
            "{text}"
        );
        assert!(
            text.contains("No AI is set up to read them yet. `wenlan steep status` shows what is missing; `wenlan steep configure` sets one up."),
            "{text}"
        );
        // With a model set up they still wait for the next read; no setup step.
        status.ready = true;
        let text = status_text(&status);
        assert!(
            text.contains("Codex: 12 memories waiting for background AI."),
            "{text}"
        );
        assert!(!text.contains("steep configure"), "{text}");
    }

    /// A tool with some memories brought in and some still waiting for a
    /// model says both on its line, as the app does.
    #[test]
    fn ux_mem_9_a_tool_with_some_in_and_some_waiting_says_both() {
        let status = AiMemoryImportStatus {
            found: vec![count("codex", 7)],
            ready: true,
            import: Some(AiMemoryImportSummary {
                last_at: 10,
                by_tool: vec![count("codex", 7)],
                brought_in: vec![count("codex", 2)],
                waiting_by_tool: vec![count("codex", 5)],
                ..Default::default()
            }),
            problem: None,
            reading: false,
        };
        let text = status_text(&status);
        assert!(
            text.contains("2 memories brought in from Codex, 5 more waiting for background AI. Take back: `wenlan sources ai-memory undo codex`"),
            "{text}"
        );
    }

    #[test]
    fn ux_mem_9_undo_reads_as_the_app_says_it() {
        assert_eq!(
            took_back_line("codex", 3),
            "Took back 3 memories from Codex. Stopped following it: `wenlan sources ai-memory follow codex` follows it again."
        );
        assert!(
            took_back_line("claude-code", 1).starts_with("Took back 1 memory from Claude Code.")
        );
        assert_eq!(
            took_back_line("codex", 0),
            "Stopped following Codex. Nothing from it was in Wenlan to take back; `wenlan sources ai-memory follow codex` follows it again."
        );
    }

    /// `wenlan status` says in one line whether it is on, what came in and
    /// what is on hold, so nobody has to know the subcommand.
    #[test]
    fn ux_mem_9_status_has_one_line_for_what_your_ai_tools_remember() {
        let mut status = AiMemoryImportStatus {
            found: vec![count("claude-code", 120), count("codex", 4)],
            ready: true,
            ..Default::default()
        };
        assert_eq!(
            status_line(&status, None),
            "What your AI tools remember: off"
        );
        status.import = Some(AiMemoryImportSummary {
            brought_in: vec![
                count("claude-code", 12),
                count("codex", 2),
                count("gone", 5),
            ],
            stopped: vec!["gone".into()],
            ..Default::default()
        });
        assert_eq!(
            status_line(&status, Some(1)),
            "What your AI tools remember: on · 14 brought in · 1 on hold (`wenlan memories --held`)"
        );
        assert_eq!(
            status_line(&status, Some(0)),
            "What your AI tools remember: on · 14 brought in"
        );
        assert_eq!(
            status_line(&status, Some(101)),
            "What your AI tools remember: on · 14 brought in · more than 100 on hold (`wenlan memories --held`)"
        );
        status.ready = false;
        assert_eq!(
            status_line(&status, None),
            "What your AI tools remember: waiting for background AI · 14 brought in"
        );
    }

    #[test]
    fn off_says_how_to_start_or_what_to_set_up_first() {
        let mut status = AiMemoryImportStatus {
            ready: true,
            ..Default::default()
        };
        assert!(status_text(&status).starts_with("No AI tool keeps memories on this computer.\nWhat your AI tools remember: off. `wenlan sources ai-memory start` turns it on."));
        status.ready = false;
        assert!(status_text(&status).contains("`wenlan steep configure` sets one up"));
    }
}
