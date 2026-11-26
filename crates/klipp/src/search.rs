//! Matching for the search field.
//!
//! Every word of the query must match. A word matches as a substring
//! (better at a word start), or, with fuzzy search on, as letters in order
//! with gaps. Higher scores are better.

/// Lowercased query words.
pub fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(|w| w.to_lowercase()).collect()
}

/// Score of `hay` (already lowercased) for the query words, `None` if any word misses.
pub fn score(hay: &str, words: &[String], fuzzy: bool) -> Option<i32> {
    let mut total = 0;
    for w in words {
        total += word_score(hay, w, fuzzy)?;
    }
    Some(total)
}

fn word_score(hay: &str, w: &str, fuzzy: bool) -> Option<i32> {
    if let Some(i) = hay.find(w) {
        let at_start = i == 0 || !hay[..i].chars().next_back().is_some_and(char::is_alphanumeric);
        return Some(if i == 0 { 120 } else if at_start { 100 } else { 70 } + w.len() as i32);
    }
    if !fuzzy || w.chars().count() < 2 {
        return None;
    }
    // Letters in order; fewer gaps score higher.
    let mut chars = hay.chars();
    let mut gaps = 0;
    for q in w.chars() {
        let mut found = false;
        for h in chars.by_ref() {
            if h == q {
                found = true;
                break;
            }
            gaps += 1;
        }
        if !found {
            return None;
        }
    }
    Some((40 - gaps.min(40)) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching() {
        let w = words("hel wor");
        assert!(score("hello world", &w, false).is_some());
        assert!(score("hello there", &w, false).is_none());
        assert!(score("hello world", &words("hlwd"), true).is_some());
        assert!(score("hello world", &words("hlwd"), false).is_none());
        assert!(score("räksmörgås", &words("SMÖR"), false).is_some());
        let start = score("world peace", &words("wor"), false).unwrap();
        let mid = score("sword", &words("wor"), false).unwrap();
        assert!(start > mid);
    }
}
