// SPDX-License-Identifier: Apache-2.0
//! Keep the core parsers' error type at the library boundary.

pub use wenlan_format::format::names;
pub(crate) use wenlan_format::format::{
    normalize_line_ends, render_frontmatter, split_frontmatter,
};

pub mod brief {
    pub use wenlan_format::format::brief::*;

    pub fn parse(text: &str) -> Result<BriefFile, crate::error::WenlanError> {
        wenlan_format::format::brief::parse(text).map_err(Into::into)
    }
}

pub mod canvas {
    pub use wenlan_format::format::canvas::*;

    pub fn parse(text: &str) -> Result<CanvasFile, crate::error::WenlanError> {
        wenlan_format::format::canvas::parse(text).map_err(Into::into)
    }
}

pub mod entity {
    pub use wenlan_format::format::entity::*;

    pub fn parse(text: &str) -> Result<EntityFile, crate::error::WenlanError> {
        wenlan_format::format::entity::parse(text).map_err(Into::into)
    }
}

pub mod memory {
    pub use wenlan_format::format::memory::*;

    pub fn parse(text: &str) -> Result<MemoryFile, crate::error::WenlanError> {
        wenlan_format::format::memory::parse(text).map_err(Into::into)
    }
}

pub mod original {
    pub use wenlan_format::format::original::*;

    pub fn parse(text: &str) -> Result<OriginalFile, crate::error::WenlanError> {
        wenlan_format::format::original::parse(text).map_err(Into::into)
    }
}

pub mod page {
    pub use wenlan_format::format::page::*;

    pub fn parse(text: &str, fallback_title: &str) -> Result<PageFile, crate::error::WenlanError> {
        wenlan_format::format::page::parse(text, fallback_title).map_err(Into::into)
    }
}
