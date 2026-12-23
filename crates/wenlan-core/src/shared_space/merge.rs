//! Two people's edits of one page, made at the same time from the same
//! version, put together line by line (a three-way merge). Where both
//! changed the same lines differently there is no merge, and the page keeps
//! both as two pages.

use std::collections::HashMap;

/// `ours` and `theirs`, both edits of `base`, as one text: each changed
/// region is taken from the side that changed it. `None` when both changed
/// the same region differently.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Option<String> {
    merge_with(base, ours, theirs, false)
}

/// [`merge3`], where a region both changed differently is taken from
/// `theirs`; the rest is still merged.
pub fn merge3_or_theirs(base: &str, ours: &str, theirs: &str) -> String {
    merge_with(base, ours, theirs, true).unwrap_or_else(|| theirs.to_string())
}

/// `theirs`, except that lines one side only added before or after the base
/// lines stand next to what the other side made of those lines. Lines both
/// began their addition with are there once.
fn theirs_with_additions<'a>(
    base: &[&'a str],
    ours: &[&'a str],
    theirs: &[&'a str],
) -> Vec<&'a str> {
    if let (Some(mine), Some(other)) = (ours.strip_prefix(base), theirs.strip_prefix(base)) {
        let same = mine.iter().zip(other).take_while(|(a, b)| a == b).count();
        [theirs, &mine[same..]].concat()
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
fn merge_with(base: &str, ours: &str, theirs: &str, settle: bool) -> Option<String> {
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
                .or_else(|| settle.then(|| theirs_with_additions(was, mine, other)))?,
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
        assert_eq!(
            merge3_or_theirs("A\n\nB\n\nC", "A1\n\nB1\n\nC", "A\n\nB2\n\nC2"),
            "A1\n\nB2\n\nC2"
        );
        // Lines added next to a line the other side changed are not lost.
        assert_eq!(
            merge3_or_theirs("A\n\nB", "A\n\nB\n\nnew", "A\n\nB2"),
            "A\n\nB2\n\nnew"
        );
        assert_eq!(
            merge3_or_theirs("A\n\nB", "A\n\nB1", "A\n\nB\n\nnew"),
            "A\n\nB1\n\nnew"
        );
        assert_eq!(
            merge3_or_theirs("A", "A\nmilk\neggs", "A\nmilk\nbread"),
            "A\nmilk\nbread\neggs"
        );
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
