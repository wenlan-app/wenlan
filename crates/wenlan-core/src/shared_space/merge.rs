//! Two people's edits of one page, made at the same time from the same
//! version, put together line by line (a three-way merge). Where both
//! changed the same lines differently there is no merge, and the page keeps
//! both as two pages.

use std::collections::HashMap;

/// `ours` and `theirs`, both edits of `base`, as one text: each changed
/// region is taken from the side that changed it. `None` when both changed
/// the same region differently.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Option<String> {
    merge3_by(base, ours, theirs, region)
}

/// Joins edits, keeping `theirs` where both changed the same lines.
pub fn merge3_winner(base: &str, ours: &str, theirs: &str) -> String {
    merge3_by(base, ours, theirs, |base, ours, theirs| {
        region(base, ours, theirs).or_else(|| Some(theirs.to_vec()))
    })
    .expect("every region can be joined")
}

/// [`merge3`] for a list of rules, where two edits that each only added lines
/// in one place are both kept. `None` also where putting one after the other
/// could change what a line belongs to (a heading or a sub-item).
pub fn merge3_rules(base: &str, ours: &str, theirs: &str) -> Option<String> {
    merge3_by(base, ours, theirs, |base, ours, theirs| {
        region(base, ours, theirs).or_else(|| both_new_rules(base, ours, theirs))
    })
}

fn both_new_rules<'a>(
    base: &[&'a str],
    ours: &[&'a str],
    theirs: &[&'a str],
) -> Option<Vec<&'a str>> {
    let indented = |lines: &[&str]| {
        let first = lines.iter().find(|line| !line.trim().is_empty());
        first.is_some_and(|line| line.starts_with([' ', '\t']))
    };
    // A heading, or a line like "When coding:", that what follows belongs to.
    let opens = |lines: &[&str]| {
        lines.iter().any(|line| {
            line.trim_start().starts_with('#') || line.trim_end().ends_with([':', '：'])
        })
    };
    if !base.is_empty() || indented(ours) || indented(theirs) {
        return None;
    }
    // `theirs` was sent on top of a text that already held `ours`.
    if theirs.starts_with(ours) {
        return Some(theirs.to_vec());
    }
    if theirs
        .iter()
        .any(|line| !line.trim().is_empty() && ours.contains(line))
    {
        return None;
    }
    // Lines under a new heading come last, so nothing else lands under it.
    match (opens(ours), opens(theirs)) {
        (false, _) => Some([ours, theirs].concat()),
        (true, false) => Some([theirs, ours].concat()),
        (true, true) => None,
    }
}

pub(super) fn merge3_pair<F>(
    base: &str,
    ours: &str,
    theirs: &str,
    mut choose: F,
) -> Option<(String, String)>
where
    F: for<'a> FnMut(&[&'a str], &[&'a str], &[&'a str]) -> Option<(Vec<&'a str>, Vec<&'a str>)>,
{
    let base: Vec<&str> = base.split('\n').collect();
    let ours: Vec<&str> = ours.split('\n').collect();
    let theirs: Vec<&str> = theirs.split('\n').collect();
    let in_ours: HashMap<usize, usize> = crate::authorship::lcs_pairs(&base, &ours)
        .into_iter()
        .collect();
    let in_theirs: HashMap<usize, usize> = crate::authorship::lcs_pairs(&base, &theirs)
        .into_iter()
        .collect();
    let (mut joined, mut suggested) = (Vec::new(), Vec::new());
    let (mut b, mut o, mut t) = (0, 0, 0);
    loop {
        let stable = (b..base.len()).find_map(|k| {
            let (ko, kt) = (*in_ours.get(&k)?, *in_theirs.get(&k)?);
            (ko >= o && kt >= t).then_some((k, ko, kt))
        });
        let (bk, ok, tk) = stable.unwrap_or((base.len(), ours.len(), theirs.len()));
        let (a, b1) = choose(&base[b..bk], &ours[o..ok], &theirs[t..tk])?;
        joined.extend(a);
        suggested.extend(b1);
        let Some((k, ko, kt)) = stable else { break };
        joined.push(base[k]);
        suggested.push(base[k]);
        (b, o, t) = (k + 1, ko + 1, kt + 1);
    }
    Some((joined.join("\n"), suggested.join("\n")))
}

fn merge3_by<F>(base: &str, ours: &str, theirs: &str, mut choose: F) -> Option<String>
where
    F: for<'a> FnMut(&[&'a str], &[&'a str], &[&'a str]) -> Option<Vec<&'a str>>,
{
    if ours == theirs || theirs == base {
        return Some(ours.to_string());
    }
    if ours == base {
        return Some(theirs.to_string());
    }
    merge3_pair(base, ours, theirs, |base, ours, theirs| {
        let lines = choose(base, ours, theirs)?;
        Some((lines.clone(), lines))
    })
    .map(|(joined, _)| joined)
}

