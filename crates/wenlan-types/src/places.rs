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
    /// Rules that an AI tool reads only when they fit.
    Rules,
    /// The programs that the terminal and the AI tools run.
    Programs,
    /// Where the desktop app says its own MCP program is.
    RecordedMcp,
}

impl Place {
    /// Where it is, in the home folder `home`.
    pub fn under(self, home: &Path) -> PathBuf {
        home.join(self.in_home())
    }

    /// The same, as a path that starts in the home folder.
    pub fn in_home(self) -> PathBuf {
        let whole = PathBuf::from(".wenlan");
        match self {
            Self::Whole => whole,
            Self::Pages => whole.join("pages"),
            Self::Sources => whole.join("sources"),
            Self::SpacesFile => whole.join("spaces.toml"),
            Self::Sessions => whole.join("sessions"),
            Self::BriefStatus => whole.join("sessions").join("_status"),
            Self::Rules => whole.join("rules"),
            Self::Programs => whole.join("bin"),
            Self::RecordedMcp => whole.join("bin").join("wenlan-mcp.path"),
        }
    }
}

/// The visible library folder in the home folder (UX-ANYWHERE-25). Nothing is
/// written there yet.
pub const LIBRARY: &str = "Wenlan";

/// What a library keeps in [`LIBRARY`], today's app folder `knowledge` too. A
/// scratch run keeps out of these and not of the whole folder: on a Mac
/// `~/wenlan` is the same one, and a checkout of this repository may be there.
pub const IN_LIBRARY: [&str; 11] = [
    "pages",
    "memories",
    "rules",
    "skills",
    "spaces",
    "agents",
    "connectors",
    "sources",
    "knowledge",
    "USER.md",
    ".wenlan",
];

/// Each of [`IN_LIBRARY`] in the home folder `home`.
pub fn library_parts(home: &Path) -> impl Iterator<Item = PathBuf> {
    let library = home.join(LIBRARY);
    IN_LIBRARY.into_iter().map(move |part| library.join(part))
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
            (Place::Rules, ".wenlan/rules"),
            (Place::Programs, ".wenlan/bin"),
            (Place::RecordedMcp, ".wenlan/bin/wenlan-mcp.path"),
        ] {
            assert_eq!(place.under(home), home.join(was), "{place:?}");
        }
    }
}
