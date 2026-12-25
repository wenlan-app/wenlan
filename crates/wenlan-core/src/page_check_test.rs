// SPDX-License-Identifier: Apache-2.0
use super::{distinct_sources, page_problems, uncited_sentences, PageProblem};

const STARTER: &str = "The sourdough starter peaks four to six hours after feeding.";
const BULK: &str = "Below 22 degrees the bulk ferment needs about eight hours.";

#[test]
fn a_short_page_that_cites_its_sources_is_fine() {
    let body = "The sourdough starter peaks four to six hours after feeding. [1] Below 22 \
                degrees the bulk ferment needs about eight hours [2].\n\n## Open Questions\n\
                - Does rye flour change the timing?";
    assert_eq!(
        page_problems("Sourdough timing", body, &[STARTER, BULK]),
        []
    );
}

#[test]
fn copies_of_one_sentence_are_one_source() {
    let copy = "the sourdough starter peaks four to six hours after feeding";
    let longer = "In winter the sourdough starter peaks four to six hours after feeding, at best.";
    assert_eq!(distinct_sources(&[STARTER, copy, longer]).len(), 1);
    assert_eq!(distinct_sources(&[STARTER, BULK]).len(), 2);
    assert_eq!(
        distinct_sources(&["酵頭餵養後四到六小時達到高峰", "四到六小時達到高峰。"]).len(),
        1
    );
    assert_eq!(distinct_sources(&["", "  "]).len(), 0);
    for (one, other) in [
        ("Backups run every 4 hours.", "Backups run every 6 hours."),
        (
            "The staging daemon listens on port 7878.",
            "The production daemon listens on port 7878.",
        ),
        ("It listens on port 7878 at home.", "It listens on port 78"),
        (
            "The staging daemon writes its nightly backup to the second disk, keeps seven of \
             them and then removes the oldest one.",
            "The production daemon writes its nightly backup to the second disk, keeps seven of \
             them and then removes the oldest one.",
        ),
        (
            "生產環境的資料庫備份每4小時執行一次並保留七天。",
            "生產環境的資料庫備份每6小時執行一次並保留七天。",
        ),
        ("備份每14小時一次", "4小時一次"),
    ] {
        assert_eq!(distinct_sources(&[one, other]).len(), 2, "{other}");
    }
}

#[test]
fn a_long_page_from_one_line_is_padded() {
    let body = format!("{STARTER} [1] Good timing brings lasting confidence. ").repeat(15);
    assert_eq!(
        page_problems("Sourdough timing", &body, &[STARTER, STARTER]),
        [PageProblem::Padded]
    );
    // As long, but every sentence names its source.
    let cited = format!("{STARTER} [1] ").repeat(20);
    assert_eq!(page_problems("Sourdough timing", &cited, &[STARTER]), []);
    // The same length from enough material is fine, and a page whose sources
    // cannot be read is not judged on length.
    let long = (0..40)
        .map(|n| format!("loaf{n} rises in tin{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(page_problems("Sourdough timing", &body, &[&long]), []);
    assert_eq!(page_problems("Sourdough timing", &body, &[]), []);
}

#[test]
fn a_page_that_mostly_names_no_source_is_found() {
    let body = "The starter peaks after feeding [1]. Bakers value this. It brings consistency. \
                It also supports planning.";
    assert_eq!(uncited_sentences(body), (3, 4));
    assert_eq!(
        page_problems("Sourdough timing", body, &[STARTER]),
        [PageProblem::MostlyUncited]
    );
    assert_eq!(
        uncited_sentences("酵頭四小時後達到高峰。[1]這對麵包師傅很有價值。"),
        (1, 2)
    );
    assert_eq!(
        uncited_sentences(
            "## Bulk\n| a long cell | another cell |\n```\nsome code here\n```\nIt needs:"
        ),
        (0, 0)
    );
    // Wrapped prose, a list under a cited line, a quote before the number and
    // a web address all name their source.
    for cited in [
        "The sourdough starter peaks four to six hours\nafter feeding and then falls back\nto \
         where it began the day before. [1]",
        "The baker keeps these tools close by [1]:\n\n- a wide steel scraper\n- a digital scale",
        "師傅說「酵頭四小時後達到高峰。」[1]",
        "The full schedule is kept at https://example.com/bread",
        "The sourdough starter peaks after four hours. [[mem_1a2b3c4d5e6f]]",
        "The sourdough starter peaks after four hours (source: merged_1a2b3c4d).",
        "The sourdough starter peaks after four hours [[bakery::/notes/starter.md::0]].",
    ] {
        assert_eq!(uncited_sentences(cited).0, 0, "{cited}");
    }
    let next_section = "The baker keeps these close by [1]:\n- a wide steel scraper\n\n## Risks\n\
                        - the whole loaf may collapse";
    assert_eq!(uncited_sentences(next_section), (1, 2));
    assert_eq!(
        uncited_sentences(
            "酵頭四小時後達到高峰。[1]\n\n## 未解問題\n- 裸麥粉會不會改變時間還不清楚。"
        ),
        (0, 1)
    );
}

#[test]
fn ids_a_cut_end_and_a_title_that_says_nothing_are_found() {
    let cited = |text: &str| format!("{text} [1]");
    let ids = cited("Rows mem_0a1b2c3d4e5f and mem_1a1b2c3d4e5f hold the starter times.");
    assert_eq!(
        page_problems("Sourdough timing", &ids, &[STARTER]),
        [PageProblem::InternalIds]
    );
    let one = cited("The row mem_0a1b2c3d4e5f holds the starter times.");
    assert_eq!(page_problems("Sourdough timing", &one, &[STARTER]), []);

    let cut = format!("{STARTER} [1]\n\nBelow 22 degrees the bulk ferment needs about [2]");
    assert_eq!(
        page_problems("Sourdough timing", &cut, &[STARTER, BULK]),
        [PageProblem::CutOff]
    );
    let list = format!("{STARTER} [1]\n\n- Feed the starter with rye flour every morning [2]");
    assert_eq!(
        page_problems("Sourdough timing", &list, &[STARTER, BULK]),
        []
    );

    let link = format!("{STARTER} [1]\n\nThe full schedule is kept at https://example.com/bread");
    assert_eq!(page_problems("Sourdough timing", &link, &[STARTER]), []);
    let rows = format!("```\nrows = [[1, 2],\n  [3, 4]]\n```\n\n{STARTER} [1]");
    assert_eq!(page_problems("Sourdough timing", &rows, &[STARTER]), []);
    let command = format!("{STARTER} [1]\n\n## Details for AI\nbake --hours 8 --rye");
    assert_eq!(page_problems("Sourdough timing", &command, &[STARTER]), []);
    let code = format!("{STARTER} [1]\n\n```\nmem_0a1b2c3d4e5f\nmem_1a1b2c3d4e5f\n```");
    assert_eq!(page_problems("Sourdough timing", &code, &[STARTER]), []);

    for title in [
        "Overview",
        "Notes",
        "bread-plan (section_h0/1)",
        "/tmp/bread.md",
    ] {
        assert_eq!(
            page_problems(title, &cited(STARTER), &[STARTER]),
            [PageProblem::RawTitle],
            "{title}"
        );
    }
    for title in [
        "Overview of the oven",
        "/steep command",
        "Sourdough timing",
        "decade",
        "麵包",
    ] {
        assert_eq!(
            page_problems(title, &cited(STARTER), &[STARTER]),
            [],
            "{title}"
        );
    }
}
