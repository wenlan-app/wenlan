// SPDX-License-Identifier: Apache-2.0
//! `wenlan outbox status|drain`.

use anyhow::Result;
use clap::Subcommand;
use serde::Serialize;

use crate::client::WenlanClient;
use crate::outbox;
use crate::output::{print_json, ResolvedFormat};

#[derive(Debug, Subcommand)]
pub enum OutboxCommand {
    /// List what is waiting or failed, without contacting Wenlan.
    Status,
    /// Send what is waiting to Wenlan now.
    Drain,
}

#[derive(Debug, Serialize)]
struct StatusOutput {
    queued: usize,
    failed: usize,
    queued_files: Vec<String>,
    failed_files: Vec<String>,
    /// Why each failed file was refused, in the same order.
    failed_reasons: Vec<String>,
}

/// Why Wenlan refused a failed file, from the receipt kept next to it.
fn failed_reason(file: &std::path::Path) -> String {
    let receipt = std::fs::read(format!("{}.receipt.json", file.display()))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .unwrap_or_default();
    let body = &receipt["body"];
    let reason = [
        &body["error"],
        &body["detail"],
        &body["reason"],
        body,
        &receipt["error"],
    ]
    .into_iter()
    .find_map(|value| value.as_str());
    reason.unwrap_or("Wenlan kept no reason").to_owned()
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    command: OutboxCommand,
) -> Result<()> {
    match command {
        OutboxCommand::Status => {
            let status = outbox::status()?;
            let output = StatusOutput {
                queued: status.queued.len(),
                failed: status.failed.len(),
                queued_files: status
                    .queued
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect(),
                failed_reasons: status
                    .failed
                    .iter()
                    .map(|path| failed_reason(path))
                    .collect(),
                failed_files: status
                    .failed
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect(),
            };
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&output)?,
                    ResolvedFormat::Table => {
                        println!("Queued: {}", output.queued);
                        for file in &output.queued_files {
                            println!("  {file}");
                        }
                        println!("Failed: {}", output.failed);
                        for (file, reason) in output.failed_files.iter().zip(&output.failed_reasons)
                        {
                            println!("  {file}\n    Not saved: {reason}");
                        }
                        if output.failed > 0 {
                            println!("Each file still holds its text. Fix the cause, then save that text again.");
                        }
                    }
                }
            }
        }
        OutboxCommand::Drain => {
            let report = client.drain_outbox().await?;
            let mut summary = format!(
                "Applied: {}, duplicate: {}, failed: {}, remaining: {}",
                report.applied, report.duplicate, report.failed, report.remaining
            );
            for detail in &report.details {
                if let Some(error) = &detail.error {
                    summary.push_str(&format!(
                        "\n{}: {} ({})",
                        detail.outcome, detail.file, error
                    ));
                } else {
                    summary.push_str(&format!("\n{}: {}", detail.outcome, detail.file));
                }
            }
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&report)?,
                    ResolvedFormat::Table if report.failed == 0 => println!("{summary}"),
                    ResolvedFormat::Table => {}
                }
            }
            if report.failed > 0 {
                anyhow::bail!("{summary}");
            }
        }
    }
    Ok(())
}
