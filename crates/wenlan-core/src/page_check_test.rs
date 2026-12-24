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
    let longer = "The sourdough starter peaks four to six hours after a feeding.";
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
    ] {
        assert_eq!(distinct_sources(&[one, other]).len(), 2, "{other}");
    }
}

#[test]
fn a_long_page_from_one_line_is_padded() {
    let body = format!("{STARTER} [1] ").repeat(20);
    assert_eq!(
        page_problems("Sourdough timing", &body, &[STARTER, STARTER]),
        [PageProblem::Padded]
    );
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
