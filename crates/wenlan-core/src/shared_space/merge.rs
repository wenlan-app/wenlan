//! Two people's edits of one page, made at the same time from the same
//! version, put together line by line (a three-way merge). Where both
//! changed the same lines differently there is no merge, and the page keeps
//! both as two pages.

use std::collections::{HashMap, HashSet};

/// `ours` and `theirs`, both edits of `base`, as one text: each changed
/// region is taken from the side that changed it. `None` when both changed
/// the same region differently.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Option<String> {
    merge_with(base, ours, theirs, None)
}

/// [`merge3`], where a region both changed differently is taken from
/// `theirs`; the rest is still merged. `earlier` holds the lines of `ours`
/// that came from an earlier state of `theirs`: in such a region they are
/// what `theirs` has replaced since, not someone else's text.
pub fn merge3_or_theirs(base: &str, ours: &str, theirs: &str, earlier: &HashSet<String>) -> String {
    merge_with(base, ours, theirs, Some(earlier)).unwrap_or_else(|| theirs.to_string())
}

/// `rest` after `theirs`, a blank line between them where `rest` had one.
fn followed_by<'a>(theirs: &[&'a str], rest: &[&'a str], blank_before: bool) -> Vec<&'a str> {
    let blank = |line: &&str| line.trim().is_empty();
    let leading = rest.iter().take_while(|line| blank(line)).count();
    let mut out = theirs.to_vec();
    if leading < rest.len() {
        if (leading > 0 || blank_before) && !theirs.last().is_some_and(blank) {
            out.push("");
        }
        out.extend(&rest[leading..]);
    }
    out
}

/// The parts of `lines` between blank lines; a code block stays whole.
fn blocks<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut out: Vec<Vec<&str>> = vec![Vec::new()];
    let mut in_code = false;
    for line in lines {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        }
        if line.trim().is_empty() && !in_code {
            out.push(Vec::new());
        } else if let Some(block) = out.last_mut() {
            block.push(line);
        }
    }
    out.retain(|block| !block.is_empty());
    out
}

