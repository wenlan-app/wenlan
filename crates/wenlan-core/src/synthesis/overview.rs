// SPDX-License-Identifier: Apache-2.0
//! What is left of the Overview page from older versions. Wenlan no longer
//! creates one or feeds it the latest pages: such a mix is not about anything.
//! At start `MemoryDB::retire_empty_overview` archives an untouched
//! placeholder. An Overview with text in it is an ordinary page: it stays for
//! the person, and is refreshed only when its own sources change.

/// Legacy title, used only to recognise such a page.
pub const OVERVIEW_PAGE_TITLE: &str = "Overview";

/// Placeholder body minted by the pre-fix flow. Used only for conditional
/// archival; new pages never contain this text.
pub(crate) const OVERVIEW_PLACEHOLDER_CONTENT: &str =
    "This page is refreshed automatically to summarize the wiki's current top pages.";
