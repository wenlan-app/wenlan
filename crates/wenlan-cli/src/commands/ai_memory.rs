// SPDX-License-Identifier: Apache-2.0
//! `wenlan sources ai-memory`: what your AI tools remember (what Claude Code
//! and Codex keep on this computer, brought into Wenlan), without the app.
//! It is on by itself once background AI is ready (UX-MEM-9); the person is
//! told once, here or on another surface. Status for anyone; turning it off
//! or on again, Undo for one tool and following a tool again are the
//! person's own (the daemon refuses them to an AI tool).

use anyhow::Result;
use wenlan_types::ai_memory_import::{
    AiMemoryImportStatus, AiMemoryImportSummary, AiMemoryNotice, CODEX_REFUSED,
};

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
    /// Turn it on again after you turned it off (or, when it is on, read
    /// the tools again). It is on by itself until you turn it off.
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

/// What turning it off says: it stays off until the person turns it on
/// again, and what it brought in (when it had started) is taken back.
fn turned_off_line(was_on: bool) -> &'static str {
    if was_on {
        "What your AI tools remember: off. What it brought in is taken back; `wenlan sources ai-memory start` turns it on again."
    } else {
        "What your AI tools remember: off. It stays off until `wenlan sources ai-memory start` turns it on again."
    }
}

/// The notice as a terminal prints it: what came in, then how to take it
/// back or turn it off.
fn notice_text(notice: &AiMemoryNotice) -> String {
    format!("{}\n{}", notice.text, notice.how)
}

