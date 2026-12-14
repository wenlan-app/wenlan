// SPDX-License-Identifier: Apache-2.0
//! Preview page-file reconciliation on an offline real-data copy only.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

fn no_links(path: &Path) -> Result<()> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()?.join(path)
    };
    let mut part = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => bail!("parent component"),
            Component::CurDir => continue,
            _ => part.push(component.as_os_str()),
        }
        if fs::symlink_metadata(&part)?.file_type().is_symlink() {
            bail!("symlink");
        }
    }
    Ok(())
}

fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => bail!("path is present or inaccessible"),
    }
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn write_artifact(root: &Path, name: &str, bytes: &[u8]) -> Result<Value> {
    fs::write(root.join(name), bytes)?;
    Ok(json!({"path": name, "sha256": digest(bytes)}))
}

fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() != 2 || args.iter().any(|a| a.to_string_lossy().starts_with('-')) {
        bail!("usage");
    }
    let copy = PathBuf::from(&args[0]);
    let parent = PathBuf::from(&args[1]);
    no_links(&copy)?;
    no_links(&parent)?;
    let copy = fs::canonicalize(copy)?;
    let parent = fs::canonicalize(parent)?;
    if !copy.is_dir() || !parent.is_dir() || parent.starts_with(&copy) || copy.starts_with(&parent)
    {
        bail!("directories must be disjoint");
    }
    for ancestor in parent.ancestors() {
        require_absent(&ancestor.join(".git"))?;
    }
    let summary = copy.join("copy-summary.txt");
    let pages = copy.join("data/pages");
    let db = copy.join("data/memorydb/origin_memory.db");
    let home = copy.join("ai-tools/home");
    for path in [&summary, &pages, &db, &home] {
        no_links(path)?;
    }
    if !summary.is_file() || !pages.is_dir() || !db.is_file() || !home.is_dir() {
        bail!("incomplete copy");
    }
    // The script writes its summary before copying the database and pages.
    // Only its final line is evidence that the copy finished at this path.
    if fs::metadata(&summary)?.len() > 1024 * 1024
        || !fs::read(&summary)?.ends_with(
            format!("\nnext: scripts/real-data-daemon.sh {}\n", copy.display()).as_bytes(),
        )
    {
        bail!("copy did not finish here");
    }
    let pid = copy.join("daemon/wenlan-server.pid");
    require_absent(&pid)?;
    // A live WAL or uncommitted journal could change the database on open.
    // Only accept a closed, self-contained snapshot from real-data-copy.sh.
    for sidecar in [
        "origin_memory.db-wal",
        "origin_memory.db-shm",
        "origin_memory.db-journal",
    ] {
        require_absent(&db.with_file_name(sidecar))?;
    }
    for file in ["config.json", "shared-spaces.json"] {
        match fs::symlink_metadata(copy.join("data").join(file)) {
            Ok(meta) if meta.is_file() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => bail!("unsafe settings"),
        }
    }

    // Clear ambient path and service overrides before the runtime starts.
    for (key, _) in env::vars_os() {
        let k = key.to_string_lossy();
        if k.starts_with("WENLAN_")
            || k.starts_with("ORIGIN_")
            || k.starts_with("XDG_")
            || k == "CODEX_HOME"
        {
            env::remove_var(key);
        }
    }
    env::set_var("HOME", &home);
    env::set_var("WENLAN_DATA_DIR", copy.join("data"));
    env::set_var("WENLAN_DEV_STATE_DIR", &copy);
    env::set_var("WENLAN_NO_AUTOSTART", "1");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let preview = runtime.block_on(async {
        let database = wenlan_core::db::MemoryDB::open_read_snapshot(&db).await?;
        wenlan_core::lint::pages::file_preview::preview(&database, &pages).await
    })?;

    require_absent(&pid)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("wenlan-page-preview-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let out = builder.tempdir_in(&parent)?;
    fs::create_dir(out.path().join("rollback"))?;
    fs::create_dir(out.path().join("proposed"))?;
    let mut artifacts = vec![
        write_artifact(out.path(), "rollback/state.json", &preview.original_state)?,
        write_artifact(out.path(), "proposed/state.json", &preview.proposed_state)?,
    ];
    let detached: Vec<_> = preview.detached.iter().map(|(id, path)| json!({"page_id": id, "before": path, "after": null, "action": "unmap_absent_file", "preserves_source_record":preview.retained_stub_records.contains(id)})).collect();
    let mut imports = Vec::new();
    for (i, (id, path, markdown)) in preview.imports.iter().enumerate() {
        let name = format!("proposed/import-{}.md", i + 1);
        let artifact = write_artifact(out.path(), &name, markdown.as_bytes())?;
        imports.push(json!({"page_id": id, "before": null, "after": path, "before_sha256": null, "after_sha256": digest(markdown.as_bytes()), "artifact": name, "rollback": {"action": "remove_only_if_sha256_matches", "sha256": digest(markdown.as_bytes())}}));
        artifacts.push(artifact);
    }
    let blocked: Vec<_> = preview
        .blocked
        .iter()
        .map(|(id, reason)| json!({"page_id": id, "reason": reason}))
        .collect();
    let report = json!({
        "mode": "preview_only", "apply": false,
        "state": {"path": ".wenlan/state.json", "before_sha256": digest(&preview.original_state), "after_sha256": digest(&preview.proposed_state), "rollback_artifact": "rollback/state.json", "proposed_artifact": "proposed/state.json"},
        "detached": detached, "imports": imports, "blocked": blocked, "artifacts": artifacts
    });
    fs::write(
        out.path().join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    let name = out
        .path()
        .file_name()
        .context("output name")?
        .to_string_lossy()
        .into_owned();
    let _ = out.keep();
    println!(
        "Preview only. {} obsolete mappings, {} imports, {} held for review. See {}/report.json",
        preview.detached.len(),
        preview.imports.len(),
        preview.blocked.len(),
        name
    );
    Ok(())
}

fn main() {
    if env::args_os().nth(1).is_some_and(|arg| arg == "--help") {
        println!("Preview page file repairs without changing the library.\nUsage: preview-page-files COPY OUTPUT_PARENT\nUse an offline copy from scripts/real-data-copy.sh and an existing private output directory outside Git. The report, rollback and proposed files contain private data.");
        return;
    }
    if run().is_err() {
        eprintln!("Could not verify the offline copy or output directory. No repairs applied.\nRun cargo run -p wenlan-core --example preview-page-files -- COPY OUTPUT_PARENT");
        std::process::exit(1);
    }
}
