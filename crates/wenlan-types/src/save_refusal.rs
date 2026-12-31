// SPDX-License-Identifier: Apache-2.0
//! What the daemon says when it refuses a save, in words the terminal shows
//! as they are. An AI tool gets fixed words for the same reason (`for_tools`);
//! the MCP server passes on no other daemon text.

use crate::MemoryType;

/// The same text already stands in the Space the memory goes to. Readers match
/// on the part before "in this Space".
pub const DUPLICATE: &str = "Duplicate: a memory with this content already exists in this Space, so it was not saved again. Use recall to find it.";
pub const TOO_SHORT: &str = "Memory content must be at least 10 characters";
pub const KNOWLEDGE_TOO_BROAD: &str =
    "memory_type \"knowledge\" is too broad to store; pass fact, lesson, or gotcha";
/// `supersedes` names a memory that is not there.
pub const SUPERSEDES_UNKNOWN: &str = "No memory has the id given in supersedes, so nothing was saved. Find the right id with recall, or leave supersedes out to save this as a new memory.";
/// A saved decision asked to take the place of one that no longer stands.
pub const CANNOT_REPLACE: &str = "This is already saved, but it was not linked: the memory given in supersedes was forgotten, replaced or not accepted yet, or the saved copy is not a decision or a fact that can replace it. Use recall to find what stands now, and save again with that id only if the new one replaces it.";
/// A save the person did not ask for (UX-WHO-12) that is not a decision.
pub const UNASKED_NEEDS_A_DECISION: &str = "Only a decision the user settled can be saved without being asked. Pass memory_type \"decision\". Nothing was saved.";
/// A save the person did not ask for, into a Space other people read, or in
/// place of a memory there.
pub const UNASKED_IN_SHARED_SPACE: &str = "Other people read this Space, so nothing is saved or replaced there unless the user asks. Nothing was saved. Ask them first.";
/// Start of the notice that part of a memory's text was cut before saving.
pub const CUT_OUT: &str = "Wenlan cut out part of this text before saving";

const LINK_ELSEWHERE: &str = "This link is already saved ";
const INVALID_TYPE: &str = "invalid memory_type '";

pub fn space_not_registered(name: &str) -> String {
    format!("Space '{name}' is not registered; create it first or choose Uncategorized")
}

/// A link is kept once; saving it into another Space would take it away from
/// the one it is in (`None`: no Space).
pub fn link_saved_elsewhere(space: Option<&str>) -> String {
    match space {
        Some(space) => format!("{LINK_ELSEWHERE}in Space \"{space}\", and Wenlan keeps one copy of a link, so nothing was changed. To update that copy, save it again with Space \"{space}\"."),
        None => format!("{LINK_ELSEWHERE}outside any Space, and Wenlan keeps one copy of a link, so nothing was changed. To keep it in a Space instead, the person removes that copy with `wenlan sources remove` and the link, then it can be saved again."),
    }
}

const LINK_ELSEWHERE_FOR_TOOLS: &str = "This link is already saved somewhere else in Wenlan, which keeps one copy of a link, so nothing was changed. Ask the person which Space it is in, then save it again with that Space.";

/// Naming an unknown Space in a save never makes one, so an AI tool is told the ways there are.
const SPACE_UNKNOWN_FOR_TOOLS: &str = "No Space has that name, so nothing was saved. If you meant an existing one, use its exact name. If the user wants a new one, run `wenlan spaces add \"NAME\"` in a terminal, or ask them to make it in Wenlan, then send this again. Or leave space out: it then goes to this folder's Space, or to no Space when the folder has none.";

/// The fixed words an AI tool is told when `reason` is one of the refusals here.
pub fn for_tools(reason: &str) -> Option<String> {
    if reason.starts_with("Page refused, nothing was saved: ")
        && reason.ends_with("Send the full text.")
    {
        return Some(reason.to_string());
    }
    if let Some(fixed) = [
        DUPLICATE,
        TOO_SHORT,
        KNOWLEDGE_TOO_BROAD,
        SUPERSEDES_UNKNOWN,
        CANNOT_REPLACE,
        UNASKED_NEEDS_A_DECISION,
        UNASKED_IN_SHARED_SPACE,
    ]
    .into_iter()
    .find(|fixed| *fixed == reason)
    {
        return Some(fixed.to_string());
    }
    // The whole sentence must match, not only how it starts.
    let around = |start: &str, end: &str| {
        reason
            .strip_prefix(start)
            .and_then(|rest| rest.split_once(end))
            .map(|(name, _)| name)
    };
    if reason == link_saved_elsewhere(None) {
        return Some(reason.to_string());
    }
    if around(LINK_ELSEWHERE, ", and Wenlan keeps")
        .and_then(|place| place.strip_prefix("in Space \"")?.strip_suffix('"'))
        .is_some_and(|space| link_saved_elsewhere(Some(space)) == reason)
    {
        return Some(LINK_ELSEWHERE_FOR_TOOLS.to_string());
    }
    if around("Space '", "' is not registered;")
        .is_some_and(|name| space_not_registered(name) == reason)
    {
        return Some(SPACE_UNKNOWN_FOR_TOOLS.to_string());
    }
    if around(INVALID_TYPE, "', valid values: ")
        .is_some_and(|name| name.parse::<MemoryType>().is_err_and(|e| e == reason))
    {
        return Some(format!(
            "That memory_type is not valid; use one of: {}",
            MemoryType::all_values().join(", ")
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn ux_who_8_tool_hears_the_cut_off_refusal() {
        let reason =
            "Page refused, nothing was saved: it leaves half a link ‘[[part’. Send the full text.";
        assert_eq!(super::for_tools(reason).as_deref(), Some(reason));
        assert_eq!(
            super::for_tools("Page refused, nothing was saved: private"),
            None
        );
    }
}
