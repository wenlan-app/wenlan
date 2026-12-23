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
/// there once, also when `theirs` typed on. Texts too far apart to match line
/// by line are [`merge3`]d, or `theirs`.
pub fn merge3_or_theirs(base: &str, ours: &str, theirs: &str) -> String {
    // A fence left open could pair with the next block's: then every line is
    // on its own.
    let whole_code = [base, ours, theirs].into_iter().all(fences_close);
    let lines = units(base, whole_code);
    let side = |text| Side::of(&lines, units(text, whole_code));
    let (Some(mine), Some(other)) = (side(ours), side(theirs)) else {
        return merge3(base, ours, theirs).unwrap_or_else(|| theirs.to_string());
    };
    line_by_line(&lines, &mine, &other)
}

fn line_by_line(base: &[&str], ours: &Side<'_>, theirs: &Side<'_>) -> String {
    // A line one side deleted and the other rewrote is kept.
    let rescued = |at: usize| {
        let (mine, other) = (ours.lines[at], theirs.lines[at]);
        mine.is_none() != other.is_none() && mine.or(other).is_some_and(|line| line != base[at])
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
        if rescued(at) {
            // Not glued to what the other side put in its place.
            let put = !ours.added[at].is_empty() || !theirs.added[at].is_empty();
            if put && !out.last().is_some_and(is_blank) {
                out.push("");
            }
            out.extend(mine.or(other));
        } else if is_blank(was)
            && next_to_rescued
            && mine.or(other).is_none_or(|line| is_blank(&line))
            && other.is_none_or(|line| is_blank(&line))
        {
            out.push(was);
        } else if other == Some(*was) {
            out.extend(mine);
        } else {
            out.extend(other);
        }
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
    /// `None` when what differs is too long to match line by line.
    fn of(base: &[&'a str], text: Vec<&'a str>) -> Option<Self> {
        let mut side = Side {
            lines: vec![None; base.len()],
            added: vec![Vec::new(); base.len() + 1],
        };
        let head = base.iter().zip(&text).take_while(|(was, now)| was == now);
        let head = head.count();
        let (was, now) = (&base[head..], &text[head..]);
        let tail = was.iter().rev().zip(now.iter().rev());
        let tail = tail.take_while(|(was, now)| was == now).count();
        let (was, now) = (&was[..was.len() - tail], &now[..now.len() - tail]);
        let kept = (0..head)
            .map(|at| (at, at))
            .chain(
                same_lines(was, now)?
                    .into_iter()
                    .map(|(b, t)| (b + head, t + head)),
            )
            .chain(
                (1..=tail)
                    .rev()
                    .map(|at| (base.len() - at, text.len() - at)),
            )
            .chain([(base.len(), text.len())]);
        let (mut b, mut t) = (0, 0);
        for (kb, kt) in kept {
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
        Some(side)
    }
}

/// The lines `was` and `now` share, in order: first those with text, then the
/// blank ones between them, so that a blank line never costs a paragraph its
/// match. `None` when they are too long to compare.
fn same_lines(was: &[&str], now: &[&str]) -> Option<Vec<(usize, usize)>> {
    let with_text = |lines: &[&str]| -> Vec<usize> {
        (0..lines.len())
            .filter(|at| !is_blank(&lines[*at]))
            .collect()
    };
    let (was_at, now_at) = (with_text(was), with_text(now));
    if was_at.len().saturating_mul(now_at.len()) > crate::authorship::LCS_CELL_LIMIT {
        return None;
    }
    let was_text: Vec<&str> = was_at.iter().map(|at| was[*at]).collect();
    let now_text: Vec<&str> = now_at.iter().map(|at| now[*at]).collect();
    let mut out = Vec::new();
    let (mut b, mut t) = (0, 0);
    let text = crate::authorship::lcs_pairs(&was_text, &now_text)
        .into_iter()
        .map(|(b, t)| (was_at[b], now_at[t]))
        .chain([(was.len(), now.len())]);
    for (kb, kt) in text {
        let blanks = |lines: &[&str], from: usize, to: usize| -> Vec<usize> {
            (from..to).filter(|at| is_blank(&lines[*at])).collect()
        };
        out.extend(blanks(was, b, kb).into_iter().zip(blanks(now, t, kt)));
        if kb < was.len() {
            out.push((kb, kt));
        }
        (b, t) = (kb + 1, kt + 1);
    }
    Some(out)
}

/// The lines of `text`, a table, and with `whole_code` a code block, counting
/// as one line: half of one means nothing.
fn units(text: &str, whole_code: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut end) = (0, 0);
    let mut code = None;
    let mut in_table = false;
    for line in text.split('\n') {
        let row = code.is_none() && line.trim_start().starts_with('|');
        if end > 0 && code.is_none() && !(in_table && row) {
            out.push(&text[start..end - 1]);
            start = end;
        }
        in_table = row;
        if whole_code {
            code = in_code(code, line);
        }
        end += line.len() + 1;
    }
    out.push(&text[start..]);
    out
}

/// Every code block of `text` ends before the next one starts.
fn fences_close(text: &str) -> bool {
    let mut open = None;
    text.split('\n').all(|line| {
        let now = in_code(open, line);
        let starts_inside = match (open, in_code(None, line)) {
            (Some((mark, least)), Some((next, long))) => {
                now.is_some() && next == mark && long >= least
            }
            _ => false,
        };
        open = now;
        !starts_inside
    }) && open.is_none()
}

/// The code fence that is open after `line`, as its mark and how many of it,
/// given the one open before.
fn in_code(open: Option<(char, usize)>, line: &str) -> Option<(char, usize)> {
    let line = line.trim();
    let Some(mark) = line.chars().next().filter(|mark| matches!(mark, '`' | '~')) else {
        return open;
    };
    let long = line.chars().take_while(|c| *c == mark).count();
    let info = &line[long..];
    match open {
        Some((opened, least)) if mark == opened && long >= least && info.is_empty() => None,
        // Inline code is not a fence.
        None if long >= 3 && (mark == '~' || !info.contains('`')) => Some((mark, long)),
        _ => open,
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
    // An item added to the block above stays with it.
    if theirs.first().is_some_and(is_blank) {
        let run = ours.iter().take_while(|line| !is_blank(line)).count();
        if run > 0 {
            let (above, rest) = ours.split_at(run);
            let below = both_added(rest, theirs);
            let held = holds(theirs, above);
            return if held {
                below
            } else {
                [above, &below].concat()
            };
        }
    }
    let mut same = ours.iter().zip(theirs).take_while(|(a, b)| a == b).count();
    // The blank line before what is left belongs to it.
    if same > 0 && is_blank(&ours[same - 1]) {
        same -= 1;
    }
    joined(theirs, &new_blocks(&ours[same..], theirs))
}

/// The parts of `lines` between blank lines.
fn blocks<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    lines
        .split(is_blank)
        .filter(|block| !block.is_empty())
        .map(<[&str]>::to_vec)
        .collect()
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
            ("- a", "- a/- b", "- a//note", "- a/- b//note"),
            // A fence that is not closed yet, and inline code, hold nothing.
            (
                "A//B//C//D",
                "A//```/x//B//C//D",
                "A//B2//C//D",
                "A//```/x//B2//C//D",
            ),
            (
                "A//B//```js/x/```//C",
                "A//```//B//```js/x/```//C",
                "A//B2//```js/x/```//C",
                "A//```//B2//```js/x/```//C",
            ),
            (
                "A//B//```js/x/```//C",
                "A//B2//```js/x/```//C",
                "A//```//B//```js/x/```//C",
                "A//```//B2//```js/x/```//C",
            ),
            (
                "A//B//```/x/```//C",
                "A//```//B//```/x/```//C",
                "A//B2//```/x/```//C",
                "A//```//B2//```/x/```//C",
            ),
            (
                "A//```x``` y//B//C",
                "A//```x``` y//B1//C",
                "A//```x``` y//B//C2",
                "A//```x``` y//B1//C2",
            ),
            // One added and one deleted near by do not hide an edit.
            (
                "T//A//B//C",
                "T//A one//B//C",
                "T//new//A//C",
                "T//new//A one//C",
            ),
            // A code block or a table is one thing.
            (
                "|h|/|-|",
                "|h|/|-|/|1|",
                "|h|/|-|//note",
                "|h|/|-|/|1|//note",
            ),
            ("A//B//C", "A//```/x/```//C", "A//B2//C", "A//B2//C"),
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
    fn a_long_page_keeps_edits_far_from_a_deleted_paragraph() {
        let page = |skip: usize, edited: usize| {
            (0..1_100)
                .filter(|at| *at != skip)
                .map(|at| format!("para {at}{}", if at == edited { "!" } else { "" }))
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let base = page(usize::MAX, usize::MAX);
        let (deleted, edited) = (page(3, usize::MAX), page(usize::MAX, 500));
        assert_eq!(merge3_or_theirs(&base, &deleted, &edited), page(3, 500));
        assert_eq!(merge3_or_theirs(&base, &edited, &deleted), page(3, 500));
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
