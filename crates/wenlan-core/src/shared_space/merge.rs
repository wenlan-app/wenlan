//! Two people's edits of one page, made at the same time from the same
//! version, put together line by line (a three-way merge). Where both
//! changed the same lines differently there is no merge, and the page keeps
//! both as two pages.

use std::collections::HashMap;

/// `ours` and `theirs`, both edits of `base`, as one text: each changed
/// region is taken from the side that changed it. `None` when both changed
/// the same region differently.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Option<String> {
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
        out.extend(region(&base[b..bk], &ours[o..ok], &theirs[t..tk])?);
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

/// `ours` and `theirs`, both edits of `base`, as one text without a conflict:
/// a line only one side changed is taken from that side, what either added
/// stays, and a line both changed is `theirs`. What both added in one place is
/// there once, also when `theirs` typed on.
pub fn merge3_or_theirs(base: &str, ours: &str, theirs: &str) -> String {
    let base: Vec<&str> = base.split('\n').collect();
    let ours = Side::of(&base, ours);
    let theirs = Side::of(&base, theirs);
    // A line one side deleted and the other rewrote is kept.
    let rescued = |at: usize| {
        let (mine, other) = (ours.lines[at], theirs.lines[at]);
        mine.is_none() != other.is_none() && mine.or(other) != Some(base[at])
    };
    let mut out: Vec<&str> = Vec::new();
    for at in 0..=base.len() {
        out.extend(both_added(&ours.added[at], &theirs.added[at]));
        let Some(was) = base.get(at) else {
            break;
        };
        let (mine, other) = (ours.lines[at], theirs.lines[at]);
        let next_to_rescued =
            (at > 0 && rescued(at - 1)) || (at + 1 < base.len() && rescued(at + 1));
        out.extend(if rescued(at) {
            mine.or(other)
        } else if is_blank(was) && next_to_rescued {
            Some(*was)
        } else if other == Some(*was) {
            mine
        } else {
            other
        });
    }
    out.join("\n")
}

/// One edit of a text, told by the lines of the text it was made on.
struct Side<'a> {
    /// What each line became; `None` when it was deleted.
    lines: Vec<Option<&'a str>>,
    /// What was added before each line, and after the last.
    added: Vec<Vec<&'a str>>,
}

impl<'a> Side<'a> {
    fn of(base: &[&'a str], text: &'a str) -> Self {
        let text: Vec<&str> = text.split('\n').collect();
        let mut side = Side {
            lines: vec![None; base.len()],
            added: vec![Vec::new(); base.len() + 1],
        };
        let (mut b, mut t) = (0, 0);
        let end = (base.len(), text.len());
        for (kb, kt) in crate::authorship::lcs_pairs(base, &text)
            .into_iter()
            .chain([end])
        {
            // Between two kept lines: rewritten one for one where they are
            // most alike, the rest added.
            let (was, now) = (&base[b..kb], &text[t..kt]);
            let rewritten = was.len().min(now.len());
            let spare = now.len() - rewritten;
            let mut from = 0;
            // A very long rewrite is not worth the search.
            if spare.saturating_mul(rewritten) <= 100_000 {
                let mut most = alike(was, now);
                for at in 1..=spare {
                    let score = alike(was, &now[at..]);
                    if score > most {
                        (from, most) = (at, score);
                    }
                }
            }
            for at in 0..rewritten {
                side.lines[b + at] = Some(now[from + at]);
            }
            side.added[b].extend(&now[..from]);
            side.added[b + rewritten].extend(&now[from + rewritten..]);
            if kb < base.len() {
                side.lines[kb] = Some(text[kt]);
            }
            (b, t) = (kb + 1, kt + 1);
        }
        side
    }
}

/// How many letters the lines of `a` and `b` start with in common.
fn alike(a: &[&str], b: &[&str]) -> usize {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count())
        .sum()
}

