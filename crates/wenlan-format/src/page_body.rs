// SPDX-License-Identifier: Apache-2.0
//! Two lengths in one page body (UX-VIEW-2/3).
//!
//! A page is one Markdown body. The part for people comes first; a fixed
//! marker heading then starts the details meant for AI tools:
//!
//! ```text
//! One plain paragraph that states the point, for a person.
//!
//! <!-- wenlan:details -->
//! ## 給 AI 的細節
//!
//! Exact commands, paths, edge cases…
//! ```
//!
//! The heading text is localized, so it is not what identifies the marker:
//! the HTML comment anchor on the line above it is. A body written by hand or
//! by an AI tool without the anchor is still recognized when its heading is
//! one of the known localized titles. Lines inside fenced code blocks never
//! count. Only the first marker splits; a later one stays in the details.

/// Stable anchor written on the line above the details heading. It is what
/// detection keys on, whatever the heading says.
pub const DETAILS_ANCHOR: &str = "<!-- wenlan:details -->";

/// The canonical heading, used when no locale is known (the spec's marker).
pub const DETAILS_HEADING_DEFAULT: &str = "給 AI 的細節";

/// Localized titles of the details heading, `(locale, title)`. Detection
/// accepts any of them without the anchor; writers pick one by locale.
pub const DETAILS_HEADINGS: &[(&str, &str)] = &[
    ("zh-Hant", "給 AI 的細節"),
    ("zh-Hans", "给 AI 的细节"),
    ("en", "Details for AI"),
    ("es", "Detalles para la IA"),
];

/// A body split at its details marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodySplit<'a> {
    /// Everything before the marker, trailing whitespace removed.
    pub human: &'a str,
    /// Everything after the heading line, surrounding blank lines removed.
    pub details: &'a str,
    /// The heading text as written (without `## `), when there is one.
    pub heading: Option<&'a str>,
    /// Byte offset where the marker starts (the anchor line, else the heading).
    pub marker_offset: usize,
}

/// The heading title for `locale` (`zh-Hant`, `zh-TW`, `zh-Hans`, `zh-CN`,
/// `en-US`, `es`…). Unknown or missing locales get the spec's default.
pub fn details_heading(locale: Option<&str>) -> &'static str {
    let Some(locale) = locale.map(str::trim).filter(|l| !l.is_empty()) else {
        return DETAILS_HEADING_DEFAULT;
    };
    let lower = locale.to_ascii_lowercase().replace('_', "-");
    let key = if lower.starts_with("zh") {
        if lower.contains("hans") || lower.ends_with("-cn") || lower.ends_with("-sg") {
            "zh-Hans"
        } else {
            "zh-Hant"
        }
    } else if lower.starts_with("es") {
        "es"
    } else if lower.starts_with("en") {
        "en"
    } else {
        return DETAILS_HEADING_DEFAULT;
    };
    DETAILS_HEADINGS
        .iter()
        .find(|(l, _)| *l == key)
        .map(|(_, title)| *title)
        .unwrap_or(DETAILS_HEADING_DEFAULT)
}

/// The two marker lines a writer puts before the details: the anchor, then
/// the localized heading.
pub fn details_marker(locale: Option<&str>) -> String {
    format!("{DETAILS_ANCHOR}\n## {}", details_heading(locale))
}

/// Join a human part and a details part into one body. Empty details give the
/// human part alone, with no marker.
pub fn join_body(human: &str, details: &str, locale: Option<&str>) -> String {
    let human = human.trim_end();
    let details = details.trim();
    if details.is_empty() {
        return human.to_string();
    }
    format!("{human}\n\n{}\n\n{details}\n", details_marker(locale))
}

fn normalized_heading_key(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_known_heading(text: &str) -> bool {
    let key = normalized_heading_key(text);
    DETAILS_HEADINGS
        .iter()
        .any(|(_, title)| normalized_heading_key(title) == key)
}

/// `## Title` → `Title`. Only level-2 headings are markers.
fn level_two_heading(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix("##")?;
    if rest.starts_with('#') {
        return None;
    }
    let title = rest.trim();
    // A closing `##` sequence is allowed in ATX headings.
    let title = title.trim_end_matches('#').trim_end();
    (!title.is_empty()).then_some(title)
}

fn is_fence(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

/// Lines of `body` with their byte offsets, keeping line endings out.
pub fn lines_with_offsets(body: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0usize;
    body.split_inclusive('\n').map(move |raw| {
        let start = offset;
        offset += raw.len();
        (start, raw.trim_end_matches(['\n', '\r']))
    })
}

/// Split `body` at its first details marker, or `None` when it has none.
pub fn split_body(body: &str) -> Option<BodySplit<'_>> {
    let lines: Vec<(usize, &str)> = lines_with_offsets(body).collect();
    let mut fence: Option<&'static str> = None;
    for (index, (offset, line)) in lines.iter().enumerate() {
        if let Some(open) = fence {
            if line.trim_start().starts_with(open) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = is_fence(line) {
            fence = Some(open);
            continue;
        }
        if line.trim() == DETAILS_ANCHOR {
            // The heading is the next non-blank line, when it is a heading.
            let next = lines[index + 1..]
                .iter()
                .find(|(_, l)| !l.trim().is_empty());
            let (heading, details_start) = match next {
                Some((next_offset, next_line)) => match level_two_heading(next_line) {
                    Some(title) => (Some(title), next_offset + next_line.len()),
                    None => (None, offset + line.len()),
                },
                None => (None, offset + line.len()),
            };
            return Some(build_split(body, *offset, heading, details_start));
        }
        if let Some(title) = level_two_heading(line) {
            if is_known_heading(title) {
                return Some(build_split(body, *offset, Some(title), offset + line.len()));
            }
        }
    }
    None
}

fn build_split<'a>(
    body: &'a str,
    marker_offset: usize,
    heading: Option<&'a str>,
    details_start: usize,
) -> BodySplit<'a> {
    let details_start = details_start.min(body.len());
    BodySplit {
        human: body[..marker_offset].trim_end(),
        details: body[details_start..].trim_matches(|c: char| c == '\n' || c == '\r'),
        heading,
        marker_offset,
    }
}
