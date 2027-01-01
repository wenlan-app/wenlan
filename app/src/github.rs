// SPDX-License-Identifier: AGPL-3.0-only
//! The person's GitHub sign-in and Wenlan account, and the library and notes
//! folders kept the same as their repositories. The daemon does the work;
//! nothing here sees a token.

use std::sync::Arc;

use tokio::sync::RwLock;
use wenlan_types::account::AccountStatus;
use wenlan_types::github_folder::{
    ConnectFolderRequest, ConnectLibraryRequest, FoldersOnGithubResponse, LibraryOnGithub,
    MayDelete, SyncFolderRequest, SyncLibraryRequest,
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

/// Where the library is kept on GitHub, and where it could be.
#[tauri::command]
pub async fn library_on_github(state: tauri::State<'_, State>) -> Result<LibraryOnGithub, String> {
    let client = state.read().await.client.clone();
    client.get_json_as_person("/api/library/github").await
}

/// Keep the library in this repository from now on.
#[tauri::command]
pub async fn keep_library_on_github(
    state: tauri::State<'_, State>,
    repository: String,
    bring_together: Option<bool>,
) -> Result<LibraryOnGithub, String> {
    let client = state.read().await.client.clone();
    let request = ConnectLibraryRequest {
        repository: Some(repository),
        bring_together: bring_together.unwrap_or(false),
    };
    client
        .post_json_as_person("/api/library/github", &request)
        .await
}

/// Look at the library's repository now; see [`sync_folder_with_github`].
#[tauri::command]
pub async fn sync_library_with_github(
    state: tauri::State<'_, State>,
    may_delete: MayDelete,
) -> Result<LibraryOnGithub, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(
            "/api/library/github/sync",
            &SyncLibraryRequest { may_delete },
        )
        .await
}

/// The person's Wenlan account, as it stood at the last look.
#[tauri::command]
pub async fn wenlan_account(state: tauri::State<'_, State>) -> Result<AccountStatus, String> {
    let client = state.read().await.client.clone();
    client.get_json_as_person("/api/account").await
}

/// Sign another computer out of the account.
#[tauri::command]
pub async fn remove_account_computer(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<AccountStatus, String> {
    let client = state.read().await.client.clone();
    let id = crate::api::percent_encode_path_segment(&id);
    client
        .delete_path_as_person(&format!("/api/account/computers/{id}"))
        .await
}

/// Delete what the account's service knows, and sign out here.
#[tauri::command]
pub async fn delete_account(state: tauri::State<'_, State>) -> Result<AccountStatus, String> {
    let client = state.read().await.client.clone();
    client.delete_path_as_person("/api/account").await
}

/// Sign in to the account again, once its own sign-in here ran out.
#[tauri::command]
pub async fn sign_in_to_account(state: tauri::State<'_, State>) -> Result<AccountStatus, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person("/api/account", &serde_json::json!({}))
        .await
}

async fn post(state: tauri::State<'_, State>, path: &str) -> Result<GithubSignInStatus, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(path, &serde_json::json!({}))
        .await
}
