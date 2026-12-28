// SPDX-License-Identifier: AGPL-3.0-only
//! Where the app stages the files a person picks. What staging does is in
//! `wenlan_core::sources::uploads`, which the daemon uses for a browser too.

pub use wenlan_core::sources::uploads::{remove_upload, stage_uploads, UploadOutcome};

/// `~/.wenlan/sources`, the folder `wenlan_core::sources::uploads::uploads_dir`
/// names, through `identity_paths`: a unit test that reached the real home
/// would file uploads there, and an isolated dev run keeps its uploads in its
/// own state directory for the same reason.
pub fn sources_dir() -> std::path::PathBuf {
    if let Some(state) = crate::identity_paths::isolated_dev_state_dir() {
        return state.join("sources");
    }
    crate::identity_paths::home_base().join(".wenlan/sources")
}
