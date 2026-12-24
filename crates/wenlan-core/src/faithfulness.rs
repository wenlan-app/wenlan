// SPDX-License-Identifier: Apache-2.0
//! Page faithfulness scoring logic (shared between eval bench and prod verifier).

const STOPWORDS: &[&str] = &[
    "with", "from", "that", "this", "these", "those", "have", "been", "will", "would", "could",
    "should", "their", "there", "where", "when", "what", "which", "while", "about", "after",
    "before", "between", "into", "over", "under", "very", "more", "most", "some", "such", "than",
    "then", "they", "them", "your", "yours",
];

/// Byte spans of `body`'s sentences, in order. Splits on terminal punctuation
/// followed by whitespace; the final span may have no trailing whitespace.
///
/// This is the ONE definition of the sentence boundary — a `drift_guard` tooth
/// fails the build on a second copy, because the boundary decides where one
/// claim ends and the next begins, and M5 claim identity is content-addressed
/// over that text.
///
/// Empty spans are **retained**. A caller that maps recorded byte offsets onto
/// span indices (`citations::process_citation_output`, attributing citation
/// markers to sentences) needs indices aligned with the raw scan.
/// `split_sentences` drops them at its own layer instead.
pub fn sentence_spans(body: &str) -> Vec<(usize, usize)> {
    static SENTENCE_END: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?m)[.!?]+\s+").expect("static regex"));
    let mut spans = Vec::new();
    let mut prev = 0;
    for m in SENTENCE_END.find_iter(body) {
        spans.push((prev, m.start()));
        prev = m.end();
    }
    spans.push((prev, body.len()));
    spans
}

/// Sentence starts after `。！？` (and any closing quotes or brackets right
/// after them) that the ASCII boundary does not see.
///
/// Kept apart from [`sentence_spans`] because stored claim identity is
/// addressed by that boundary: adding these to it would cut every saved
/// Chinese claim differently under the same extractor version.
pub(crate) fn cjk_sentence_starts(bare: &str) -> Vec<usize> {
    const ENDS: &[char] = &['。', '！', '？'];
    const CLOSERS: &[char] = &['」', '』', '”', '’', '）', ')', '】', '"', '\''];
    let mut starts = Vec::new();
    let mut chars = bare.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if !ENDS.contains(&ch) {
            continue;
        }
        while let Some(&(_, next)) = chars.peek() {
            if ENDS.contains(&next) || CLOSERS.contains(&next) || next.is_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        if let Some(&(start, _)) = chars.peek() {
            starts.push(start);
        }
    }
    starts
}

/// Split a page body into sentences, dropping blank ones. Boundaries come from
/// [`sentence_spans`]; this is the offset-free view for scoring callers.
pub fn split_sentences(body: &str) -> Vec<&str> {
    sentence_spans(body)
        .into_iter()
        .map(|(start, end)| &body[start..end])
        .filter(|s| !s.trim().is_empty())
        .collect()
}

/// Extract content-bearing tokens from a sentence: lowercase, length >= 4,
/// excluding stopwords. Used for faithfulness overlap scoring.
///
/// Chinese, Japanese and Korean put no spaces between words, so a whole
/// clause would otherwise come out as one "word" that never matches its
/// source. A CJK run is split into overlapping two-character pieces instead;
/// [`token_found`] matches those pieces anywhere in the source.
pub fn content_tokens(sentence: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for word in sentence.split(|c: char| !c.is_alphanumeric()) {
        if !word.chars().any(splits_into_pieces) {
            let lowered = word.to_ascii_lowercase();
            if lowered.len() >= 4 && !STOPWORDS.contains(&lowered.as_str()) {
                tokens.push(lowered);
            }
            continue;
        }
        let mut latin = String::new();
        let mut cjk: Vec<char> = Vec::new();
        for c in word.chars().chain(std::iter::once(' ')) {
            if splits_into_pieces(c) {
                push_latin(&mut tokens, &mut latin);
                cjk.push(c);
            } else {
                push_cjk(&mut tokens, &mut cjk);
                if c != ' ' {
                    latin.push(c);
                }
            }
        }
        push_latin(&mut tokens, &mut latin);
    }
    tokens
}

