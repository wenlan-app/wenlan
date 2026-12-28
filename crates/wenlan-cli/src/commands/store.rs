// SPDX-License-Identifier: Apache-2.0
//! `wenlan capture [text] [--file <path>] [--type <type>]` — POST /api/memory/store.

use anyhow::{Context, Result};
use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use wenlan_types::{OutboxEnvelope, OutboxPayload, OUTBOX_SCHEMA};

use crate::client::WenlanClient;
use crate::outbox;
use crate::output::{print_json, ResolvedFormat};

#[allow(clippy::too_many_arguments)]
pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    text: Option<String>,
    file: Option<PathBuf>,
    memory_type: Option<String>,
    effective_space: Option<String>,
    agent_name: Option<&str>,
) -> Result<()> {
    // `-` is what a script writes for "read what is piped in".
    let text = text.filter(|text| text != "-");
    let content = match (text, file) {
        (Some(t), None) => t,
        (None, Some(p)) => {
            std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?
        }
        (None, None) => {
            // Reject interactive TTY stdin — would block indefinitely waiting for EOF.
            // User must provide text, --file, or pipe content.
            if std::io::stdin().is_terminal() {
                anyhow::bail!("No input. Provide text, --file <path>, or pipe content via stdin.");
            }
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .context("reading stdin")?;
            s
        }
        (Some(_), Some(_)) => {
            anyhow::bail!("Provide either positional text or --file, not both");
        }
    };
    let content = content.trim().to_string();
    if content.is_empty() {
        anyhow::bail!("Empty content. Provide text, --file, or pipe content via stdin.");
    }
    let request = WenlanClient::store_request(content.clone(), memory_type.clone());
    let resp = match client.store(content.clone(), memory_type).await {
        Ok(response) => response,
        Err(error) if client.is_local() && outbox::is_daemon_unreachable(&error) => {
            let operation_id = uuid::Uuid::new_v4().to_string();
            let envelope = OutboxEnvelope {
                schema: OUTBOX_SCHEMA,
                created_at: outbox::now_rfc3339(),
                caller_id: "wenlan-cli".into(),
                operation_id: operation_id.clone(),
                space: effective_space,
                agent_name: agent_name.map(str::to_owned),
                reconcile_summary_version: false,
                session: client.session().map(ToString::to_string),
                payload: OutboxPayload::MemoryStore(request),
            };
            let path = outbox::enqueue(&envelope)?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&serde_json::json!({
                        "status": "queued",
                        "path": path.display().to_string(),
                        "operation_id": operation_id,
                    }))?,
                    ResolvedFormat::Table => {
                        if crate::client::is_another_program(&error) {
                            eprintln!("wenlan: {error}");
                        }
                        println!(
                            "saved locally, syncs when Wenlan starts: {}",
                            path.display()
                        )
                    }
                }
            }
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&resp)?,
        ResolvedFormat::Table => {
            println!("{}", capture_receipt(&content, &resp, client.base_url()));
            // On demand, nothing turns this into pages until someone steeps:
            // say so here too, not only in the JSON reply.
            if resp.enrichment == "off" && !resp.hint.trim().is_empty() {
                println!("{}", resp.hint.trim());
            }
        }
    }
    Ok(())
}

pub(super) fn capture_receipt(
    content: &str,
    resp: &wenlan_types::responses::StoreMemoryResponse,
    base: &str,
) -> String {
    let item = wenlan_types::receipt::memory_stored(
        content,
        resp.gated,
        false,
        &resp.source_id,
        resp.space.clone(),
        "Terminal",
        &super::receipt::opener(base),
    );
    let mut receipt = super::receipt::text(vec![item]);
    for notice in resp
        .warnings
        .iter()
        .filter(|w| w.starts_with(wenlan_types::save_refusal::CUT_OUT))
    {
        receipt.push('\n');
        receipt.push_str(notice);
    }
    receipt
}
