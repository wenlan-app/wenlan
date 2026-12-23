// SPDX-License-Identifier: Apache-2.0
//! What the daemon says when it refuses a save, in words the terminal shows
//! as they are. An AI tool is told the same sentence: `is_for_tools` is how
//! the MCP server tells these from other daemon text, which it never passes on.

/// The same text already stands in the Space the memory goes to. Readers match
/// on the part before "in this Space".
pub const DUPLICATE: &str = "Duplicate: a memory with this content already exists in this Space, so it was not saved again. Use recall to find it.";
pub const TOO_SHORT: &str = "Memory content must be at least 10 characters";
pub const KNOWLEDGE_TOO_BROAD: &str =
    "memory_type \"knowledge\" is too broad to store; pass fact, lesson, or gotcha";
/// `supersedes` names a memory that is not there.
pub const SUPERSEDES_UNKNOWN: &str = "No memory has the id given in supersedes, so nothing was saved. Find the right id with recall, or leave supersedes out to save this as a new memory.";
/// Start of the notice that part of a memory's text was cut before saving.
pub const CUT_OUT: &str = "Wenlan cut out part of this text before saving";

const LINK_ELSEWHERE: &str = "This link is already saved ";
const INVALID_TYPE: &str = "invalid memory_type '";

pub fn space_not_registered(name: &str) -> String {
    format!("Space '{name}' is not registered; create it first or choose Uncategorized")
}

/// A link is kept once; saving it into another Space would take it away from
/// the one it is in (`None`: no Space).
pub fn link_saved_elsewhere(url: &str, space: Option<&str>) -> String {
    match space {
        Some(space) => format!("{LINK_ELSEWHERE}in Space \"{space}\", and Wenlan keeps one copy of a link, so nothing was changed. To update that copy, save it again with Space \"{space}\"."),
        None => format!("{LINK_ELSEWHERE}outside any Space, and Wenlan keeps one copy of a link, so nothing was changed. To keep it in a Space instead, the person removes that copy with `wenlan sources remove {url}`, then it can be saved again."),
    }
}

/// Whether `reason` is one of the sentences here. Each holds only fixed words
/// and names from the save itself or of the Space that has the link.
pub fn is_for_tools(reason: &str) -> bool {
    [
        DUPLICATE,
        TOO_SHORT,
        KNOWLEDGE_TOO_BROAD,
        SUPERSEDES_UNKNOWN,
    ]
    .contains(&reason)
        || reason.starts_with(LINK_ELSEWHERE)
        || reason.starts_with(INVALID_TYPE)
        || reason
            .strip_prefix("Space '")
            .and_then(|rest| rest.split_once("' is not registered;"))
            .is_some_and(|(name, _)| space_not_registered(name) == reason)
}