fn push_latin(tokens: &mut Vec<String>, latin: &mut String) {
    let lowered = latin.to_ascii_lowercase();
    if lowered.len() >= 4 && !STOPWORDS.contains(&lowered.as_str()) {
        tokens.push(lowered);
    }
    latin.clear();
}

/// Two-character pieces of a Chinese or Japanese run. A piece made only of
/// hiragana is dropped: Japanese grammar (して, ます, てい) sits in almost
/// every sentence and would let an unrelated sentence reach the overlap floor.
/// A run that is nothing but hiragana keeps all its pieces, so an all-hiragana
/// claim still has to match something rather than passing with no tokens.
fn push_cjk(tokens: &mut Vec<String>, run: &mut Vec<char>) {
    let pieces = run
        .windows(2)
        .map(|pair| pair.iter().collect::<String>())
        .collect::<Vec<_>>();
    let meaningful = pieces
        .iter()
        .filter(|piece| !piece.chars().all(is_hiragana))
        .cloned()
        .collect::<Vec<_>>();
    tokens.extend(if meaningful.is_empty() {
        pieces
    } else {
        meaningful
    });
    run.clear();
}

fn is_hiragana(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x309F)
}

/// Han characters and Japanese kana: scripts written without spaces between
/// words, so they are compared in two-character pieces. Korean puts spaces
/// between words and keeps the whole-word comparison.
/// Whether a [`content_tokens`] token is a two-character CJK piece, matched
/// anywhere rather than as a whole word.
pub(crate) fn is_cjk_piece(token: &str) -> bool {
    token.chars().any(splits_into_pieces)
}

