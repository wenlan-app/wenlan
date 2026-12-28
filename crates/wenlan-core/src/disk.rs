// SPDX-License-Identifier: Apache-2.0
//! Whether a failure is really a full disk. SQLite and the page files each
//! report one in their own words, so the free space itself is asked.

use std::path::Path;

/// Below this SQLite cannot finish a write.
const FULL_BYTES: u64 = 2 * 1024 * 1024;

/// Whether the disk that holds `path`, or its nearest folder that exists, has
/// no room left. False when the system does not say.
pub fn is_full(path: &Path) -> bool {
    path.ancestors()
        .find(|dir| dir.is_dir())
        .and_then(|dir| fs2::available_space(dir).ok())
        .is_some_and(too_little)
}

fn too_little(free: u64) -> bool {
    free < FULL_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_disk_with_no_room_is_full() {
        assert!(too_little(0));
        assert!(!too_little(FULL_BYTES));
        let dir = tempfile::tempdir().unwrap();
        // The folder that will hold a new library is not there yet.
        assert!(!is_full(&dir.path().join("not/yet")));
    }
}
