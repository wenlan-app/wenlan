//! Codex's own state file, read only: which repository each work folder
//! belonged to. Nothing else in it is read, and nothing is ever written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

type Repositories = Arc<BTreeMap<String, String>>;
/// Size and change time of the state file and of its write-ahead log.
type Stamp = [(u64, Option<SystemTime>); 2];
type Read = (PathBuf, Stamp, Repositories);

/// Work folder to repository name, from `<codex>/state_5.sqlite`. Empty when
/// the file is missing, cannot be read or has another shape. Read again only when the
/// file or its write-ahead log has changed.
pub(crate) fn repositories(codex: &Path) -> Repositories {
    static LAST: Mutex<Option<Read>> = Mutex::new(None);
    let path = codex.join("state_5.sqlite");
    let Ok(meta) = std::fs::metadata(&path) else {
        return Repositories::default();
    };
    // Codex keeps the file in WAL mode: its newest rows sit in `-wal` until
    // they are folded back, and the main file does not change meanwhile.
    let log = std::fs::metadata(wal_of(&path)).ok();
    let stamp: Stamp = [
        (meta.len(), meta.modified().ok()),
        log.map_or((0, None), |log| (log.len(), log.modified().ok())),
    ];
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, was, read)) = last.as_ref() {
        if *at == path && *was == stamp {
            return read.clone();
        }
    }
    let Some(read) = read(&path) else {
        // Not kept: a busy moment is tried again next time.
        return Repositories::default();
    };
    let read = Arc::new(read);
    *last = Some((path, stamp, read.clone()));
    read
}

fn wal_of(path: &Path) -> PathBuf {
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    PathBuf::from(log)
}

fn read(path: &Path) -> Option<BTreeMap<String, String>> {
    // With a write-ahead log beside it, a plain read-only open sees its rows;
    // an immutable open would not. It takes a brief read lock in Codex's
    // `-shm` (SQLite may make that file if it is missing); WAL readers never
    // block Codex's writes. Where that open is refused, the main file alone
    // still answers.
    if wal_of(path).exists() {
        if let Some(read) = read_with(path, "?mode=ro") {
            return Some(read);
        }
    }
    // Read-only and immutable: no lock is taken and no file is made beside it.
    read_with(path, "?mode=ro&immutable=1")
}

fn read_with(path: &Path, query: &str) -> Option<BTreeMap<String, String>> {
    let mut uri = String::from("file:");
    let path = path.to_str()?;
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(uri, "%{byte:02X}").ok()?;
        }
    }
    uri.push_str(query);
    futures::executor::block_on(async {
        let flags = libsql::OpenFlags::from_bits_retain(
            libsql_ffi::SQLITE_OPEN_READONLY | libsql_ffi::SQLITE_OPEN_URI,
        );
        let db = libsql::Builder::new_local(uri)
            .flags(flags)
            .build()
            .await
            .ok()?;
        let conn = db.connect().ok()?;
        let mut rows = conn.query(
            "SELECT cwd, git_origin_url FROM threads WHERE git_origin_url IS NOT NULL AND git_origin_url <> '' ORDER BY rowid DESC LIMIT 20000",
            (),
        ).await.ok()?;
        let mut projects = BTreeMap::new();
        while let Some(row) = rows.next().await.ok()? {
            // Newest first; a row that is not two texts is passed over.
            let (Ok(cwd), Ok(origin)) = (row.get::<String>(0), row.get::<String>(1)) else {
                continue;
            };
            let cwd = cwd.trim_end_matches(['/', '\\']);
            let name = repository_name(&origin);
            if !cwd.is_empty() && !name.is_empty() {
                projects
                    .entry(cwd.to_owned())
                    .or_insert_with(|| name.to_owned());
            }
        }
        Some(projects)
    })
}

/// `git@host:me/shop.git`, `https://host/me/shop/`: `shop`.
fn repository_name(origin: &str) -> &str {
    let origin = origin.trim().trim_end_matches(['/', '\\']);
    let name = origin.rsplit(['/', '\\', ':']).next().unwrap_or(origin);
    name.strip_suffix(".git").unwrap_or(name)
}

/// A state file for a test, made by running `statements`. Its path.
#[cfg(test)]
pub(crate) fn write_for_test(codex: &Path, statements: &[String]) -> PathBuf {
    let path = codex.join("state_5.sqlite");
    futures::executor::block_on(async {
        let db = libsql::Builder::new_local(&path).build().await.unwrap();
        let conn = db.connect().unwrap();
        for statement in statements {
            conn.execute(statement, ()).await.unwrap();
        }
    });
    path
}

#[cfg(test)]
mod tests {
    use super::{repositories, repository_name};

    #[test]
    fn ux_mem_11_rows_codex_has_not_folded_back_yet_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state_5.sqlite");
        let run = |conn: &libsql::Connection, sql: &str| {
            futures::executor::block_on(conn.query(sql, ())).unwrap();
        };
        // As Codex keeps it: WAL mode, open, nothing folded back yet.
        let db = futures::executor::block_on(libsql::Builder::new_local(&path).build()).unwrap();
        let conn = db.connect().unwrap();
        run(&conn, "PRAGMA journal_mode=WAL");
        run(&conn, "PRAGMA wal_autocheckpoint=0");
        run(
            &conn,
            "CREATE TABLE threads (cwd TEXT, git_origin_url TEXT)",
        );
        run(
            &conn,
            "INSERT INTO threads VALUES ('/w/shop-a', 'git@h:me/shop.git')",
        );
        assert!(path.with_file_name("state_5.sqlite-wal").exists());
        let named = |cwd: &str| repositories(dir.path()).get(cwd).cloned();
        assert_eq!(named("/w/shop-a").as_deref(), Some("shop"));
        // A later row in the same log is seen too.
        run(
            &conn,
            "INSERT INTO threads VALUES ('/w/shop-b', 'git@h:me/shop.git')",
        );
        assert_eq!(named("/w/shop-b").as_deref(), Some("shop"));
        drop(conn);
    }

    #[test]
    fn ux_mem_11_a_repository_is_named_from_its_origin() {
        for (origin, name) in [
            ("git@github.com:me/shop.git", "shop"),
            ("https://example.com/me/shop/", "shop"),
            ("ssh://git@example.com:22/me/shop.git", "shop"),
            ("host:shop.git", "shop"),
            ("C:\\repos\\shop", "shop"),
            (" shop ", "shop"),
            ("   ", ""),
        ] {
            assert_eq!(repository_name(origin), name, "{origin}");
        }
    }
}