/// One region between lines both sides kept.
pub(super) fn region<'a>(
    base: &[&'a str],
    ours: &[&'a str],
    theirs: &[&'a str],
) -> Option<Vec<&'a str>> {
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

/// `text` was typed on `a` sooner than on `b`: what differs from `a` is the
/// shorter stretch, or no more lines. Where a line of `a` became another line
/// altogether, as when two editors each added one, it takes fewer lines.
pub(crate) fn is_nearer(text: &str, a: &str, b: &str) -> bool {
    let stretch = |other: &str| text.len() + other.len() - 2 * in_common(text, other);
    let changed = |other: &str| {
        let other = units(other, false);
        let side = Side::of(&other, units(text, false))?;
        let mut lines = side.added.iter().map(Vec::len).sum::<usize>();
        let mut typed_on = true;
        for (was, now) in other.iter().zip(&side.lines) {
            match now {
                Some(now) if now == was => {}
                Some(now) => {
                    lines += 2;
                    let (was, now) = (without_marker(was), without_marker(now));
                    typed_on &= 2 * in_common(was, now) >= was.len().min(now.len());
                }
                None => lines += 1,
            }
        }
        Some((lines, typed_on))
    };
    let Some((lines, typed_on)) = changed(a) else {
        return false;
    };
    let other = changed(b).map_or(usize::MAX, |(lines, _)| lines);
    lines < other || typed_on && (lines == other || stretch(a) < stretch(b))
}

/// `line` without its indent and its list, number or checkbox marks.
fn without_marker(line: &str) -> &str {
    let line = line.trim_start();
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let line = match rest.strip_prefix(['.', ')']) {
        Some(item) if rest.len() < line.len() && item.starts_with([' ', '\t']) => item,
        _ => line,
    };
    line.trim_start_matches([' ', '\t', '-', '*', '+', '[', ']', 'x', 'X'])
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
        let paired = pairs(base, &text)?;
        let (mut b, mut t) = (0, 0);
        for (kb, kt) in paired.into_iter().chain([(base.len(), text.len())]) {
            side.added[b].extend(&text[t..kt]);
            if kb < base.len() {
                side.lines[kb] = Some(text[kt]);
            }
            (b, t) = (kb + 1, kt + 1);
        }
        Some(side)
    }
}

/// Which line of `was` each line of `now` is, in order: first the lines with
/// text that both have, then between those the ones most alike. `None` when
/// they are too long to compare.
fn pairs(was: &[&str], now: &[&str]) -> Option<Vec<(usize, usize)>> {
    let with_text = |lines: &[&str]| -> Vec<usize> {
        (0..lines.len())
            .filter(|at| !is_blank(&lines[*at]))
            .collect()
    };
    let (was_at, now_at) = (with_text(was), with_text(now));
    let same = |(b, t): &(&usize, &usize)| was[**b] == now[**t];
    let head = was_at.iter().zip(&now_at).take_while(same).count();
    let (was_mid, now_mid) = (&was_at[head..], &now_at[head..]);
    let ends = was_mid.iter().rev().zip(now_mid.iter().rev());
    let tail = ends.take_while(same).count();
    let was_mid = &was_mid[..was_mid.len() - tail];
    let now_mid = &now_mid[..now_mid.len() - tail];
    if was_mid.len().saturating_mul(now_mid.len()) > crate::authorship::LCS_CELL_LIMIT {
        return None;
    }
    let was_text: Vec<&str> = was_mid.iter().map(|at| was[*at]).collect();
    let now_text: Vec<&str> = now_mid.iter().map(|at| now[*at]).collect();
    let mut out = Vec::new();
    let (mut b, mut t) = (0, 0);
    let text = (0..head)
        .map(|at| (was_at[at], now_at[at]))
        .chain(
            crate::authorship::lcs_pairs(&was_text, &now_text)
                .into_iter()
                .map(|(b, t)| (was_mid[b], now_mid[t])),
        )
        .chain(
            (1..=tail)
                .rev()
                .map(|at| (was_at[was_at.len() - at], now_at[now_at.len() - at])),
        )
        .chain([(was.len(), now.len())]);
    for (kb, kt) in text {
        let between = most_alike(&was[b..kb], &now[t..kt]);
        out.extend(between.into_iter().map(|(at, to)| (b + at, t + to)));
        if kb < was.len() {
            out.push((kb, kt));
        }
        (b, t) = (kb + 1, kt + 1);
    }
    Some(out)
}

/// Pairs the lines of `was` and `now`, in order, so that the pairs are as much
/// alike as can be. A blank line only pairs with a blank one.
fn most_alike(was: &[&str], now: &[&str]) -> Vec<(usize, usize)> {
    let score = |b: usize, t: usize| match (is_blank(&was[b]), is_blank(&now[t])) {
        (true, true) => 10,
        (false, false) => {
            20 + 160 * in_common(was[b], now[t]) / (was[b].len() + now[t].len()).max(1)
        }
        _ => 0,
    };
    let (n, m) = (was.len(), now.len());
    // A very long rewrite is not worth the search.
    if n.saturating_mul(m) > 1_000_000 {
        return (0..n.min(m))
            .filter(|at| score(*at, *at) > 0)
            .map(|at| (at, at))
            .collect();
    }
    let mut best = vec![0; (n + 1) * (m + 1)];
    let cell = |b: usize, t: usize| b * (m + 1) + t;
    for b in (0..n).rev() {
        for t in (0..m).rev() {
            let paired = score(b, t) + best[cell(b + 1, t + 1)];
            best[cell(b, t)] = paired.max(best[cell(b + 1, t)]).max(best[cell(b, t + 1)]);
        }
    }
    let mut out = Vec::new();
    let (mut b, mut t) = (0, 0);
    while b < n && t < m {
        let here = score(b, t);
        if here > 0 && best[cell(b, t)] == here + best[cell(b + 1, t + 1)] {
            out.push((b, t));
            (b, t) = (b + 1, t + 1);
        } else if best[cell(b, t)] == best[cell(b, t + 1)] {
            t += 1;
        } else {
            b += 1;
        }
    }
    out
}

/// How many bytes `a` and `b` start and end with in common.
fn in_common(a: &str, b: &str) -> usize {
    let same = |(a, b): &(u8, u8)| a == b;
    let start = a.bytes().zip(b.bytes()).take_while(same).count();
    let (a, b) = (&a.as_bytes()[start..], &b.as_bytes()[start..]);
    let ends = a.iter().rev().zip(b.iter().rev());
    start + ends.take_while(|(a, b)| a == b).count()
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
    use super::{is_nearer, merge3, merge3_or_theirs, merge3_rules};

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
    fn rules_both_added_in_one_place_are_both_kept() {
        let base = "# R\n- a\n";
        for (ours, theirs, merged) in [
            // Two tools each added a rule at the end.
            (
                "# R\n- a\n- b\n",
                "# R\n- a\n- c\n",
                Some("# R\n- a\n- b\n- c\n"),
            ),
            // Sent on top of a text that already held `ours`.
            (
                "# R\n- a\n- b\n",
                "# R\n- a\n- b\n- c\n",
                Some("# R\n- a\n- b\n- c\n"),
            ),
            // Nothing lands under a heading it was not written for.
            (
                "# R\n- a\n## X\n- b\n",
                "# R\n- a\n- c\n",
                Some("# R\n- a\n- c\n## X\n- b\n"),
            ),
            ("# R\n- a\n## X\n- b\n", "# R\n- a\n## Y\n- c\n", None),
            ("# R\n- a\n  - b\n", "# R\n- a\n- c\n", None),
            (
                "# R\n- a\nWhen coding:\n- b\n",
                "# R\n- a\n- c\n",
                Some("# R\n- a\n- c\nWhen coding:\n- b\n"),
            ),
            // A line both hold may belong to two places: neither copy is dropped.
            ("# R\n- a\n- b\n", "# R\n- a\n## Y\n- b\n", None),
            ("# R\n- a\n- b\n  - eg\n", "# R\n- a\n- c\n  - eg\n", None),
            // The same rule changed two ways, or changed and taken out.
            ("# R\n- a1\n", "# R\n- a2\n", None),
            ("# R\n- a1\n", "# R\n", None),
        ] {
            assert_eq!(
                merge3_rules(base, ours, theirs).as_deref(),
                merged,
                "{ours:?} {theirs:?}"
            );
        }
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
            // A paragraph rewritten below a new one is still the same one.
            (
                "Intro.//Plan.//End",
                "New.//Intro. mine//Plan. mine//End",
                "Intro.//Plan. theirs//End",
                "New.//Intro. mine//Plan. theirs//End",
            ),
            // Typing on, after what both have was already taken in.
            (
                "A//B//C",
                "A me//x//B//C two",
                "A me, more//x//B//C",
                "A me, more//x//B//C two",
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
    fn a_save_goes_on_from_the_one_it_was_typed_on() {
        for (text, a, b, nearer) in [
            ("a/- buy milk", "a/- buy mlik", "a", true),
            ("a/- [x] c", "a/- [ ] c", "a", true),
            ("a//b more", "a//b", "a", true),
            ("a/- 09:45", "a/- 09:30", "a", true),
            // Added by another editor, which never had the line in `a`.
            ("a/- [ ] call mom", "a/- [ ] milk", "a", false),
            ("a/\t- [ ] eggs", "a/\t- [ ] milk", "a", false),
            ("a/10. eggs", "a/10. milk", "a", false),
            ("a//World", "a//Hello", "a", false),
        ] {
            let [text, a, b] = [text, a, b].map(|text| text.replace('/', "\n"));
            assert_eq!(is_nearer(&text, &a, &b), nearer, "{text}");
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
