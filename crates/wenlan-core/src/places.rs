// SPDX-License-Identifier: Apache-2.0
//! Where Wenlan keeps each thing in a person's home folder. Nothing else puts
//! such a path together, so the layout can change in one place
//! (UX-ANYWHERE-25).

use std::path::{Path, PathBuf};

/// Something Wenlan keeps in the home folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The folder all the others are in.
    Whole,
    Pages,
    /// Files added in the app.
    Sources,
    /// Which project folder belongs to which Space.
    SpacesFile,
    Sessions,
    BriefStatus,
    /// The programs that the terminal and the AI tools run.
    Programs,
}

impl Place {
    /// Where it is, in the home folder `home`.
    pub fn under(self, home: &Path) -> PathBuf {
        let whole = home.join(".wenlan");
        match self {
            Self::Whole => whole,
            Self::Pages => whole.join("pages"),
            Self::Sources => whole.join("sources"),
            Self::SpacesFile => whole.join("spaces.toml"),
            Self::Sessions => whole.join("sessions"),
            Self::BriefStatus => whole.join("sessions").join("_status"),
            Self::Programs => whole.join("bin"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_anywhere_25_every_place_is_where_it_was() {
        let home = Path::new("home");
        for (place, was) in [
            (Place::Whole, ".wenlan"),
            (Place::Pages, ".wenlan/pages"),
            (Place::Sources, ".wenlan/sources"),
            (Place::SpacesFile, ".wenlan/spaces.toml"),
            (Place::Sessions, ".wenlan/sessions"),
            (Place::BriefStatus, ".wenlan/sessions/_status"),
            (Place::Programs, ".wenlan/bin"),
        ] {
            assert_eq!(place.under(home), home.join(was), "{place:?}");
        }
    }

    /// A path put together anywhere else would be forgotten when the layout
    /// changes.
    #[test]
    fn ux_anywhere_25_no_other_code_puts_these_paths_together() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut folders: Vec<PathBuf> = ["app/src", "crates"].map(|dir| root.join(dir)).into();
        let (mut seen, mut found) = (0, Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if path.is_dir() {
                    if !matches!(name.as_str(), "tests" | "target" | "node_modules") {
                        folders.push(path);
                    }
                    continue;
                }
                let ours = name.ends_with(".rs") && !name.contains("test") && name != "places.rs";
                if !ours {
                    continue;
                }
                seen += 1;
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("mod tests {").next().unwrap_or_default();
                let code = code.split_whitespace().collect::<String>();
                let by_hand = [r#"home.join(".wenlan"#, r#"home_base().join(".wenlan"#];
                if by_hand.iter().any(|made| code.contains(made)) {
                    found.push(path);
                }
            }
        }
        assert!(seen > 300, "the sources were not found: {seen}");
        assert!(found.is_empty(), "use places::Place in {found:?}");
    }
}
