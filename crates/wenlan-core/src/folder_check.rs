// SPDX-License-Identifier: Apache-2.0
//! What is at a path the person typed (the owner's web build has no folder
//! dialog, so a folder is chosen by typing its path).
//!
//! A leading `~` means the home folder; anything else must already be a full
//! path, because a relative one would be read against the daemon's working
//! folder, which the person never sees. Links are followed, so the answer
//! names the folder that a later step would really use.

use std::path::{Component, Path, PathBuf};
use wenlan_types::responses::{FolderCheckResponse, NotesApp};

/// Why a typed path is not checked at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderCheckRefusal {
    Empty,
    NotFull,
    NoHome,
}

impl FolderCheckRefusal {
    /// The sentence shown to the person.
    pub fn message(&self) -> &'static str {
        match self {
            Self::Empty => "Type a folder's full path.",
            Self::NotFull => "Type the folder's full path, starting from the top of the disk or with ~.",
            Self::NoHome => "Wenlan cannot tell which folder ~ means on this computer. Type the full path instead.",
        }
    }
}

/// Expand a leading `~` component against `home` (`~` or `~/x`; a `~`
/// anywhere else, or `~name`, is left alone).
pub fn expand_home(raw: &str, home: Option<&Path>) -> Result<PathBuf, FolderCheckRefusal> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FolderCheckRefusal::Empty);
    }
    let path = Path::new(trimmed);
    let mut components = path.components();
    let leading_tilde = matches!(
        components.next(),
        Some(Component::Normal(first)) if first == "~"
    );
    if !leading_tilde {
        return Ok(path.to_path_buf());
    }
    let home = home.ok_or(FolderCheckRefusal::NoHome)?;
    Ok(home.join(components.as_path()))
}

/// Check what is at `raw`. `home` is the home folder (`dirs::home_dir()` in
/// the daemon; a scratch folder in tests).
pub fn check_folder(
    raw: &str,
    home: Option<&Path>,
) -> Result<FolderCheckResponse, FolderCheckRefusal> {
    let expanded = expand_home(raw, home)?;
    if !expanded.is_absolute() {
        return Err(FolderCheckRefusal::NotFull);
    }
    let Ok(resolved) = std::fs::canonicalize(&expanded) else {
        return Ok(FolderCheckResponse {
            exists: false,
            is_dir: false,
            path: None,
            readable: false,
            notes_app: None,
        });
    };
    let is_dir = resolved.is_dir();
    // Only a folder is opened: opening anything else (a pipe, a device) to
    // test it can block or have side effects, and only folders are chosen.
    let readable = is_dir && std::fs::read_dir(&resolved).is_ok();
    Ok(FolderCheckResponse {
        exists: true,
        is_dir,
        path: Some(display_path(&resolved)),
        readable,
        notes_app: if !is_dir {
            None
        } else if crate::sources::obsidian::is_obsidian_vault(&resolved) {
            Some(NotesApp::Obsidian)
        } else if crate::sources::logseq::is_logseq_graph(&resolved) {
            Some(NotesApp::Logseq)
        } else {
            None
        },
    })
}

/// `canonicalize` on Windows answers `\\?\C:\…`; the person typed `C:\…`.
/// Elsewhere a full path starts with `/`, so the prefixes never match.
fn display_path(path: &Path) -> String {
    plain_path(path.to_string_lossy().into_owned())
}

pub fn plain_path(text: String) -> String {
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expands_only_as_the_leading_component() {
        let home = Path::new("/home/someone");
        assert_eq!(expand_home("~", Some(home)).unwrap(), home);
        assert_eq!(
            expand_home("~/Drive/Wenlan", Some(home)).unwrap(),
            home.join("Drive/Wenlan")
        );
        assert_eq!(
            expand_home("/a/~/b", Some(home)).unwrap(),
            PathBuf::from("/a/~/b")
        );
        assert_eq!(
            expand_home("~other/x", Some(home)).unwrap(),
            PathBuf::from("~other/x")
        );
        assert_eq!(expand_home("~/x", None), Err(FolderCheckRefusal::NoHome));
        assert_eq!(
            expand_home("   ", Some(home)),
            Err(FolderCheckRefusal::Empty)
        );
    }

    #[test]
    fn long_path_prefixes_are_shown_as_typed() {
        assert_eq!(plain_path(r"\\?\C:\Users\me".into()), r"C:\Users\me");
        assert_eq!(
            plain_path(r"\\?\UNC\server\share".into()),
            r"\\server\share"
        );
        assert_eq!(plain_path("/Users/me".into()), "/Users/me");
    }

    #[test]
    fn relative_paths_are_refused() {
        assert_eq!(
            check_folder("Documents/notes", None),
            Err(FolderCheckRefusal::NotFull)
        );
    }

    #[test]
    fn missing_file_and_folder_are_told_apart() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Shared");
        std::fs::create_dir(&dir).unwrap();
        let file = tmp.path().join("note.md");
        std::fs::write(&file, "x").unwrap();

        let missing = check_folder(&tmp.path().join("nope").to_string_lossy(), None).unwrap();
        assert_eq!(
            missing,
            FolderCheckResponse {
                exists: false,
                is_dir: false,
                path: None,
                readable: false,
                notes_app: None,
            }
        );

        let folder = check_folder(&dir.to_string_lossy(), None).unwrap();
        assert!(folder.exists && folder.is_dir && folder.readable);
        let expected = display_path(&std::fs::canonicalize(&dir).unwrap());
        assert_eq!(folder.path.as_deref(), Some(expected.as_str()));

        assert_eq!(folder.notes_app, None);
        std::fs::create_dir_all(dir.join("logseq")).unwrap();
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        let app = || {
            check_folder(&dir.to_string_lossy(), None)
                .unwrap()
                .notes_app
        };
        assert_eq!(app(), Some(NotesApp::Logseq));
        std::fs::create_dir(dir.join(".obsidian")).unwrap();
        assert_eq!(app(), Some(NotesApp::Obsidian));

        let not_folder = check_folder(&file.to_string_lossy(), None).unwrap();
        assert!(not_folder.exists && !not_folder.is_dir);
    }

    #[test]
    fn tilde_is_checked_against_the_home_folder() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("Drive")).unwrap();
        let answer = check_folder("~/Drive", Some(tmp.path())).unwrap();
        assert!(answer.is_dir);
        let expected = display_path(&std::fs::canonicalize(tmp.path().join("Drive")).unwrap());
        assert_eq!(answer.path.as_deref(), Some(expected.as_str()));
    }
}