fn splits_into_pieces(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// A Latin token as a whole word, where a CJK character next to it also ends
/// the word ("用Wenlan發布" holds "wenlan"). Only used when the source has CJK
/// text; pure Latin sources keep the regex `\b` match exactly as before.
fn latin_word_beside_cjk(token: &str, lowered_source: &str) -> bool {
    let edge = |c: Option<char>| match c {
        None => true,
        Some(c) => splits_into_pieces(c) || !(c.is_alphanumeric() || c == '_'),
    };
    lowered_source.match_indices(token).any(|(start, found)| {
        edge(lowered_source[..start].chars().next_back())
            && edge(lowered_source[start + found.len()..].chars().next())
    })
}

/// Whether one [`content_tokens`] token occurs in `lowered_source` (already
/// ASCII-lowercased): a whole word for Latin tokens, anywhere for CJK pieces,
/// since CJK text has no word boundaries to match against.
pub fn token_found(token: &str, lowered_source: &str) -> bool {
    if token.chars().any(splits_into_pieces) {
        return lowered_source.contains(token);
    }
    if lowered_source.chars().any(splits_into_pieces) {
        return latin_word_beside_cjk(token, lowered_source);
    }
    let pattern = format!(r"\b{}\b", regex::escape(token));
    regex::Regex::new(&pattern)
        .map(|re| re.is_match(lowered_source))
        .unwrap_or_else(|_| lowered_source.contains(token))
}

/// Fraction (0..=1) of the sentence's content tokens appearing as whole-word
/// matches in the source text. Zero content tokens => 1.0 (vacuously faithful).
pub fn overlap_fraction(sentence: &str, source: &str) -> f64 {
    let toks = content_tokens(sentence);
    if toks.is_empty() {
        return 1.0;
    }
    let lo_source = source.to_ascii_lowercase();
    let hits = toks.iter().filter(|t| token_found(t, &lo_source)).count();
    hits as f64 / toks.len() as f64
}

/// True if at least 50% of the sentence's content tokens appear in the source.
pub fn score_sentence_faithful(sentence: &str, source: &str) -> bool {
    overlap_fraction(sentence, source) >= 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_claim_matches_its_chinese_source() {
        let source = "我們決定把發布影片放在 README 最上面，因為新用戶第一眼要看到規則同步。";
        let claim = "發布影片放在 README 最上面，讓新用戶第一眼看到規則同步。";
        assert!(
            overlap_fraction(claim, source) >= 0.5,
            "{}",
            overlap_fraction(claim, source)
        );
        let unrelated = "週末去爬山，天氣很好，山上很涼。";
        assert!(overlap_fraction(claim, unrelated) < 0.5);
    }

    #[test]
    fn mixed_chinese_and_latin_tokens_split_cleanly() {
        let tokens = content_tokens("Wenlan發布影片");
        assert!(tokens.contains(&"wenlan".to_string()), "{tokens:?}");
        assert!(tokens.contains(&"發布".to_string()), "{tokens:?}");
        assert!(tokens.contains(&"影片".to_string()), "{tokens:?}");
        // Latin tokens still need a whole-word match.
        assert!(!token_found("wenlan", "wenlanx"));
        assert!(token_found("wenlan", "the wenlan app"));
        // A CJK character next to a Latin word ends the word.
        assert!(token_found("wenlan", "用wenlan發布"));
        assert!(!token_found("wenlan", "用wenlanx發布"));
    }

    #[test]
    fn japanese_grammar_pieces_do_not_carry_an_unrelated_sentence() {
        let claim = "東京で会議をしています";
        let unrelated = "大阪で食事をしています";
        assert!(
            overlap_fraction(claim, unrelated) < 0.5,
            "{}",
            overlap_fraction(claim, unrelated)
        );
        assert!(overlap_fraction(unrelated, claim) < 0.5);
        let related = "昨日、東京で大事な会議をしていました";
        assert!(
            overlap_fraction(claim, related) >= 0.5,
            "{}",
            overlap_fraction(claim, related)
        );
    }

    #[test]
    fn split_sentences_basic_punctuation() {
        let s = split_sentences("First sentence. Second sentence! Third question? Final.");
        assert_eq!(s.len(), 4);
    }

    #[test]
    fn sentence_spans_cover_the_body_and_match_split_sentences() {
        let body = "First sentence. Second sentence! Third question? Final.";
        let spans = sentence_spans(body);
        assert_eq!(spans.first().expect("nonempty").0, 0);
        assert_eq!(spans.last().expect("nonempty").1, body.len());
        let via_spans: Vec<&str> = spans
            .iter()
            .map(|&(s, e)| &body[s..e])
            .filter(|s| !s.trim().is_empty())
            .collect();
        assert_eq!(via_spans, split_sentences(body));
    }

    #[test]
    fn sentence_spans_retains_the_empty_spans_split_sentences_drops() {
        // Two adjacent delimiter matches leave an empty span between them.
        // `citations::process_citation_output` attributes each citation marker
        // by resolving its byte offset to a span INDEX, so dropping the empty
        // one here would shift every later sentence's attribution by one.
        let body = "A. . B";
        let spans = sentence_spans(body);
        assert_eq!(spans, vec![(0, 1), (3, 3), (5, 6)]);
        assert_eq!(split_sentences(body), vec!["A", "B"]);
    }

    #[test]
    fn content_tokens_strips_stopwords_and_short() {
        let toks = content_tokens("This is a Rust programming language with memory safety.");
        assert!(toks.contains(&"rust".to_string()));
        assert!(!toks.contains(&"this".to_string()));
    }

    #[test]
    fn overlap_fraction_exact_and_boundary() {
        assert_eq!(overlap_fraction("word", ""), 0.0);
        assert_eq!(overlap_fraction(".", "anything"), 1.0); // vacuous
                                                            // 2 of 5 content tokens present => 0.4 => below the 0.5 floor
        let sent = "Rust provides memory safety guarantees.";
        let src = "rust ... memory ..."; // hits: rust, memory; misses: provides, safety, guarantees
        let f = overlap_fraction(sent, src);
        assert!(f > 0.0 && f < 0.5);
        assert!(!score_sentence_faithful(sent, src));
    }

    #[test]
    fn score_sentence_faithful_majority_overlap() {
        let sentence = "Rust provides memory safety guarantees.";
        let all = "Rust provides memory safety guarantees";
        assert!(score_sentence_faithful(sentence, all));
        assert!(!score_sentence_faithful(sentence, "Rust is great"));
    }
}
