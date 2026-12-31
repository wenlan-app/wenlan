// SPDX-License-Identifier: Apache-2.0
//! Shared page versions with the core error type.

use std::path::Path;

use crate::error::WenlanError;
pub use wenlan_format::memory_version::{render as render_memory, MemMeta};
pub use wenlan_format::version::{
    body_digest, delete_marker, file_kind, head, head_of, is_safe_id, read_folder, render,
    sha256_hex, stay_token, version_file_exists, version_file_name, version_key, version_sha,
    Author, AuthorKind, Decides, FolderRead, Head, PageVersion, State, VersionMeta, Versioned,
    DECISIONS_DIR, KIND_DIRS, MEMBERS_DIR, MEMORIES_DIR, ORDER_DIR, PAGES_DIR, PROPOSALS_DIR,
    RULES_DIR, SKILLS_DIR, SPACE_KEY, VERSION_EXT,
};
pub(crate) use wenlan_format::version::{is_edited_after, is_lost, read_page, sub_dirs, ts_key};
pub(super) use wenlan_format::version::{long_path_folder, remove_versions};

pub(super) fn invalid(why: impl Into<String>) -> WenlanError {
    wenlan_format::version::invalid(why).into()
}

pub fn parse(name: &str, bytes: &[u8]) -> Result<PageVersion, WenlanError> {
    wenlan_format::version::parse(name, bytes).map_err(Into::into)
}

pub fn write_version(
    folder: &Path,
    member: &str,
    page_id: &str,
    text: &str,
) -> Result<(String, bool), WenlanError> {
    wenlan_format::version::write_version(folder, member, page_id, text).map_err(Into::into)
}

pub(super) fn write_version_under(
    folder: &Path,
    kind: &str,
    member: &str,
    id: &str,
    text: &str,
) -> Result<(String, bool), WenlanError> {
    wenlan_format::version::write_version_under(folder, kind, member, id, text).map_err(Into::into)
}

pub fn write_file(
    folder: &Path,
    member: &str,
    kind: &str,
    id: &str,
    text: &str,
) -> Result<(String, bool), WenlanError> {
    wenlan_format::version::write_file(folder, member, kind, id, text).map_err(Into::into)
}
