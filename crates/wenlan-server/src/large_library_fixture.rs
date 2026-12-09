// SPDX-License-Identifier: Apache-2.0
//! A long-used library in made-up words: hundreds of ordinary pages, a few
//! dozen hand-written rules across several pages and languages, and many
//! skills. Small sample data hides what such a library does to a list (an
//! item left out, an item shown twice), so list tests read this one.
//!
//! Everything is generated from a counter: no text comes from a real library.

/// How many ordinary pages (not rules) the library holds.
pub(crate) const ORDINARY_PAGES: usize = 338;
/// The Space half of the rule pages belong to.
pub(crate) const SPACE: &str = "Harbor";

pub(crate) struct RulePage {
    pub folder: &'static str,
    pub title: String,
    /// `None`: used in every Space.
    pub space: Option<&'static str>,
    /// The sentences as a person typed them, tag included.
    pub bullets: Vec<String>,
}

impl RulePage {
    pub(crate) fn content(&self) -> String {
        let mut text = format!("How {} goes.\n\n", self.title);
        for bullet in &self.bullets {
            text.push_str("- ");
            text.push_str(bullet);
            text.push('\n');
        }
        text
    }
}

/// A sentence with its tag taken off, as a list shows it.
pub(crate) fn shown(bullet: &str) -> &str {
    ["[decision] ", "[rule] ", "[pitfall] "]
        .iter()
        .find_map(|tag| bullet.strip_prefix(tag))
        .unwrap_or(bullet)
}

/// Twelve rule pages, five sentences each: sixty rules, every one different.
/// Half are used in every Space, half belong to [`SPACE`]. They mix English
/// and Chinese, the three tags, and one sentence far longer than a line.
pub(crate) fn rule_pages() -> Vec<RulePage> {
    const FOLDERS: [&str; 3] = ["Rules", "筆記/規則", "Notes/rules"];
    (0..12)
        .map(|page| {
            let space = (page % 2 == 1).then_some(SPACE);
            let bullets = (0..5)
                .map(|line| {
                    let number = page * 5 + line;
                    match number % 6 {
                        0 => format!("Keep ledger {number} sorted before the weekly count"),
                        1 => format!("第 {number} 條：回覆先寫結論，再寫理由"),
                        2 => format!("[decision] Route {number} uses the north dock from now on"),
                        3 => format!("[rule] Label crate {number} on two sides"),
                        4 => format!("[pitfall] Tide table {number} is off by an hour in winter"),
                        _ => format!("Check valve {number}") + &" then the next valve".repeat(34),
                    }
                })
                .collect();
            RulePage {
                folder: FOLDERS[page % FOLDERS.len()],
                title: format!("Harbor habits {page}"),
                space,
                bullets,
            }
        })
        .collect()
}

/// An ordinary page: its bullets are notes, never rules.
pub(crate) fn ordinary_page(number: usize) -> (&'static str, String, String) {
    const FOLDERS: [&str; 4] = ["Notes", "Logbook/2031", "會議", "Plans"];
    (
        FOLDERS[number % FOLDERS.len()],
        format!("Shift note {number}"),
        format!(
            "What happened on shift {number}.\n\n- Not a rule: pier {number} was repainted\n- 第 {number} 班沒有異常\n"
        ),
    )
}

/// Made-up skill names, sorted the way a list sorts them.
pub(crate) fn skill_names(count: usize) -> Vec<String> {
    (0..count)
        .map(|number| format!("knot-{number:03}"))
        .collect()
}
