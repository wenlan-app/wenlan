// SPDX-License-Identifier: Apache-2.0
//! `wenlan status` — answer whether Wenlan is running (service, health, Steep),
//! whether what your AI tools remember is on, what Wenlan holds back, and,
//! inside a git repository,
//! which Space the folder uses.
//! The full diagnosis (keys, models, reranker, logs) lives in `wenlan doctor`.

use anyhow::Result;
use std::process::ExitCode;

use super::{service, setup};
use crate::client::WenlanClient;
use crate::output::{print_json, ResolvedFormat};

/// `format` is the resolved output format (Auto already collapsed in main).
/// `quiet` suppresses success output; errors still propagate via `?` to stderr.
/// We still hit the daemon under `quiet` to surface connection failures via exit code.
/// JSON reports the error itself, so return a failing exit code without printing it again.
pub async fn run(client: &WenlanClient, format: ResolvedFormat, quiet: bool) -> Result<ExitCode> {
    if quiet {
        let _health = client.health().await?;
        return Ok(ExitCode::SUCCESS);
    }
    match format {
        ResolvedFormat::Json => match client.health().await {
            Ok(health) => {
                // An AI tool reads this: what waits, in the same call.
                let mut status = serde_json::to_value(&health)?;
                let (waiting, checked) = super::held::waiting(client).await;
                if !waiting.is_empty() {
                    status["waiting"] = serde_json::to_value(waiting)?;
                }
                if !checked {
                    status["waiting_unknown"] = true.into();
                }
                if let Some(line) = client
                    .embedding_model()
                    .await
                    .and_then(|m| m.missing_line())
                {
                    status["search_model"] = line.into();
                }
                print_json(&status)?
            }
            Err(err) => {
                // Keep the machine-readable error useful without exposing
                // reqwest's transport internals.
                let status = serde_json::json!({
                    "status": "unreachable",
                    "host": client.base_url(),
                    "error": crate::client::recovery::display_error(&err),
                });
                print_json(&status)?;
                return Ok(ExitCode::FAILURE);
            }
        },
        ResolvedFormat::Table => {
            println!("Wenlan runtime");
            if let Err(error) = service::print_status().await {
                super::backup::print_status_line();
                return Err(error);
            }
            if let Some(line) = client
                .embedding_model()
                .await
                .and_then(|m| m.missing_line())
            {
                println!("{line} If this goes on, `wenlan doctor` shows why.");
            }
            setup::print_steep_summary().await;
            super::ai_memory::print_status_line(client).await;
            super::held::print_status_lines(client).await;
            super::backup::print_status_line();
            super::github::print_status_line(client).await;
            super::init::print_folder(client).await;
        }
    }
    Ok(ExitCode::SUCCESS)
}
