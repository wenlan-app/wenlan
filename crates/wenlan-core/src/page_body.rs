// SPDX-License-Identifier: Apache-2.0

pub use wenlan_format::page_body::*;

/// The part for people: the whole body when it has no marker.
pub fn human_part(body: &str) -> &str {
    split_body(body).map(|s| s.human).unwrap_or(body)
}

/// The details for AI, when the body has a marker.
pub fn details_part(body: &str) -> Option<&str> {
    split_body(body).map(|s| s.details)
}

/// The short text: the first paragraph of the human part. Leading `#`
/// headings and blank lines are skipped; a paragraph ends at a blank line or
/// the next heading.
pub fn short_part(body: &str) -> &str {
    let human = human_part(body);
    let mut start: Option<usize> = None;
    let mut end = human.len();
    for (offset, line) in lines_with_offsets(human) {
        let trimmed = line.trim();
        match start {
            None => {
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                start = Some(offset);
            }
            Some(_) => {
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    end = offset;
                    break;
                }
            }
        }
    }
    match start {
        Some(start) => human[start..end].trim(),
        None => "",
    }
}

/// The three layers the read API returns beside the whole body.
pub fn body_parts(body: &str) -> wenlan_types::chat_check::PageBodyParts {
    let split = split_body(body);
    wenlan_types::chat_check::PageBodyParts {
        short: short_part(body).to_string(),
        human: split
            .as_ref()
            .map(|s| s.human)
            .unwrap_or_else(|| body.trim_end())
            .to_string(),
        details: split.as_ref().map(|s| s.details.to_string()),
        details_heading: split.and_then(|s| s.heading.map(str::to_string)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_the_anchor_whatever_the_heading_says() {
        let body = "Short for people.\n\n<!-- wenlan:details -->\n## Para la máquina\n\nRun `x`.\n";
        let split = split_body(body).expect("marker");
        assert_eq!(split.human, "Short for people.");
        assert_eq!(split.details, "Run `x`.");
        assert_eq!(split.heading, Some("Para la máquina"));
        assert_eq!(split.marker_offset, body.find("<!--").unwrap());
    }

    #[test]
    fn recognizes_every_localized_heading_without_the_anchor() {
        for (_, title) in DETAILS_HEADINGS {
            let body = format!("Opening.\n\n## {title}\n\ndetail\n");
            let split = split_body(&body).unwrap_or_else(|| panic!("{title} not found"));
            assert_eq!(split.human, "Opening.");
            assert_eq!(split.details, "detail");
            assert_eq!(split.heading, Some(*title));
        }
        // Spacing and case do not matter.
        let body = "Opening.\n## 給AI的細節\nx";
        assert_eq!(split_body(body).unwrap().details, "x");
        let body = "Opening.\n##   details FOR ai ##\nx";
        assert_eq!(split_body(body).unwrap().details, "x");
    }

    #[test]
    fn ignores_other_headings_and_fenced_code() {
        assert!(split_body("One.\n\n## Background\n\ntext").is_none());
        assert!(split_body("One.\n\n### Details for AI\n\ntext").is_none());
        let fenced = "One.\n\n```md\n<!-- wenlan:details -->\n## Details for AI\n```\n\nafter";
        assert!(split_body(fenced).is_none());
        let tilde = "One.\n~~~\n## 給 AI 的細節\n~~~\n";
        assert!(split_body(tilde).is_none());
    }

    #[test]
    fn only_the_first_marker_splits() {
        let body = "A.\n## Details for AI\nB\n## 給 AI 的細節\nC";
        let split = split_body(body).unwrap();
        assert_eq!(split.human, "A.");
        assert_eq!(split.details, "B\n## 給 AI 的細節\nC");
    }

    #[test]
    fn anchor_without_heading_still_splits() {
        let split = split_body("A.\n<!-- wenlan:details -->\nB").unwrap();
        assert_eq!(split.human, "A.");
        assert_eq!(split.details, "B");
        assert_eq!(split.heading, None);
    }

    #[test]
    fn crlf_bodies_split_cleanly() {
        let split =
            split_body("A.\r\n\r\n<!-- wenlan:details -->\r\n## Details for AI\r\n\r\nB\r\n")
                .unwrap();
        assert_eq!(split.human, "A.");
        assert_eq!(split.details, "B");
        assert_eq!(split.heading, Some("Details for AI"));
    }

    #[test]
    fn body_parts_carry_all_three_layers() {
        let parts = body_parts(
            "Short.\n\nMore for people.\n\n<!-- wenlan:details -->\n## Details for AI\n\nAI only.",
        );
        assert_eq!(parts.short, "Short.");
        assert_eq!(parts.human, "Short.\n\nMore for people.");
        assert_eq!(parts.details.as_deref(), Some("AI only."));
        assert_eq!(parts.details_heading.as_deref(), Some("Details for AI"));
        let plain = body_parts("Just this.\n");
        assert_eq!(plain.human, "Just this.");
        assert_eq!(plain.details, None);
        assert_eq!(plain.details_heading, None);
    }

    #[test]
    fn helpers_fall_back_to_the_whole_body() {
        assert_eq!(human_part("Only people text."), "Only people text.");
        assert_eq!(details_part("Only people text."), None);
    }

    #[test]
    fn short_is_the_first_paragraph_of_the_human_part() {
        let body = "# Title\n\nFirst sentence. Second one.\nStill first.\n\nSecond para.\n\n<!-- wenlan:details -->\n## Details for AI\nx";
        assert_eq!(
            short_part(body),
            "First sentence. Second one.\nStill first."
        );
        assert_eq!(short_part("Only one."), "Only one.");
        assert_eq!(short_part("One.\n## Heading\nTwo."), "One.");
        assert_eq!(short_part(""), "");
        assert_eq!(
            short_part("<!-- wenlan:details -->\n## Details for AI\nonly ai"),
            ""
        );
    }

    #[test]
    fn join_round_trips_through_split() {
        for locale in [
            None,
            Some("en-US"),
            Some("zh-TW"),
            Some("zh-CN"),
            Some("es-ES"),
            Some("fr"),
        ] {
            let body = join_body("For people.", "For AI.", locale);
            let split = split_body(&body).expect("joined body splits");
            assert_eq!(split.human, "For people.");
            assert_eq!(split.details, "For AI.");
            assert_eq!(split.heading, Some(details_heading(locale)));
        }
        assert_eq!(join_body("Only.\n", "  ", None), "Only.");
    }

    #[test]
    fn locale_picks_the_heading() {
        assert_eq!(details_heading(None), "給 AI 的細節");
        assert_eq!(details_heading(Some("zh-Hant-TW")), "給 AI 的細節");
        assert_eq!(details_heading(Some("zh_CN")), "给 AI 的细节");
        assert_eq!(details_heading(Some("en")), "Details for AI");
        assert_eq!(details_heading(Some("es-419")), "Detalles para la IA");
        assert_eq!(details_heading(Some("ja")), DETAILS_HEADING_DEFAULT);
    }
}
