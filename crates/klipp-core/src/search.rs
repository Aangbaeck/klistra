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

/// Drops fuzzy matches when something matched every word as typed: fuzzy
/// matching is for typos, not for padding a good result. `scored` holds
/// (score, item) from [`score`].
pub fn prefer_exact<T>(scored: &mut Vec<(i32, T)>, words: &[String]) {
    let exact = 70 * words.len() as i32;
    if scored.iter().any(|(s, _)| *s >= exact) {
        scored.retain(|(s, _)| *s >= exact);
    }
}

fn word_score(hay: &str, w: &str, fuzzy: bool) -> Option<i32> {
    if let Some(i) = hay.find(w) {
        let at_start = i == 0 || !hay[..i].chars().next_back().is_some_and(char::is_alphanumeric);
        return Some(if i == 0 { 120 } else if at_start { 100 } else { 70 } + w.len() as i32);
    }
    if !fuzzy || w.chars().count() < 2 {
        return None;
    }
    // Letters in order, starting at the start of a word and close together
    // (at most twice the length of the word typed); fewer gaps score
    // higher. Letters spread over a long text are not a match.
    let hay: Vec<char> = hay.chars().collect();
    let q: Vec<char> = w.chars().collect();
    let limit = q.len() * 2;
    let mut best: Option<usize> = None;
    for start in 0..hay.len() {
        if hay[start] != q[0] || (start > 0 && hay[start - 1].is_alphanumeric()) {
            continue;
        }
        let mut k = 1;
        let mut end = start;
        for (i, h) in hay.iter().enumerate().skip(start + 1).take(limit) {
            if k == q.len() {
                break;
            }
            if *h == q[k] {
                k += 1;
                end = i;
            }
        }
        if k == q.len() {
            let gaps = end + 1 - start - q.len();
            best = Some(best.map_or(gaps, |b| b.min(gaps)));
        }
    }
    if let Some(gaps) = best {
        return Some((40 - gaps.min(40) as i32) / 2);
    }
    // Or the first letters of words in a row: "hw" for "hello world".
    let initials: String = hay
        .iter()
        .enumerate()
        .filter(|(i, c)| c.is_alphanumeric() && (*i == 0 || !hay[i - 1].is_alphanumeric()))
        .map(|(_, c)| *c)
        .collect();
    initials.contains(w).then_some(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching() {
        let w = words("hel wor");
        assert!(score("hello world", &w, false).is_some());
        assert!(score("hello there", &w, false).is_none());
        assert!(score("hello world", &words("hw"), true).is_some());
        assert!(score("hello there world", &words("hwd"), true).is_none());
        assert!(score("hello world", &words("hlwd"), false).is_none());
        assert!(score("räksmörgås", &words("SMÖR"), false).is_some());
        let start = score("world peace", &words("wor"), false).unwrap();
        let mid = score("sword", &words("wor"), false).unwrap();
        assert!(start > mid);
        // Letters scattered over a long text do not match.
        assert!(score("bread loaf bröd limpa", &words("bear"), true).is_none());
        assert!(score("cucumber pickle gurka vegetable", &words("bear"), true).is_none());
        assert!(score("helo world", &words("hlo"), true).is_some());
        // Typos only when nothing matches as typed.
        let w = words("bear");
        let mut v: Vec<(i32, &str)> = ["bear face", "bread bread"].iter().filter_map(|h| score(h, &w, true).map(|s| (s, *h))).collect();
        assert_eq!(v.len(), 2);
        prefer_exact(&mut v, &w);
        assert_eq!(v, [(score("bear face", &w, true).unwrap(), "bear face")]);
        let w = words("ber");
        let mut v: Vec<(i32, &str)> = ["bear face"].iter().filter_map(|h| score(h, &w, true).map(|s| (s, *h))).collect();
        prefer_exact(&mut v, &w);
        assert_eq!(v.len(), 1);
    }
}
