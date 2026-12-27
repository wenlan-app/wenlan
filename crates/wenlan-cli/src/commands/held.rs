// SPDX-License-Identifier: Apache-2.0
//! What Wenlan holds back, for `wenlan status`: notes a linked vault keeps
//! because many, or all, went at once or Git left a conflict in them, and files that wait for a model to get a page.

use wenlan_types::responses::LinkedVaultEntry;
use wenlan_types::sources::PAGE_WAITS_FOR_MODEL;

use crate::client::WenlanClient;

/// One thing that waits, for a person to read or an AI tool to act on.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Waits {
    /// What waits and what to do.
    pub text: String,
    pub files: Vec<String>,
    /// The folder the files are in, for a linked vault.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// What is held back, and whether everything could be checked soon enough.
pub async fn waiting(client: &WenlanClient) -> (Vec<Waits>, bool) {
    let mut out = Vec::new();
    let read =
        tokio::time::timeout(std::time::Duration::from_secs(3), read(client, &mut out)).await;
    let checked = matches!(read, Ok(Ok(())));
    (out, checked)
}

async fn read(client: &WenlanClient, out: &mut Vec<Waits>) -> anyhow::Result<()> {
    for vault in or_empty(client.linked_vaults().await)?.vaults {
        out.extend(vault_waits(&vault));
    }
    for source in or_empty(client.list_sources().await)? {
        let files = or_empty(client.unreadable_files(&source.id).await)?
            .into_iter()
            .filter(|file| file.reason == PAGE_WAITS_FOR_MODEL)
            .map(|file| file.path)
            .collect();
        out.extend(page_waits(files));
    }
    Ok(())
}

/// An older daemon has no such route, and a source can go meanwhile.
fn or_empty<T: Default>(answer: anyhow::Result<T>) -> anyhow::Result<T> {
    match answer {
        Err(error)
            if crate::client::refusal_status(&error) == Some(reqwest::StatusCode::NOT_FOUND) =>
        {
            Ok(T::default())
        }
        answer => answer,
    }
}

pub async fn print_status_lines(client: &WenlanClient) {
    let (all, checked) = waiting(client).await;
    for waits in all {
        println!("{}\n  {}", waits.text, waits.files.join(", "));
    }
    // When Wenlan is off, the health line already says so and what to do.
    if !checked && client.health().await.is_ok() {
        println!("Could not check everything Wenlan holds back. Run `wenlan status` again.");
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn vault_waits(vault: &LinkedVaultEntry) -> Vec<Waits> {
    let mut out = Vec::new();
    let mut add = |text: String, files: &[String]| {
        out.push(Waits {
            text,
            files: files.to_vec(),
            folder: Some(vault.path.clone()),
        })
    };
    if let Some(kept) = &vault.kept_pages {
        add(
            format!(
                "Linked vault {}: kept {} gone from it, because many, or all, went at once. \
             Put the notes back in the folder, or delete the pages too.",
                vault.folder,
                counted(
                    kept.notes.len(),
                    "page whose note is",
                    "pages whose notes are"
                )
            ),
            &kept.notes,
        );
    }
    if let Some(kept) = &vault.kept_notes {
        add(
            format!(
                "Linked vault {}: kept {} gone from Wenlan, because many, or all, went at once. \
             Edit a note in the folder to bring its page back, or delete the note too.",
                vault.folder,
                counted(
                    kept.notes.len(),
                    "note whose page file is",
                    "notes whose page files are"
                )
            ),
            &kept.notes,
        );
    }
    if let Some(waiting) = &vault.conflicts {
        add(format!(
            "Linked vault {}: Git left a conflict in {}, not copied either way until settled. \
             Tell an AI tool which version to keep, or remove the other one and the <<<<<<<, ======= and >>>>>>> lines.",
            vault.folder,
            counted(waiting.notes.len(), "note", "notes")), &waiting.notes);
    }
    out
}

fn page_waits(files: Vec<String>) -> Option<Waits> {
    (!files.is_empty()).then(|| Waits {
        text: format!(
            "{} read, but without a page until an AI model is ready to make one (`wenlan steep status`).",
            counted(files.len(), "file", "files")
        ),
        files,
        folder: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{page_waits, vault_waits};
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
            serde_json::to_value(vault_waits(&vault)).unwrap(),
            serde_json::json!([
                {"text": "Linked vault travel: kept 2 pages whose notes are gone from it, because many, or all, went at once. \
                    Put the notes back in the folder, or delete the pages too.",
                 "files": ["Japan.md", "Trips/Rome.md"], "folder": "/v"},
                {"text": "Linked vault travel: kept 1 note whose page file is gone from Wenlan, because many, or all, went at once. \
                    Edit a note in the folder to bring its page back, or delete the note too.",
                 "files": ["Oslo.md"], "folder": "/v"},
                {"text": "Linked vault travel: Git left a conflict in 1 note, not copied either way until settled. \
                    Tell an AI tool which version to keep, or remove the other one and the <<<<<<<, ======= and >>>>>>> lines.",
                 "files": ["Bern.md"], "folder": "/v"},
            ])
        );
        assert_eq!(
            serde_json::to_value(page_waits(vec!["/notes/a.md".into()])).unwrap(),
            serde_json::json!({
                "text": "1 file read, but without a page until an AI model is ready to make one (`wenlan steep status`).",
                "files": ["/notes/a.md"],
            })
        );
        assert_eq!(page_waits(Vec::new()), None);
    }
}
