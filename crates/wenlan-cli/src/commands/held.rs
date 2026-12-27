// SPDX-License-Identifier: Apache-2.0
//! What Wenlan holds back, for `wenlan status`: notes a linked vault keeps
//! because many, or all, went at once or Git left a conflict in them, and files that wait for a model to get a page.

use wenlan_types::responses::LinkedVaultEntry;
use wenlan_types::sources::PAGE_WAITS_FOR_MODEL;

use crate::client::WenlanClient;

/// One thing that waits, for a person to read or an AI tool to act on.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Waits {
    /// What waits, which files, and what to do.
    pub text: String,
    /// The folder the files are in, for a linked vault.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// Nothing when nothing is held, or the daemon cannot say.
pub async fn waiting(client: &WenlanClient) -> Vec<Waits> {
    let mut out = Vec::new();
    for vault in client.linked_vaults().await.unwrap_or_default().vaults {
        out.extend(vault_lines(&vault).into_iter().map(|text| Waits {
            text,
            folder: Some(vault.path.clone()),
        }));
    }
    for source in client.list_sources().await.unwrap_or_default() {
        let files = client
            .unreadable_files(&source.id)
            .await
            .unwrap_or_default();
        let waiting: Vec<String> = files
            .into_iter()
            .filter(|file| file.reason == PAGE_WAITS_FOR_MODEL)
            .map(|file| file.path)
            .collect();
        out.extend(waiting_line(&waiting).map(|text| Waits { text, folder: None }));
    }
    out
}

pub async fn print_status_lines(client: &WenlanClient) {
    for waits in waiting(client).await {
        println!("{}", waits.text);
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn vault_lines(vault: &LinkedVaultEntry) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(kept) = &vault.kept_pages {
        out.push(format!(
            "Linked vault {}: kept {} gone from it, because many, or all, went at once. \
             Put the notes back in the folder, or delete the pages too.\n  {}",
            vault.folder,
            counted(
                kept.notes.len(),
                "page whose note is",
                "pages whose notes are"
            ),
            kept.notes.join(", ")
        ));
    }
    if let Some(kept) = &vault.kept_notes {
        out.push(format!(
            "Linked vault {}: kept {} gone from Wenlan, because many, or all, went at once. \
             Edit a note in the folder to bring its page back, or delete the note too.\n  {}",
            vault.folder,
            counted(
                kept.notes.len(),
                "note whose page file is",
                "notes whose page files are"
            ),
            kept.notes.join(", ")
        ));
    }
    if let Some(waiting) = &vault.conflicts {
        out.push(format!(
            "Linked vault {}: Git left a conflict in {}, not copied either way until settled. \
             Tell an AI tool which version to keep, or delete the <<<<<<< and >>>>>>> parts yourself.\n  {}",
            vault.folder,
            counted(waiting.notes.len(), "note", "notes"),
            waiting.notes.join(", ")
        ));
    }
    out
}

fn waiting_line(files: &[String]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    Some(format!(
        "{} read, but without a page until an AI model is ready to make one (`wenlan steep status`).\n  {}",
        counted(files.len(), "file", "files"),
        files.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::{vault_lines, waiting_line};
    use wenlan_types::responses::LinkedVaultEntry;

    #[test]
    fn what_is_held_says_which_why_and_what_to_do() {
        let vault: LinkedVaultEntry = serde_json::from_value(serde_json::json!({
            "path": "/v", "folder": "travel",
            "kept_pages": {"notes": ["Japan.md", "Trips/Rome.md"], "since": 1},
            "kept_notes": {"notes": ["Oslo.md"], "since": 1},
            "conflicts": {"notes": ["Bern.md"], "since": 1},
        }))
        .unwrap();
        assert_eq!(
            vault_lines(&vault),
            [
                "Linked vault travel: kept 2 pages whose notes are gone from it, because many, or all, went at once. \
                 Put the notes back in the folder, or delete the pages too.\n  Japan.md, Trips/Rome.md",
                "Linked vault travel: kept 1 note whose page file is gone from Wenlan, because many, or all, went at once. \
                 Edit a note in the folder to bring its page back, or delete the note too.\n  Oslo.md",
                "Linked vault travel: Git left a conflict in 1 note, not copied either way until settled. \
                 Tell an AI tool which version to keep, or delete the <<<<<<< and >>>>>>> parts yourself.\n  Bern.md",
            ]
        );
        assert_eq!(
            waiting_line(&["/notes/a.md".into()]).as_deref(),
            Some("1 file read, but without a page until an AI model is ready to make one (`wenlan steep status`).\n  /notes/a.md")
        );
        assert_eq!(waiting_line(&[]), None);
    }
}