/// `theirs`, except that lines one side only added before or after the base
/// lines stand next to what the other side made of those lines. Lines both
/// began their addition with are there once, and a block from an earlier
/// state of `theirs` is not an addition.
fn theirs_with_additions<'a>(
    base: &[&'a str],
    ours: &[&'a str],
    theirs: &[&'a str],
    earlier: &HashSet<String>,
) -> Vec<&'a str> {
    let one_side_only_added = base.iter().any(|line| !line.trim().is_empty())
        && [ours, theirs]
            .iter()
            .any(|side| side.starts_with(base) || side.ends_with(base));
    if !one_side_only_added && ours.iter().any(|line| earlier.contains(*line)) {
        let known =
            |line: &&str| earlier.contains(*line) || base.contains(line) || theirs.contains(line);
        let mut others = Vec::new();
        for block in blocks(ours) {
            if !block.iter().all(known) {
                if !others.is_empty() {
                    others.push("");
                }
                others.extend(block);
            }
        }
        return followed_by(theirs, &others, true);
    }
    if let (Some(mine), Some(other)) = (ours.strip_prefix(base), theirs.strip_prefix(base)) {
        let same = mine.iter().zip(other).take_while(|(a, b)| a == b).count();
        let blank_before = same > 0 && mine[same - 1].trim().is_empty();
        followed_by(theirs, &mine[same..], blank_before)
    } else if let Some(added) = ours.strip_prefix(base) {
        [theirs, added].concat()
    } else if let Some(added) = ours.strip_suffix(base) {
        [added, theirs].concat()
    } else if let Some(added) = theirs.strip_prefix(base) {
        [ours, added].concat()
    } else if let Some(added) = theirs.strip_suffix(base) {
        [added, ours].concat()
    } else {
        theirs.to_vec()
    }
}

/// The merge; a region both changed differently ends it, or is settled by
/// [`theirs_with_additions`].
fn merge_with(
    base: &str,
    ours: &str,
    theirs: &str,
    settle: Option<&HashSet<String>>,
) -> Option<String> {
    if ours == theirs || theirs == base {
        return Some(ours.to_string());
    }
    if ours == base {
        return Some(theirs.to_string());
    }
    let base: Vec<&str> = base.split('\n').collect();
    let ours: Vec<&str> = ours.split('\n').collect();
    let theirs: Vec<&str> = theirs.split('\n').collect();
    let in_ours: HashMap<usize, usize> = crate::authorship::lcs_pairs(&base, &ours)
        .into_iter()
        .collect();
    let in_theirs: HashMap<usize, usize> = crate::authorship::lcs_pairs(&base, &theirs)
        .into_iter()
        .collect();
    let mut out: Vec<&str> = Vec::new();
    let (mut b, mut o, mut t) = (0, 0, 0);
    loop {
        // The next base line both sides kept, after where each side is.
        let stable = (b..base.len()).find_map(|k| {
            let (ko, kt) = (*in_ours.get(&k)?, *in_theirs.get(&k)?);
            (ko >= o && kt >= t).then_some((k, ko, kt))
        });
        let (bk, ok, tk) = stable.unwrap_or((base.len(), ours.len(), theirs.len()));
        let (was, mine, other) = (&base[b..bk], &ours[o..ok], &theirs[t..tk]);
        out.extend(
            region(was, mine, other)
                .or_else(|| Some(theirs_with_additions(was, mine, other, settle?)))?,
        );
        let Some((k, ko, kt)) = stable else {
            break;
        };
        out.push(base[k]);
        (b, o, t) = (k + 1, ko + 1, kt + 1);
    }
    Some(out.join("\n"))
}

/// One region between lines both sides kept.
fn region<'a>(base: &[&'a str], ours: &[&'a str], theirs: &[&'a str]) -> Option<Vec<&'a str>> {
    if ours == theirs || theirs == base {
        Some(ours.to_vec())
    } else if ours == base {
        Some(theirs.to_vec())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{merge3, merge3_or_theirs};
    use std::collections::HashSet;

    #[test]
    fn edits_of_different_lines_come_together() {
        let base = "Menu\n\nFish.\nRice.\nCake.";
        let ours = "Menu\n\nFish with lemon.\nRice.\nCake.";
        let theirs = "Menu\n\nFish.\nRice.\nCake and tea.";
        assert_eq!(
            merge3(base, ours, theirs).as_deref(),
            Some("Menu\n\nFish with lemon.\nRice.\nCake and tea.")
        );
    }

    #[test]
    fn lines_added_on_both_sides_in_different_places_are_kept() {
        let base = "A\nB\nC";
        let ours = "A\nA2\nB\nC";
        let theirs = "A\nB\nC\nD";
        assert_eq!(
            merge3(base, ours, theirs).as_deref(),
            Some("A\nA2\nB\nC\nD")
        );
    }

    #[test]
    fn the_same_line_changed_differently_does_not_merge() {
        assert_eq!(merge3("A\nB\nC", "A\nB1\nC", "A\nB2\nC"), None);
    }

    #[test]
    fn an_overlap_takes_theirs_only_where_both_changed() {
        let none = HashSet::new();
        for (base, ours, theirs, merged) in [
            (
                "A\n\nB\n\nC",
                "A1\n\nB1\n\nC",
                "A\n\nB2\n\nC2",
                "A1\n\nB2\n\nC2",
            ),
            // Lines added next to a line the other side changed are not lost.
            ("A\n\nB", "A\n\nB\n\nnew", "A\n\nB2", "A\n\nB2\n\nnew"),
            ("A\n\nB", "A\n\nB1", "A\n\nB\n\nnew", "A\n\nB1\n\nnew"),
            (
                "A",
                "A\nmilk\neggs",
                "A\nmilk\nbread",
                "A\nmilk\nbread\neggs",
            ),
            // Two added paragraphs stay two paragraphs.
            ("A", "A\n\nours", "A\n\ntheirs", "A\n\ntheirs\n\nours"),
        ] {
            assert_eq!(merge3_or_theirs(base, ours, theirs, &none), merged);
        }
    }

    #[test]
    fn an_earlier_state_of_theirs_is_replaced_and_other_text_stays() {
        let earlier =
            HashSet::from(["mine", "B1", "```", "x = 1", "new"].map(|line| line.to_string()));
        for (base, ours, theirs, merged) in [
            ("A", "A\n\nmine", "A\n\nmine more", "A\n\nmine more"),
            (
                "A",
                "A\n\nmine\n\nother",
                "A\n\nmine more",
                "A\n\nmine more\n\nother",
            ),
            ("A\n\nB", "A\n\nB1\n\nother", "A\n\nB2", "A\n\nB2\n\nother"),
        ] {
            assert_eq!(merge3_or_theirs(base, ours, theirs, &earlier), merged);
        }
    }

    #[test]
    fn the_same_change_on_both_sides_is_taken_once() {
        assert_eq!(
            merge3("A\nB", "A\nB!\nC", "A\nB!\nC").as_deref(),
            Some("A\nB!\nC")
        );
    }

    #[test]
    fn a_side_that_changed_nothing_takes_the_other() {
        assert_eq!(merge3("A", "A", "B").as_deref(), Some("B"));
        assert_eq!(merge3("A", "B", "A").as_deref(), Some("B"));
    }
}