/// What `ours` and `theirs` added in one place. Lines both began with are
/// there once.
fn both_added<'a>(ours: &[&'a str], theirs: &[&'a str]) -> Vec<&'a str> {
    if theirs.is_empty() {
        return ours.to_vec();
    }
    let mut same = ours.iter().zip(theirs).take_while(|(a, b)| a == b).count();
    // Not into a code block: what is left of it would have one fence.
    let fence = |line: &&str| line.trim_start().starts_with("```");
    if ours[..same].iter().filter(|line| fence(line)).count() % 2 == 1 {
        same = ours[..same].iter().rposition(fence).unwrap_or(same);
    }
    // The blank line before what is left belongs to it.
    if same > 0 && is_blank(&ours[same - 1]) {
        same -= 1;
    }
    joined(theirs, &new_blocks(&ours[same..], theirs))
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

/// `text` holds `block`, or holds it with more after its last line.
fn holds(text: &[&str], block: &[&str]) -> bool {
    let Some((last, before)) = block.split_last() else {
        return true;
    };
    text.windows(block.len()).any(|at| {
        at.split_last()
            .is_some_and(|(end, start)| start == before && end.starts_with(last))
    })
}

fn is_blank(line: &&str) -> bool {
    line.trim().is_empty()
}

/// The blocks of `added` that `text` does not hold, between blank lines where
/// `added` had them.
fn new_blocks<'a>(added: &[&'a str], text: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    for mut block in blocks(added) {
        // Of a list both sides added to, only the items `text` lacks.
        let item = |line: &&str| {
            let line = line.trim_start();
            ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
        };
        let shared = block
            .iter()
            .take_while(|line| item(line) && text.contains(line))
            .count();
        block.drain(..shared);
        if !holds(text, &block) {
            if !out.is_empty() {
                out.push("");
            }
            out.extend(block);
        }
    }
    if !out.is_empty() {
        if added.first().is_some_and(is_blank) {
            out.insert(0, "");
        }
        if added.last().is_some_and(is_blank) {
            out.push("");
        }
    }
    out
}

/// `first`, then `second`, with one blank line between them where either
/// has one.
fn joined<'a>(first: &[&'a str], second: &[&'a str]) -> Vec<&'a str> {
    let second = match second.split_first() {
        Some((line, rest)) if is_blank(line) && first.last().is_some_and(is_blank) => rest,
        _ => second,
    };
    [first, second].concat()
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
        for (base, ours, theirs, merged) in [
            ("A//B//C", "A1//B1//C", "A//B2//C2", "A1//B2//C2"),
            // Lines added next to a line the other side changed are not lost.
            ("A//B", "A//B//new", "A//B2", "A//B2//new"),
            ("A//B", "A//B1", "A//B//new", "A//B1//new"),
            ("A//B//C", "A//B1//C", "A//B//new//C", "A//B1//new//C"),
            ("A", "A/milk/eggs", "A/milk/bread", "A/milk/bread/eggs"),
            // Two added paragraphs stay two paragraphs.
            ("A", "A//ours", "A//theirs", "A//theirs//ours"),
            // An editor that kept its own copy saves again, typed on.
            ("A", "A//he", "A//hello", "A//hello"),
            ("A", "A//he//other", "A//hello", "A//hello//other"),
            ("- a/- b", "- a/- b/- c", "- a/- b2/- c", "- a/- b2/- c"),
            ("A//B", "A//B//mine", "A//B2//mine", "A//B2//mine"),
            ("A//B", "A//B1", "A//new//B", "A//new//B1"),
            ("A//B", "A//new//B1", "A//new//B", "A//new//B1"),
            ("A//B", "A//new//B", "A//file//B", "A//file//new//B"),
            ("Todo", "Buy milk", "Todo//Buy", "Buy milk//Buy"),
            ("A//B", "A//n1//B//n2", "A//B2", "A//n1//B2//n2"),
            ("A//B", "A//B1", "A//n1//B//n2", "A//n1//B1//n2"),
            ("- a/- b", "- a1/- b", "- a/- b2", "- a1/- b2"),
            (
                "- a/- b",
                "- a/- b/- c/- d",
                "- a/- b2/- c",
                "- a/- b2/- c/- d",
            ),
            // A code block stays whole.
            (
                "A",
                "A//```/x=1/```",
                "A//```/x=2/```",
                "A//```/x=2/```//```/x=1/```",
            ),
            (
                "A",
                "A//```/x/```//```/y//z/```",
                "A//```/x/```/more",
                "A//```/x/```/more//```/y//z/```",
            ),
        ] {
            let lines = |text: &str| text.replace('/', "\n");
            assert_eq!(
                merge3_or_theirs(&lines(base), &lines(ours), &lines(theirs)),
                lines(merged)
            );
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
