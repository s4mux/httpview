//! Fuzzy ranking for the URL completion and the history browser.
//!
//! Wraps `nucleo-matcher`, the matcher Helix uses, rather than hand-rolling a
//! scorer: getting the bonuses right (word starts, consecutive runs, camel
//! case) is where a home-made one reads worse in practice.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// One candidate that matched, with the positions that matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// Index into the candidate list that was passed in.
    pub index: usize,
    pub score: u32,
    /// Character positions in the candidate that the pattern matched, so the
    /// UI can emphasise them.
    pub positions: Vec<u32>,
}

/// Ranks `candidates` against `pattern`, best first.
///
/// An empty pattern keeps the original order and matches everything, which is
/// what makes the history browser useful before you have typed anything.
pub fn rank(pattern: &str, candidates: &[String]) -> Vec<Match> {
    if pattern.trim().is_empty() {
        return candidates
            .iter()
            .enumerate()
            .map(|(index, _)| Match {
                index,
                score: 0,
                positions: Vec::new(),
            })
            .collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT);
    // Smart case: a lowercase pattern ignores case, an uppercase one does not.
    let parsed = Pattern::parse(pattern, CaseMatching::Smart, Normalization::Smart);

    let mut buffer = Vec::new();
    let mut positions = Vec::new();
    let mut matches: Vec<Match> = Vec::new();

    for (index, candidate) in candidates.iter().enumerate() {
        buffer.clear();
        let haystack = Utf32Str::new(candidate, &mut buffer);
        positions.clear();
        if let Some(score) = parsed.indices(haystack, &mut matcher, &mut positions) {
            positions.sort_unstable();
            positions.dedup();
            matches.push(Match {
                index,
                score,
                positions: positions.clone(),
            });
        }
    }

    // Best score first; ties keep the candidate order, which is newest-first
    // for history.
    matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.index.cmp(&b.index)));
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates() -> Vec<String> {
        vec![
            "GET https://api.example.com/v1/users".to_string(),
            "POST https://api.example.com/v1/users".to_string(),
            "GET https://api.example.com/v1/orders".to_string(),
            "GET http://localhost:8080/health".to_string(),
        ]
    }

    #[test]
    fn an_empty_pattern_keeps_everything_in_order() {
        let all = rank("", &candidates());
        assert_eq!(all.len(), 4);
        assert_eq!(
            all.iter().map(|m| m.index).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn a_pattern_narrows_to_the_matching_candidates() {
        let found = rank("orders", &candidates());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].index, 2);
    }

    #[test]
    fn matching_is_subsequence_based_not_substring_based() {
        // "lclhost" is not a substring of anything, but is a subsequence of
        // "localhost".
        let found = rank("lclhost", &candidates());
        assert_eq!(found.len(), 1, "expected the localhost entry");
        assert_eq!(found[0].index, 3);
    }

    #[test]
    fn positions_point_at_the_matched_characters() {
        let found = rank("health", &candidates());
        assert_eq!(found.len(), 1);
        let candidate = &candidates()[found[0].index];
        let matched: String = found[0]
            .positions
            .iter()
            .map(|&i| candidate.chars().nth(i as usize).unwrap())
            .collect();
        assert_eq!(matched, "health");
    }

    #[test]
    fn a_lowercase_pattern_ignores_case() {
        let found = rank("post", &candidates());
        assert!(found.iter().any(|m| m.index == 1));
    }

    #[test]
    fn nothing_matches_a_pattern_that_is_not_there() {
        assert!(rank("zzzzz", &candidates()).is_empty());
    }

    #[test]
    fn better_matches_come_first() {
        // Both user entries match; the GET one is listed first in the input,
        // so with equal scores it stays first, and an exact-prefix pattern
        // should favour the POST entry.
        let found = rank("POST", &candidates());
        assert_eq!(found[0].index, 1);
    }
}
