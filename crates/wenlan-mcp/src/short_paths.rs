// SPDX-License-Identifier: Apache-2.0
//! A tool connected from elsewhere gets the names of the original files a page
//! names, not where they are on this computer: `…/glints.mp4` for
//! `~/Movies/glints.mp4`. When that tool writes the page back, each name becomes
//! the path it stood for again, so an edit made elsewhere never loses a file.
//!
//! Only paths in backticks on a quoted line (where material cards are) and of
//! pictures, videos and sounds anywhere are shortened: those are the ones
//! Wenlan follows. A reply may hold only a piece of a page, so this goes line
//! by line and does not need the card's first line.

use std::collections::{HashMap, HashSet};

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::Value;
use wenlan_types::page_files::{is_full_path, media_type};

/// What stands for the folder.
const FOLDER: &str = "…/";

/// Told beside a page whose paths were shortened.
pub(crate) const NOTE: &str = "A name that starts with …/ is a file on the user's computer; its \
    folder is left out here. Keep these names as they are when you write the page back.";

/// One code span: where its text is, and whether it is on a quoted line.
struct Span {
    start: usize,
    end: usize,
    quoted: bool,
    closed: bool,
}

/// The code spans of `text`, each on one line. One with no closing backticks
/// goes to the end of its line: an excerpt can end inside a path.
fn spans(text: &str) -> Vec<Span> {
    let mut found = Vec::new();
    let mut at = 0;
    let mut quoted = false;
    for line in text.split_inclusive('\n') {
        // A line right below a quoted one goes on with it. A card may be in a
        // list, and an excerpt may hold it on one line with what is around it.
        let marks = line.trim_start_matches(|c: char| {
            c.is_whitespace() || c.is_ascii_digit() || matches!(c, '-' | '*' | '+' | '.' | ')')
        });
        quoted = marks.starts_with('>')
            || line.to_ascii_lowercase().contains("[!material]")
            || (quoted && !line.trim().is_empty());
        let body = line.trim_end_matches(['\n', '\r']);
        let mut from = 0;
        while let Some(open) = body[from..].find('`').map(|found| from + found) {
            let ticks = body[open..].len() - body[open..].trim_start_matches('`').len();
            let start = open + ticks;
            let close = closing(&body[start..], ticks).map(|found| start + found);
            let end = close.unwrap_or(body.len());
            let rest = body[start..].trim();
            if close.is_none() && !is_full_path(rest) && !rest.starts_with(FOLDER) {
                from = start;
                continue;
            }
            found.push(Span {
                start: at + start,
                end: at + end,
                quoted,
                closed: close.is_some(),
            });
            from = close.map_or(body.len(), |close| close + ticks);
        }
        at += line.len();
    }
    found
}

/// Where the run of exactly `ticks` backticks that ends a code span starts.
fn closing(text: &str, ticks: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find('`').map(|found| from + found) {
        let run = text[at..].len() - text[at..].trim_start_matches('`').len();
        if run == ticks {
            return Some(at);
        }
        from = at + run;
    }
    None
}

