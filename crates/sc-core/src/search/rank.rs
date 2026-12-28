//! How well a name fits a plain word typed: the whole name, its start, a word in it, anywhere, or its letters in order.

use std::ops::Range;

/// Better first: `Exact` < `Start` < … < `Similar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The name, or the name without its extension.
    Exact,
    Start,
    /// At a word's start: after a space, `-`, `_`, `.` or a lower to upper case step.
    WordStart,
    Inside,
    /// The letters in order with gaps, as `rprt` in report: found only by this.
    Similar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rank {
    pub fit: Fit,
    /// Fewer letters skipped between the matched ones first.
    pub gaps: usize,
    /// The name's matched bytes, to show them marked.
    pub matched: Vec<Range<usize>>,
}

impl Rank {
    /// Sorts the better first; a shorter name wins a tie.
    pub fn key(&self, name: &str) -> (Fit, usize, usize) {
        (self.fit, self.gaps, name.chars().count())
    }
}

/// `words`: lower case, none empty; the best of their fits.
pub fn rank(name: &str, words: &[String]) -> Option<Rank> {
    words.iter().filter_map(|word| rank_word(name, word)).min_by_key(|rank| (rank.fit, rank.gaps))
}

fn rank_word(name: &str, word: &str) -> Option<Rank> {
    let lower = name.to_lowercase();
    // Lower casing can change a name's length (İ): then only what keeps the bytes in step.
    let same_bytes = lower.len() == name.len();
    let whole = |range: Range<usize>| Rank { fit: Fit::Exact, gaps: 0, matched: vec![range] };
    let stem = lower.rsplit_once('.').map_or(lower.as_str(), |(stem, _)| stem);
    if lower == word || (!stem.is_empty() && stem == word) {
        return Some(whole(0..word.len()).with_bytes(same_bytes, name));
    }
    let mut best: Option<Rank> = None;
    for (at, _) in lower.match_indices(word) {
        let fit = match at {
            0 => Fit::Start,
            _ if word_start(&lower, name, at, same_bytes) => Fit::WordStart,
            _ => Fit::Inside,
        };
        if best.as_ref().is_none_or(|best| fit < best.fit) {
            best = Some(Rank { fit, gaps: 0, matched: vec![at..at + word.len()] });
        }
    }
    if let Some(best) = best {
        return Some(best.with_bytes(same_bytes, name));
    }
    similar(&lower, name, same_bytes, word).map(|rank| rank.with_bytes(same_bytes, name))
}

impl Rank {
    /// Marks only where the lower-cased name's bytes are the name's.
    fn with_bytes(mut self, same: bool, name: &str) -> Self {
        if !same {
            self.matched.clear();
        }
        self.matched.retain(|range| name.is_char_boundary(range.start) && name.is_char_boundary(range.end));
        self
    }
}

/// `at` starts a word of the name.
fn word_start(lower: &str, name: &str, at: usize, same_bytes: bool) -> bool {
    let before = lower[..at].chars().next_back();
    if before.is_some_and(|c| !c.is_alphanumeric()) {
        return true;
    }
    // camelCase: lower then upper in the name itself.
    same_bytes
        && name[..at].chars().next_back().is_some_and(char::is_lowercase)
        && name[at..].chars().next().is_some_and(char::is_uppercase)
}

/// Three letters or more, in order: the first at a word's start, the gaps between them at most twice the word.
fn similar(lower: &str, name: &str, same_bytes: bool, word: &str) -> Option<Rank> {
    if word.chars().count() < 3 {
        return None;
    }
    let first = word.chars().next()?;
    let starts = lower.char_indices().filter(|&(at, c)| c == first && (at == 0 || word_start(lower, name, at, same_bytes)));
    let mut best: Option<Rank> = None;
    for (start, _) in starts {
        let Some(rank) = letters_from(lower, word, start) else { continue };
        if best.as_ref().is_none_or(|best| rank.gaps < best.gaps) {
            best = Some(rank);
        }
    }
    best.filter(|rank| rank.gaps <= 2 * word.chars().count())
}

/// The word's letters in order from `start`, each as soon as it comes.
fn letters_from(lower: &str, word: &str, start: usize) -> Option<Rank> {
    let mut matched: Vec<Range<usize>> = Vec::new();
    let mut letters = word.chars().peekable();
    let mut gaps = 0;
    for (at, c) in lower[start..].char_indices().map(|(at, c)| (start + at, c)) {
        let Some(&want) = letters.peek() else { break };
        if c == want {
            letters.next();
            match matched.last_mut() {
                Some(last) if last.end == at => last.end = at + c.len_utf8(),
                _ => matched.push(at..at + c.len_utf8()),
            }
        } else if !matched.is_empty() {
            gaps += 1;
        }
    }
    letters.peek().is_none().then_some(Rank { fit: Fit::Similar, gaps, matched })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(name: &str, word: &str) -> Option<Fit> {
        rank(name, &[word.to_owned()]).map(|rank| rank.fit)
    }

    #[test]
    fn ranks_exact_start_word_inside_and_similar() {
        assert_eq!(fit("report.txt", "report"), Some(Fit::Exact));
        assert_eq!(fit("Report", "report"), Some(Fit::Exact));
        assert_eq!(fit("reports-2026.pdf", "report"), Some(Fit::Start));
        assert_eq!(fit("q3 report.pdf", "report"), Some(Fit::WordStart));
        assert_eq!(fit("yearlyReport.ods", "report"), Some(Fit::WordStart));
        assert_eq!(fit("misreported.txt", "report"), Some(Fit::Inside));
        assert_eq!(fit("report.txt", "rprt"), Some(Fit::Similar));
        assert_eq!(fit("my_report.txt", "rprt"), Some(Fit::Similar));
        assert_eq!(fit("yearlyReport.ods", "rprt"), Some(Fit::Similar));
        // Not at a word's start, too short, or too spread out.
        assert_eq!(fit("carport.txt", "rprt"), None);
        assert_eq!(fit("rope", "rp"), None);
        assert_eq!(fit("r_aaaaaaaaaaaaaaa_p_r_t", "rprt"), None);
    }

    #[test]
    fn marks_the_matched_letters() {
        let similar = rank("Report.txt", &["rprt".to_owned()]).unwrap();
        assert_eq!(similar.matched, vec![0..1, 2..3, 4..6]);
        let inside = rank("q3 report.pdf", &["port".to_owned()]).unwrap();
        assert_eq!(inside.matched, vec![5..9]);
        // A name whose lower case is longer: found, nothing marked.
        assert!(rank("İstanbul", &["stanbul".to_owned()]).is_some_and(|rank| rank.matched.is_empty()));
    }

    #[test]
    fn sorts_better_fits_first() {
        let words = ["report".to_owned()];
        let mut names = vec!["misreported.txt", "q3 report.pdf", "report.txt", "reports-2026.pdf"];
        names.sort_by_key(|name| rank(name, &words).unwrap().key(name));
        assert_eq!(names, ["report.txt", "reports-2026.pdf", "q3 report.pdf", "misreported.txt"]);
    }
}
