// SPDX-License-Identifier: Apache-2.0
//! The lock that keeps a Wenlan data folder to one writing process.

/// Held by the one process that may write a Wenlan data folder: the daemon,
/// or a command that works on the folder while the daemon is stopped.
pub struct DaemonDataLock {
    _file: std::fs::File,
}

impl DaemonDataLock {
    pub fn acquire(root: &std::path::Path, require_existing: bool) -> anyhow::Result<Self> {
        use sha2::Digest as _;

        let absolute_root = if root.is_absolute() {
            root.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|error| anyhow::anyhow!("resolve current directory: {error}"))?
                .join(root)
        };
        if require_existing && !absolute_root.is_dir() {
            anyhow::bail!(
                "repair-only startup requires an existing Wenlan data root: {}",
                root.display()
            );
        }
        if absolute_root.exists() && !absolute_root.is_dir() {
            anyhow::bail!("Wenlan data root is not a directory: {}", root.display());
        }

        let canonical_root = if absolute_root.is_dir() {
            std::fs::canonicalize(&absolute_root).map_err(|error| {
                anyhow::anyhow!("resolve Wenlan data root {}: {error}", root.display())
            })?
        } else {
            let parent = absolute_root.parent().ok_or_else(|| {
                anyhow::anyhow!("Wenlan data root has no parent: {}", root.display())
            })?;
            std::fs::create_dir_all(parent).map_err(|error| {
                anyhow::anyhow!(
                    "create Wenlan data-root parent {}: {error}",
                    parent.display()
                )
            })?;
            let canonical_parent = std::fs::canonicalize(parent).map_err(|error| {
                anyhow::anyhow!(
                    "resolve Wenlan data-root parent {}: {error}",
                    parent.display()
                )
            })?;
            canonical_parent.join(absolute_root.file_name().ok_or_else(|| {
                anyhow::anyhow!("Wenlan data root has no name: {}", root.display())
            })?)
        };
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"wenlan-daemon-data-root-lock-v1\0");
        #[cfg(windows)]
        hasher.update(canonical_root.to_string_lossy().to_lowercase().as_bytes());
        #[cfg(not(windows))]
        hasher.update(canonical_root.as_os_str().as_encoded_bytes());
        let lock_key = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        // Keep operational lock state in the canonical root's stable parent,
        // not in process-dependent TMPDIR and not inside the data being
        // verified. Lock files are intentionally never unlinked: removing one
        // can split contenders across two inodes.
        let lock_path = canonical_root
            .parent()
            .ok_or_else(|| {
                anyhow::anyhow!("Wenlan data root has no lock parent: {}", root.display())
            })?
            .join(format!(".wenlan-daemon-{lock_key}.lock"));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|error| {
                anyhow::anyhow!(
                    "open Wenlan data-root lock {}: {error}{}",
                    lock_path.display(),
                    folder_permission_hint(&error, &lock_path)
                )
            })?;
        fs2::FileExt::try_lock_exclusive(&file).map_err(|error| {
            anyhow::anyhow!(
                "Wenlan data root {} is already owned by another process: {error}",
                canonical_root.display()
            )
        })?;
        Ok(Self { _file: file })
    }
}

/// In a container, a data folder mounted from the host (as NAS setups do)
/// often belongs to a user the image does not run as. Say how to fix it.
fn folder_permission_hint(error: &std::io::Error, lock_path: &std::path::Path) -> String {
    let in_container = std::path::Path::new("/.dockerenv").exists()
        || std::path::Path::new("/run/.containerenv").exists();
    if error.kind() != std::io::ErrorKind::PermissionDenied || !in_container {
        return String::new();
    }
    let folder = lock_path
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default();
    format!(
        ". This container cannot write {folder}, which is mounted from the host: \
         give the host folder to the user the image runs as \
         (`chown -R 65532:65532 <host folder>`), or start the container as the \
         folder's owner (`--user <uid>:<gid>`, from `ls -n`; `user:` in compose)"
    )
}
