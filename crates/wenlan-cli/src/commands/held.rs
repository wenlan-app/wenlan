// SPDX-License-Identifier: Apache-2.0
//! What Wenlan holds back, for `wenlan status`: notes a linked vault keeps
//! because many, or all, went at once or Git left a conflict in them, and files that wait for a model to get a page.

use wenlan_types::responses::LinkedVaultEntry;
use wenlan_types::sources::PAGE_WAITS_FOR_MODEL;

use crate::client::WenlanClient;

/// Prints nothing when nothing is held, or the daemon cannot say.
pub async fn print_status_lines(client: &WenlanClient) {
    for vault in client.linked_vaults().await.unwrap_or_default().vaults {
        print!("{}", vault_lines(&vault));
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
        print!("{}", waiting_lines(&waiting));
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn vault_lines(vault: &LinkedVaultEntry) -> String {
    let mut out = String::new();
    if let Some(kept) = &vault.kept_pages {
        out.push_str(&format!(
            "Linked vault {}: kept {} gone from it, because many, or all, went at once. \
             Put the notes back in the folder, or delete the pages too.\n  {}\n",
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
        out.push_str(&format!(
            "Linked vault {}: kept {} gone from Wenlan, because many, or all, went at once. \
             Edit a note in the folder to bring its page back, or delete the note too.\n  {}\n",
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
        out.push_str(&format!(
            "Linked vault {}: Git left a conflict in {}, so nothing is copied from there until you settle it. \
             Keep the text you want and delete the lines with <<<<<<<, ======= and >>>>>>>.\n  {}\n",
            vault.folder,
            counted(waiting.notes.len(), "note", "notes"),
            waiting.notes.join(", ")
        ));
    }
    out
}

fn waiting_lines(files: &[String]) -> String {
    if files.is_empty() {
        return String::new();
    }
    format!(
        "{} read, but without a page until an AI model is ready to make one (`wenlan steep status`).\n  {}\n",
        counted(files.len(), "file", "files"),
        files.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::{vault_lines, waiting_lines};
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
            "Linked vault travel: kept 2 pages whose notes are gone from it, because many, or all, went at once. \
             Put the notes back in the folder, or delete the pages too.\n  Japan.md, Trips/Rome.md\n\
             Linked vault travel: kept 1 note whose page file is gone from Wenlan, because many, or all, went at once. \
             Edit a note in the folder to bring its page back, or delete the note too.\n  Oslo.md\n\
             Linked vault travel: Git left a conflict in 1 note, so nothing is copied from there until you settle it. \
             Keep the text you want and delete the lines with <<<<<<<, ======= and >>>>>>>.\n  Bern.md\n"
        );
        assert_eq!(
            waiting_lines(&["/notes/a.md".into()]),
            "1 file read, but without a page until an AI model is ready to make one (`wenlan steep status`).\n  /notes/a.md\n"
        );
        assert_eq!(waiting_lines(&[]), "");
    }
}
