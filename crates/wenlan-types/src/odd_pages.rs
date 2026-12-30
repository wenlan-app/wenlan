// SPDX-License-Identifier: Apache-2.0
//! `GET /api/pages/odd`: the pages an AI wrote that need a look, named with
//! the reason. `wenlan lint` and the MCP `lint` tool print it under their
//! report. Reading only; nothing here changes a page.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OddPage {
    pub page_id: String,
    pub title: String,
    /// Told only when another page in the list has the same title.
    #[serde(default)]
    pub space: Option<String>,
    /// Plain words, such as "most sentences name no source".
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OddPagesResponse {
    /// AI-written pages read.
    pub checked: usize,
    pub pages: Vec<OddPage>,
}

impl OddPagesResponse {
    /// Nothing when every page is fine, so a clean library stays quiet. A page
    /// stands once, under the first of its reasons, the most common reason
    /// first.
    pub fn render_text(&self) -> String {
        if self.pages.is_empty() {
            return String::new();
        }
        let mut text = format!(
            "\nPages to look at ({} of {} written by AI; nothing was changed):\n",
            self.pages.len(),
            self.checked
        );
        let mut groups: Vec<(&str, Vec<&OddPage>)> = Vec::new();
        for page in &self.pages {
            let reason = page.reasons.first().map(String::as_str).unwrap_or_default();
            match groups.iter_mut().find(|(known, _)| *known == reason) {
                Some((_, pages)) => pages.push(page),
                None => groups.push((reason, vec![page])),
            }
        }
        groups.sort_by_key(|(_, pages)| std::cmp::Reverse(pages.len()));
        let line = |page: &OddPage| {
            let twin = self.pages.iter().filter(|p| p.title == page.title).count() > 1;
            let space = match &page.space {
                Some(space) if twin => format!(" (in {space})"),
                _ => String::new(),
            };
            let also = match page.reasons.get(1..) {
                Some(more) if !more.is_empty() => format!("; also {}", more.join("; ")),
                _ => String::new(),
            };
            format!("    - {}{space}{also}\n", page.title)
        };
        for (reason, pages) in groups {
            text.push_str(&format!("  {reason} ({}):\n", pages.len()));
            text.extend(pages.into_iter().map(line));
        }
        text.push_str(
            "  To fix one, ask your AI tool to rewrite, rename or delete it by its title.\n",
        );
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_pages_are_named_with_their_reasons_and_a_clean_library_says_nothing() {
        assert_eq!(OddPagesResponse::default().render_text(), "");
        let text = OddPagesResponse {
            checked: 3,
            pages: vec![OddPage {
                page_id: "page_1".into(),
                title: "Overview".into(),
                space: Some("bakery".into()),
                reasons: vec!["the title says nothing".into(), "it is cut off".into()],
            }],
        }
        .render_text();
        assert!(text.starts_with("\nPages to look at (1 of 3 written by AI"));
        assert!(
            text.contains("  the title says nothing (1):\n    - Overview; also it is cut off\n")
        );
        assert!(!text.contains("page_1"));

        let same = |space: &str| OddPage {
            page_id: space.into(),
            title: "Overview".into(),
            space: Some(space.into()),
            reasons: vec!["it is cut off".into()],
        };
        let text = OddPagesResponse {
            checked: 2,
            pages: vec![same("bakery"), same("garden")],
        }
        .render_text();
        assert!(text.contains("    - Overview (in bakery)\n"));
        assert!(text.contains("    - Overview (in garden)\n"));
    }
}