/// `text` with the trimmed inside of each span replaced where `change` says so.
fn rewrite(text: &str, mut change: impl FnMut(&Span, &str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut kept = 0;
    for span in spans(text) {
        let inside = &text[span.start..span.end];
        let named = inside.trim();
        if let Some(new) = change(&span, named) {
            let start = span.start + (inside.len() - inside.trim_start().len());
            out.push_str(&text[kept..start]);
            out.push_str(&new);
            kept = start + named.len();
        }
    }
    (kept > 0).then(|| out + &text[kept..])
}

impl Span {
    /// Whether Wenlan follows a file named here, or an excerpt may have been.
    fn is_followed(&self, name: &str) -> bool {
        self.quoted || !self.closed || media_type(name).is_some()
    }
}

/// The name at the end of a path, with the slash that marks a folder.
fn last_step(path: &str) -> &str {
    let folder = path.trim_end_matches(['/', '\\']);
    &path[folder.rfind(['/', '\\']).map_or(0, |slash| slash + 1)..]
}

/// The names given to files so far, each for one path, so that every part of a
/// reply calls a file the same.
#[derive(Default)]
struct Names {
    paths: HashMap<String, String>,
    names: HashMap<String, String>,
    counts: HashMap<String, usize>,
}

impl Names {
    /// `text` without the folders of the files it names; `None` when it names
    /// none. `also` are paths known to be such files, wherever they stand.
    fn shorten(&mut self, text: &str, also: &HashSet<String>) -> Option<String> {
        let typed = text.contains(FOLDER);
        rewrite(text, |span, path| {
            let followed = span.is_followed(path) || also.contains(path);
            if !followed || !is_full_path(path) {
                return None;
            }
            if let Some(name) = self.names.get(path) {
                return Some(name.clone());
            }
            let last = last_step(path);
            let count = self.counts.entry(last.to_owned()).or_default();
            // Two files of one name in different folders stay apart.
            let name = loop {
                *count += 1;
                let name = match *count {
                    1 => format!("{FOLDER}{last}"),
                    count => format!("{FOLDER}{count}/{last}"),
                };
                let taken = self.paths.contains_key(&name) || (typed && text.contains(&name));
                if !taken {
                    break name;
                }
            };
            self.paths.insert(name.clone(), path.to_owned());
            self.names.insert(path.to_owned(), name.clone());
            Some(name)
        })
    }

    /// A page's own text and summary, first and from nothing but the text, so
    /// that [`restore`] can work out the same names from the page alone.
    fn shorten_page(&mut self, content: &str, summary: &str) -> (Option<String>, Option<String>) {
        let own = files_in(content);
        (self.shorten(content, &own), self.shorten(summary, &own))
    }
}

/// The files `text` names.
fn files_in(text: &str) -> HashSet<String> {
    let mut found = Names::default();
    found.shorten(text, &HashSet::new());
    found.names.into_keys().collect()
}

/// Whether `text` may hold a name [`restore`] has to look up.
pub(crate) fn has_short_path(text: &str) -> bool {
    text.contains(FOLDER)
}

/// A page's text as a tool that read it knows the page (both empty for a new one).
#[derive(Default)]
pub(crate) struct Current {
    pub(crate) content: String,
    pub(crate) summary: String,
}

/// `text`, written by a tool that read `page`, with each shortened name as the
/// path it stood for, and whether there was one. The error is a name that stands
/// for no file of that page: kept, it would be a card with a file nobody can find.
pub(crate) fn restore(text: &str, page: &Current) -> Result<(String, bool), String> {
    let mut names = Names::default();
    names.shorten_page(&page.content, &page.summary);
    let mut unknown = None;
    let restored = rewrite(text, |span, name| {
        let path = names.paths.get(name).cloned();
        if path.is_none()
            && name.starts_with(FOLDER)
            && span.is_followed(name)
            && !page.content.contains(name)
        {
            unknown.get_or_insert_with(|| name.to_owned());
        }
        path
    });
    match (unknown, restored) {
        (Some(name), _) => Err(name),
        (None, Some(text)) => Ok((text, true)),
        (None, None) => Ok((text.to_owned(), false)),
    }
}

/// A tool's reply as a caller on another computer gets it.
pub(crate) fn for_another_computer(tool: &str, mut result: CallToolResult) -> CallToolResult {
    // Rules and skills are not pages, and are sent back whole.
    if tool.contains("rule") || tool.contains("skill") {
        return result;
    }
    // The files a page names, for the parts of the reply that quote a piece of it.
    let mut reply = Reply {
        tool,
        names: Names::default(),
        files: HashSet::new(),
    };
    if let Some(value) = &result.structured_content {
        collect(value, &mut reply.files);
    }
    if let Some(value) = &mut result.structured_content {
        reply.shorten_json(value);
    }
    if let Some(meta) = &mut result.meta {
        for value in meta.0.values_mut() {
            reply.shorten_value(value);
        }
    }
    for block in &mut result.content {
        if let ContentBlock::Text(block) = block {
            block.text = reply.shorten_text(&block.text);
        }
    }
    result
}

fn collect(value: &Value, files: &mut HashSet<String>) {
    match value {
        Value::String(text) => files.extend(files_in(text)),
        Value::Array(items) => items.iter().for_each(|item| collect(item, files)),
        Value::Object(fields) => fields.values().for_each(|field| collect(field, files)),
        _ => {}
    }
}

/// One tool's reply on its way out.
struct Reply<'a> {
    tool: &'a str,
    names: Names,
    /// The files any part of it names.
    files: HashSet<String>,
}

