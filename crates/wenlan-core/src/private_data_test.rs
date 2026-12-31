// SPDX-License-Identifier: Apache-2.0

/// A disposable data folder for tests that write private files.
pub(crate) fn private_data_dir() -> tempfile::TempDir {
    // Windows checks the path against the profile. TEMP can use a short
    // name (RUNNER~1) for the same folder that LocalAppData spells out.
    if std::env::consts::OS == "windows" {
        let local = dirs::data_local_dir().expect("Windows LocalAppData");
        // A name that says whose it is, should a killed run leave one behind.
        tempfile::Builder::new()
            .prefix("wenlan-test-")
            .tempdir_in(local)
            .unwrap()
    } else {
        tempfile::tempdir().unwrap()
    }
}