/// The notice, when this terminal is the surface that tells the person
/// (UX-MEM-9): the daemon gives it to one asker only, so it prints once in
/// total. Nothing when the status has none, or the daemon cannot say.
async fn told_here(client: &WenlanClient, status: &AiMemoryImportStatus) -> Option<AiMemoryNotice> {
    status.notice.as_ref()?;
    client.ai_memory_told().await.ok()?.notice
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
                ResolvedFormat::Table => {
                    if let Some(notice) = told_here(client, &status).await {
                        println!("{}\n", notice_text(&notice));
                    }
                    print!("{}", status_text(&status));
                }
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
                ResolvedFormat::Table => println!("{}", turned_off_line(undone.undone.is_some())),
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

/// What reads the tools' memories, and how to set it up: only Claude Code,
/// Codex or Anthropic group them, so a local model is not offered.
const NO_MODEL_NEXT: &str = "Reading them needs background AI on (`wenlan steep configure --everyday <source> --synthesis <source>`) and Claude Code 2.1.299 or later, Codex (not on Windows yet), or Anthropic for page writing (`wenlan keys set anthropic`, then `--synthesis anthropic`). A local model cannot read them. `wenlan steep status` shows whether background AI is on.";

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
        out.push_str(&not_on_text(status));
        return out;
    };
    out.push_str(
        "What your AI tools remember: on. `wenlan sources ai-memory stop` turns it off.\n",
    );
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
        }
        if counts.added == 0 && counts.waiting == 0 {
            let _ = writeln!(out, "The last read found nothing new.");
        }
    }
    // `wenlan status` points here whenever no AI can read, so say the way on
    // then too, whatever is waiting.
    if !status.ready {
        let _ = writeln!(
            out,
            "No AI is set up to read them yet. {}",
            no_model_next(status)
        );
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

/// [`NO_MODEL_NEXT`], after why the Codex they have is not used, when it is not.
fn no_model_next(status: &AiMemoryImportStatus) -> String {
    if status.codex_refused {
        format!("{CODEX_REFUSED} {NO_MODEL_NEXT}")
    } else {
        NO_MODEL_NEXT.into()
    }
}

/// How to turn it off before it has read anything.
const STOP_NEXT: &str = "`wenlan sources ai-memory stop` turns it off.";

/// The line for when it is not on: the person turned it off, or nobody
/// decided and it waits for something to read or for an AI to read it.
fn not_on_text(status: &AiMemoryImportStatus) -> String {
    if status.off {
        return if status.ready {
            "What your AI tools remember: off. `wenlan sources ai-memory start` turns it on.\n"
                .into()
        } else {
            format!(
                "What your AI tools remember: off, and no AI is set up to read them yet. {}\n",
                no_model_next(status)
            )
        };
    }
    if status.found.is_empty() {
        format!("What your AI tools remember: on, with nothing to read yet. {STOP_NEXT}\n")
    } else if !status.ready {
        format!(
            "What your AI tools remember: waiting for background AI. {} {STOP_NEXT}\n",
            no_model_next(status)
        )
    } else {
        format!("What your AI tools remember: on, not read yet. Reading starts by itself in the background. {STOP_NEXT}\n")
    }
}

/// The one line `wenlan status` gives what your AI tools remember: on with
/// what came in and what is on hold, off (the person turned it off), or
/// waiting for background AI.
pub fn status_line(status: &AiMemoryImportStatus) -> String {
    let Some(import) = &status.import else {
        // Off is the person's own decision; otherwise it is on by itself,
        // and waits for something to read or for an AI to read it.
        let state = if status.off {
            "off"
        } else if status.found.is_empty() {
            "on · nothing to read yet"
        } else if !status.ready {
            "waiting for background AI · `wenlan sources ai-memory` says what it needs"
        } else {
            "on · not read yet"
        };
        return format!("What your AI tools remember: {state}");
    };
    let state = if status.ready {
        "on"
    } else {
        "on · waiting for background AI (`wenlan sources ai-memory` says what it needs)"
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
    if status.held > 0 {
        line.push_str(&format!(
            " · {} on hold (`{}`)",
            status.held,
            wenlan_types::memory::HELD_DECIDE_COMMAND
        ));
    }
    line
}

/// Prints `status_line` for `wenlan status`, then, once, what came in by
/// itself (UX-MEM-9); says nothing when the daemon cannot tell (not
/// running, or too old to know).
pub async fn print_status_line(client: &WenlanClient) {
    let Ok(status) = client.ai_memory_status().await else {
        return;
    };
    println!("{}", status_line(&status));
    if let Some(notice) = told_here(client, &status).await {
        println!("{}", notice_text(&notice));
    }
}

#[cfg(test)]
mod tests {
    use super::{notice_text, status_line, status_text, took_back_line, turned_off_line};
    use wenlan_types::ai_memory_import::{
        AiMemoryImportStatus, AiMemoryImportSummary, AiMemoryNotice, AiMemoryToolCount,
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            text.contains("No AI is set up to read them yet. Reading them needs background AI on (`wenlan steep configure --everyday <source> --synthesis <source>`) and Claude Code 2.1.299 or later, Codex (not on Windows yet), or Anthropic for page writing (`wenlan keys set anthropic`, then `--synthesis anthropic`). A local model cannot read them. `wenlan steep status` shows whether background AI is on."),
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
        // Read with nothing waiting, then the AI went away: `wenlan status`
        // points here, so the way on is still said.
        status.ready = false;
        let import = status.import.as_mut().unwrap();
        import.counts.waiting = 0;
        import.waiting_by_tool.clear();
        let text = status_text(&status);
        assert!(text.contains("No AI is set up to read them yet. Reading them needs background AI on (`wenlan steep configure"), "{text}");
        // A person with Codex is told why it is not used.
        status.codex_refused = true;
        assert!(
            status_text(&status).contains("set up to read them yet. Codex is installed, but"),
            "{status:?}"
        );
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
            ..Default::default()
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
        // Nobody decided and all is there to read: on by itself, not read yet.
        assert_eq!(
            status_line(&status),
            "What your AI tools remember: on · not read yet"
        );
        // No background AI: waiting, and where to read what it needs.
        status.ready = false;
        assert_eq!(
            status_line(&status),
            "What your AI tools remember: waiting for background AI · `wenlan sources ai-memory` says what it needs"
        );
        status.ready = true;
        // Off is only ever the person's own decision.
        status.off = true;
        assert_eq!(status_line(&status), "What your AI tools remember: off");
        status.off = false;
        status.found.clear();
        assert_eq!(
            status_line(&status),
            "What your AI tools remember: on · nothing to read yet"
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
        status.held = 1;
        assert_eq!(
            status_line(&status),
            "What your AI tools remember: on · 14 brought in · 1 on hold (`wenlan memories decide`)"
        );
        status.held = 0;
        assert_eq!(
            status_line(&status),
            "What your AI tools remember: on · 14 brought in"
        );
        status.ready = false;
        assert_eq!(
            status_line(&status),
            "What your AI tools remember: on · waiting for background AI (`wenlan sources ai-memory` says what it needs) · 14 brought in"
        );
    }

    /// Off is the person's decision and says how to turn it on again; with
    /// nobody having decided it is on by itself, and every line says the
    /// next step (UX-MEM-9).
    #[test]
    fn ux_mem_9_off_is_the_persons_and_undecided_is_on_by_itself() {
        let mut status = AiMemoryImportStatus {
            ready: true,
            off: true,
            ..Default::default()
        };
        assert!(status_text(&status).starts_with("No AI tool keeps memories on this computer.\nWhat your AI tools remember: off. `wenlan sources ai-memory start` turns it on."));
        status.ready = false;
        assert!(status_text(&status).contains("Reading them needs background AI on"));

        // Nobody decided: no Start step anywhere.
        status.off = false;
        status.ready = true;
        let text = status_text(&status);
        assert!(text.contains("What your AI tools remember: on, with nothing to read yet. `wenlan sources ai-memory stop` turns it off."), "{text}");
        assert!(!text.contains("start"), "{text}");
        status.found = vec![count("codex", 4)];
        let text = status_text(&status);
        assert!(text.contains("What your AI tools remember: on, not read yet. Reading starts by itself in the background. `wenlan sources ai-memory stop` turns it off."), "{text}");
        assert!(!text.contains("start` turns"), "{text}");
        status.ready = false;
        let text = status_text(&status);
        assert!(text.contains("What your AI tools remember: waiting for background AI. Reading them needs background AI on (`wenlan steep configure --everyday <source> --synthesis <source>`) and Claude Code 2.1.299 or later, Codex (not on Windows yet), or Anthropic for page writing (`wenlan keys set anthropic`, then `--synthesis anthropic`). A local model cannot read them. `wenlan steep status` shows whether background AI is on. `wenlan sources ai-memory stop` turns it off."), "{text}");

        // On: how to turn it off is on the first line.
        status.import = Some(AiMemoryImportSummary::default());
        assert!(status_text(&status).contains(
            "What your AI tools remember: on. `wenlan sources ai-memory stop` turns it off.\n"
        ));
    }

    /// Told once (UX-MEM-9): what a terminal prints, as the daemon worded
    /// it, then how to take it back or turn it off.
    #[test]
    fn ux_mem_9_the_notice_prints_what_came_in_and_how_to_take_it_back() {
        let notice = sample_notice();
        assert_eq!(
            notice_text(&notice),
            "Wenlan now shares what your AI tools remember. 14 memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team.\nTo take them back or turn this off, run `wenlan sources ai-memory`."
        );
    }

    fn sample_notice() -> AiMemoryNotice {
        AiMemoryNotice {
            memories: 14,
            tools: vec!["Claude Code".into(), "Codex".into()],
            more: true,
            text: "Wenlan now shares what your AI tools remember. 14 memories came in from Claude Code and Codex, and more are being read. Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team.".into(),
            how: "To take them back or turn this off, run `wenlan sources ai-memory`.".into(),
        }
    }

    /// Turning it off says it stays off, and how to turn it on again.
    #[test]
    fn ux_mem_9_turning_off_says_it_stays_off() {
        assert_eq!(
            turned_off_line(true),
            "What your AI tools remember: off. What it brought in is taken back; `wenlan sources ai-memory start` turns it on again."
        );
        assert_eq!(
            turned_off_line(false),
            "What your AI tools remember: off. It stays off until `wenlan sources ai-memory start` turns it on again."
        );
    }
}
