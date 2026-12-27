// SPDX-License-Identifier: AGPL-3.0-only
//! The person's GitHub sign-in, and the notes folders kept the same as their
//! repositories there. The daemon does the work; nothing here sees a token.

use std::sync::Arc;

use tokio::sync::RwLock;
use wenlan_types::github_folder::{
    ConnectFolderRequest, FoldersOnGithubResponse, MayDelete, SyncFolderRequest,
};
use wenlan_types::github_sign_in::GithubSignInStatus;
use wenlan_types::responses::LinkedVaultsResponse;

use crate::state::AppState;

type State = Arc<RwLock<AppState>>;

/// The linked folders that belong to a repository on GitHub.
#[tauri::command]
pub async fn list_folders_on_github(
    state: tauri::State<'_, State>,
) -> Result<FoldersOnGithubResponse, String> {
    let client = state.read().await.client.clone();
    client.get_json("/api/linked-vaults/github").await
}

/// Connect a linked folder to its repository, or stop.
#[tauri::command]
pub async fn connect_folder_to_github(
    state: tauri::State<'_, State>,
    path: String,
    on: bool,
) -> Result<LinkedVaultsResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(
            "/api/linked-vaults/github",
            &ConnectFolderRequest { path, on },
        )
        .await
}

/// Look at a connected folder now. `may_delete` is how many files the person
/// said may go on each side, because that many went on the other.
#[tauri::command]
pub async fn sync_folder_with_github(
    state: tauri::State<'_, State>,
    path: String,
    may_delete: MayDelete,
) -> Result<LinkedVaultsResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(
            "/api/linked-vaults/github/sync",
            &SyncFolderRequest { path, may_delete },
        )
        .await
}

/// Who is signed in to GitHub.
#[tauri::command]
pub async fn github_sign_in(state: tauri::State<'_, State>) -> Result<GithubSignInStatus, String> {
    let client = state.read().await.client.clone();
    client.get_json_as_person("/api/github/sign-in").await
}

/// A new short code to type on GitHub.
#[tauri::command]
pub async fn github_sign_in_start(
    state: tauri::State<'_, State>,
) -> Result<GithubSignInStatus, String> {
    post(state, "/api/github/sign-in/start").await
}

/// Whether the code was used yet.
#[tauri::command]
pub async fn github_sign_in_check(
    state: tauri::State<'_, State>,
) -> Result<GithubSignInStatus, String> {
    post(state, "/api/github/sign-in/check").await
}

/// Forget the sign-in on this computer.
#[tauri::command]
pub async fn github_sign_out(state: tauri::State<'_, State>) -> Result<GithubSignInStatus, String> {
    post(state, "/api/github/sign-out").await
}

async fn post(state: tauri::State<'_, State>, path: &str) -> Result<GithubSignInStatus, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(path, &serde_json::json!({}))
        .await
}
