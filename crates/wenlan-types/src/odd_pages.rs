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
    /// Nothing when every page is fine, so a clean library stays quiet.
    pub fn render_text(&self) -> String {
        if self.pages.is_empty() {
            return String::new();
        }
        let mut text = format!(
            "Pages to look at ({} of {} written by AI; nothing was changed):\n",
            self.pages.len(),
            self.checked
        );
        for page in &self.pages {
            let twin = self.pages.iter().filter(|p| p.title == page.title).count() > 1;
            let space = match &page.space {
                Some(space) if twin => format!(" (in {space})"),
                _ => String::new(),
            };
            text.push_str(&format!(
                "  - {}{space}: {}\n",
                page.title,
                page.reasons.join("; ")
            ));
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
        assert!(text.starts_with("Pages to look at (1 of 3 written by AI"));
        assert!(text.contains("  - Overview: the title says nothing; it is cut off\n"));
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
        assert!(text.contains("  - Overview (in bakery): "));
        assert!(text.contains("  - Overview (in garden): "));
    }
}