impl Reply<'_> {
    fn shorten_plain(&mut self, text: &str) -> String {
        self.names
            .shorten(text, &self.files)
            .unwrap_or_else(|| text.to_owned())
    }

    /// A reply's text may be JSON, or hold some between lines of its own. A page
    /// inside JSON has its line breaks escaped, so that part is read as JSON.
    fn shorten_text(&mut self, text: &str) -> String {
        let mut out = String::new();
        let mut done = 0;
        let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1));
        // `code_basis: [...]` holds it after a name.
        let starts = starts.map(|at| {
            match text[at..]
                .lines()
                .next()
                .and_then(|line| line.split_once(": "))
            {
                Some((name, _)) if name.chars().all(|c| c == '_' || c.is_alphanumeric()) => {
                    at + name.len() + 2
                }
                _ => at,
            }
        });
        for start in starts.filter(|at| text[*at..].starts_with(['{', '['])) {
            if start < done {
                continue;
            }
            let mut read = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
            let Some(Ok(mut value)) = read.next() else {
                continue;
            };
            let end = start + read.byte_offset();
            let json = &text[start..end];
            out.push_str(&self.shorten_plain(&text[done..start]));
            if !self.shorten_json(&mut value) {
                out.push_str(json);
            } else if let (true, Value::Array(items)) = (json.starts_with("[\n{"), &value) {
                let lines = crate::query_output::json_lines(items);
                out.push_str(&lines.unwrap_or_else(|_| value.to_string()));
            } else if json.contains('\n') {
                out.push_str(&format!("{value:#}"));
            } else {
                out.push_str(&value.to_string());
            }
            done = end;
        }
        out + &self.shorten_plain(&text[done..])
    }

    /// Whether anything in a whole JSON reply changed.
    fn shorten_json(&mut self, value: &mut Value) -> bool {
        // The Brief's own items are sent back as they were read; what it found
        // in pages is not.
        if self.tool == "brief" && value.is_object() {
            return value
                .get_mut("related_context")
                .is_some_and(|found| self.shorten_value(found));
        }
        if self.tool != "read_page" || !value["page"]["content"].is_string() {
            return self.shorten_value(value);
        }
        let part = |key: &str| value["page"][key].as_str().map(str::to_owned);
        let (content, summary) = (part("content"), part("summary"));
        let (short_content, short_summary) = self.names.shorten_page(
            content.as_deref().unwrap_or_default(),
            summary.as_deref().unwrap_or_default(),
        );
        // What is left of the page's own text here is what the page's names do
        // not cover, so it is set aside while the rest is shortened.
        let own = [
            ("content", content, short_content),
            ("summary", summary, short_summary),
        ];
        for (key, before, _) in &own {
            if before.is_some() {
                value["page"][*key] = Value::Null;
            }
        }
        let mut changed = self.shorten_value(value);
        for (key, before, short) in own {
            changed |= short.is_some();
            if let Some(text) = short.or(before) {
                value["page"][key] = text.into();
            }
        }
        // A team member's reply has only the fields its shape names.
        if changed && value.get("okf").is_some() {
            value["file_names"] = NOTE.into();
        }
        changed
    }

    /// Shorten every text in `value`; whether any changed.
    fn shorten_value(&mut self, value: &mut Value) -> bool {
        match value {
            Value::String(text) => match self.names.shorten(text, &self.files) {
                Some(short) => {
                    *text = short;
                    true
                }
                None => false,
            },
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |changed, item| self.shorten_value(item) | changed),
            Value::Object(fields) => {
                fields
                    .iter_mut()
                    .fold(false, |changed, (key, field)| match field {
                        // Where a repository is that code on a page comes from.
                        Value::String(root) if key == "repo_root" => {
                            *root = format!("{FOLDER}{}", last_step(root));
                            true
                        }
                        field => self.shorten_value(field) | changed,
                    })
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short_of(text: &str) -> Option<String> {
        Names::default().shorten_page(text, "").0
    }

    fn page(content: &str) -> Current {
        Current {
            content: content.into(),
            summary: String::new(),
        }
    }

    fn back(text: &str, current: &str) -> String {
        restore(text, &page(current)).unwrap().0
    }

    fn reply_text(tool: &str, text: &str) -> String {
        let reply = CallToolResult::success(vec![ContentBlock::text(text)]);
        let reply = for_another_computer(tool, reply);
        reply.content[0].as_text().unwrap().text.clone()
    }

    const PAGE: &str = "Intro with `/usr/bin/env` and `~/Films/still.png`.\n\n\
        > [!material] Glints\n> 4 s\n> `~/Films/raw/glints.mp4`, `~/Films/raw/`\n\
        `/srv/notes.pdf`\n\n\
        | a |\n|---|\n| `C:\\Films\\hall.wav` |\n";

    #[test]
    fn a_list_with_one_item_on_each_line_keeps_that_shape() {
        let list = "Found:\n[\n{\"content\":\"See `~/Films/still.png`.\"},\n{\"content\":\"b\"}\n]";
        assert_eq!(reply_text("recall", list), list.replace("~/Films", "…"));
    }

    #[test]
    fn a_single_object_without_indentation_keeps_that_shape() {
        let object = "version 2 (1 entries)\n{\"entries\":[{\"title\":\"See `~/Films/still.png`.\"}],\"page_id\":\"p\"}";
        assert_eq!(
            reply_text("get_page_revisions", object),
            object.replace("~/Films", "\u{2026}")
        );
    }

    #[test]
    fn a_page_goes_out_with_names_and_comes_back_with_paths() {
        let short = short_of(PAGE).unwrap();
        assert_eq!(
            short,
            "Intro with `/usr/bin/env` and `…/still.png`.\n\n\
             > [!material] Glints\n> 4 s\n> `…/glints.mp4`, `…/raw/`\n\
             `…/notes.pdf`\n\n\
             | a |\n|---|\n| `…/hall.wav` |\n"
        );
        assert_eq!(back(&short, PAGE), PAGE);
        // Moved and edited elsewhere, a name still finds its file.
        assert_eq!(
            back("- `…/glints.mp4` calmer", PAGE),
            "- `~/Films/raw/glints.mp4` calmer"
        );
        // A file the page never had is refused; other words are the writer's own.
        assert_eq!(
            restore("`…/other.mp4`", &page(PAGE)),
            Err("…/other.mp4".to_owned())
        );
        assert_eq!(
            restore("> `…/a/`", &Current::default()),
            Err("…/a/".to_owned())
        );
        assert_eq!(back("see `…/api/pages`", PAGE), "see `…/api/pages`");
        assert!(short_of(&short).is_none());
    }

    #[test]
    fn files_of_one_name_stay_apart() {
        let text = "`/a/x.mp4` `/b/x.mp4` `/a/x.mp4` and `…/2/x.mp4`";
        let short = short_of(text).unwrap();
        assert_eq!(short, "`…/x.mp4` `…/3/x.mp4` `…/x.mp4` and `…/2/x.mp4`");
        assert_eq!(back(&short, text), text);
    }

    #[test]
    fn a_piece_of_a_page_names_no_folder_either() {
        // Cut inside the path, and without the card's first line.
        assert_eq!(
            short_of("> 4 s\n> `/Users/someone/Films/gli…").unwrap(),
            "> 4 s\n> `…/gli…"
        );
        assert_eq!(
            short_of("see `/Users/someone/Films/gli…").unwrap(),
            "see `…/gli…"
        );
        assert_eq!(short_of("> ``/a/od`d/x.txt``").unwrap(), "> ``…/x.txt``");
        assert!(short_of("An `unclosed tick and /a/b.\n\n`/etc/hosts`").is_none());
    }

    #[test]
    fn a_text_says_the_same_for_every_way_a_reply_carries_it() {
        let page = serde_json::json!({
            "okf": {}, "page": { "content": "> `/a/b.pdf`" },
        });
        let reply = for_another_computer("read_page", CallToolResult::structured(page.clone()));
        let read = reply.structured_content.unwrap();
        assert_eq!(read["page"]["content"], "> `…/b.pdf`");
        assert_eq!(read["file_names"], NOTE);
        let ContentBlock::Text(text) = &reply.content[0] else {
            panic!("text");
        };
        assert_eq!(serde_json::from_str::<Value>(&text.text).unwrap(), read);
        // JSON between lines of the reply's own.
        assert_eq!(
            reply_text(
                "recall",
                "Found 1:\n[{\"content\":\"a\\n> `/a/b/`\"}]\n(more)"
            ),
            "Found 1:\n[{\"content\":\"a\\n> `…/b/`\"}]\n(more)"
        );
        let rules = for_another_computer(
            "read_personal_rules",
            CallToolResult::success(vec![ContentBlock::text("> `/a/b.pdf`")]),
        );
        assert_eq!(rules.content[0].as_text().unwrap().text, "> `/a/b.pdf`");
    }

    #[test]
    fn a_path_with_no_closing_tick_comes_back_too() {
        for text in ["> `/Users/me/a b.pdf", "> `/Users/me/a\n> b.pdf` end"] {
            let short = short_of(text).unwrap();
            assert!(!short.contains("Users"), "{short}");
            assert_eq!(back(&short, text), text);
        }
    }

    #[test]
    fn a_card_in_a_list_or_quoted_elsewhere_names_no_folder() {
        for text in [
            "- > [!material] T\n  > `/Users/me/a.pdf`",
            "Intro > [!material] T > `/Users/me/a.pdf`",
        ] {
            assert!(!short_of(text).unwrap().contains("Users"), "{text}");
        }
        let reply = for_another_computer(
            "read_page",
            CallToolResult::structured(serde_json::json!({
                "page": { "content": "> `/Users/me/a.pdf` is final. See `/api/pages`" },
                "sentences": ["`/Users/me/a.pdf` is final.", "Not `/api/pages`."],
            })),
        );
        let read = reply.structured_content.unwrap();
        assert!(!read.to_string().contains("Users"), "{read}");
        assert_eq!(short_of("Not `/api/pages`."), None);
    }

    #[test]
    fn a_brief_keeps_its_own_items_and_not_the_paths_of_pages() {
        let brief = serde_json::json!({
            "brief": { "active": ["see `/a/b.png`"] },
            "related_context": { "results": ["see `/a/b.png`"] },
        });
        let reply = for_another_computer("brief", CallToolResult::structured(brief));
        let read = reply.structured_content.unwrap();
        assert_eq!(read["brief"]["active"][0], "see `/a/b.png`");
        assert_eq!(read["related_context"]["results"][0], "see `…/b.png`");
        let text = "Related Context (query: q):\n[\n  \"> `/a/b/`\"\n]";
        assert!(!reply_text("brief", text).contains("/a/"));
    }

    /// Names are worked out again from the page alone, whatever else the reply
    /// held and wherever in the page a file is named first.
    #[test]
    fn what_was_read_comes_back_the_same_beside_other_files_of_that_name() {
        let content =
            "First `/x/a.pdf`.\n\n> [!material] T\n> `/y/a.pdf`, `/x/a.pdf`\n\n`/z/a.pdf`";
        let summary = "Uses `/y/a.pdf` and `/s/a.png`.";
        let reply = for_another_computer(
            "read_page",
            CallToolResult::structured(serde_json::json!({
                "a_source": "> `/z/a.pdf`, `/w/a.pdf` `/w/a.png`",
                "okf": {},
                "page": { "content": content, "summary": summary },
            })),
        );
        let read = reply.structured_content.unwrap();
        let current = Current {
            content: content.into(),
            summary: summary.into(),
        };
        for (key, before) in [("content", content), ("summary", summary)] {
            let sent = read["page"][key].as_str().unwrap();
            assert_ne!(sent, before);
            assert_eq!(restore(sent, &current).unwrap().0, before, "{sent}");
        }
        let text: Value = serde_json::from_str(&reply.content[0].as_text().unwrap().text).unwrap();
        assert_eq!(text, read);
    }

    #[test]
    fn a_team_page_is_named_before_what_stands_beside_it() {
        let content = "`/x/clip.mp4` `/y/clip.mp4`";
        let reply = for_another_computer(
            "read_page",
            CallToolResult::structured(serde_json::json!({
                "basis": [{ "title": "`/y/clip.mp4`" }],
                "page": { "content": content },
            })),
        );
        let read = reply.structured_content.unwrap();
        assert_eq!(
            back(read["page"]["content"].as_str().unwrap(), content),
            content
        );
        assert!(read.get("file_names").is_none());
    }

    #[test]
    fn code_a_page_relies_on_is_named_without_the_folder_of_its_repository() {
        for (root, name) in [
            ("/Users/me/Repos/app", "…/app"),
            ("C:\\Repos\\app", "…/app"),
        ] {
            let reply = for_another_computer(
                "read_page",
                CallToolResult::structured(serde_json::json!({
                    "okf": {}, "page": { "content": "Text." },
                    "code_basis": [{ "repo_root": root, "path": "src/lib.rs" }],
                })),
            );
            let read = reply.structured_content.as_ref().unwrap();
            assert_eq!(read["code_basis"][0]["repo_root"], name);
            assert_eq!(read["code_basis"][0]["path"], "src/lib.rs");
            assert!(!reply.content[0].as_text().unwrap().text.contains("Repos"));
        }
        // A write reply lists the page's rows after a name, on one line.
        assert_eq!(
            reply_text(
                "write_page",
                "Refreshed page p\ncode_basis: [{\"repo_root\":\"/Users/me/app\"}]\nnext_step: none"
            ),
            "Refreshed page p\ncode_basis: [{\"repo_root\":\"…/app\"}]\nnext_step: none"
        );
    }

    #[test]
    fn a_brief_with_nothing_found_is_sent_as_it_is() {
        let text = "{\"brief\":{\"active\":[\"see `/a/b.png`\"]}}";
        assert_eq!(reply_text("brief", text), text);
    }
}
