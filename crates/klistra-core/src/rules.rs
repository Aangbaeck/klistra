//! User rules: a named regex with a replacement, shown as a paste format.
//!
//! The `regex` crate runs in linear time, so a pattern cannot backtrack
//! forever, but a huge input or a huge compiled pattern can still be slow.
//! Each run therefore has a compile size limit and a time limit; a run that
//! exceeds the time limit is abandoned and reported as an error.

use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub name: String,
    pub pattern: String,
    /// Replacement text. `$1`, `${name}` and `$0` refer to capture groups.
    pub replacement: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Rule {
    pub fn id(&self) -> String {
        format!("rule:{}", self.name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RuleError {
    Invalid(String),
    Timeout,
    NoMatch,
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuleError::Invalid(e) => write!(f, "invalid pattern: {e}"),
            RuleError::Timeout => f.write_str("took too long"),
            RuleError::NoMatch => f.write_str("no match"),
        }
    }
}

pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(250);

/// Applies the rule to `text`, replacing every match.
pub fn apply(rule: &Rule, text: &str, timeout: Duration) -> Result<String, RuleError> {
    let re = RegexBuilder::new(&rule.pattern)
        .size_limit(4 << 20)
        .dfa_size_limit(8 << 20)
        .multi_line(true)
        .build()
        .map_err(|e| RuleError::Invalid(e.to_string()))?;
    if text.len() <= 1 << 20 && !re.is_match(text) {
        return Err(RuleError::NoMatch);
    }
    let (tx, rx) = mpsc::channel();
    let text = text.to_string();
    let replacement = rule.replacement.clone();
    std::thread::Builder::new()
        .name("klistra-rule".into())
        .spawn(move || {
            let out = re.replace_all(&text, replacement.as_str()).into_owned();
            let _ = tx.send(out);
        })
        .map_err(|e| RuleError::Invalid(e.to_string()))?;
    rx.recv_timeout(timeout).map_err(|_| RuleError::Timeout)
}

/// Checks a pattern without running it, for the settings editor.
pub fn validate(pattern: &str) -> Result<(), String> {
    RegexBuilder::new(pattern).size_limit(4 << 20).build().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(p: &str, r: &str) -> Rule {
        Rule { name: "t".into(), pattern: p.into(), replacement: r.into(), enabled: true }
    }

    #[test]
    fn capture_groups() {
        let r = rule(r"(\d{4})-(\d{2})-(\d{2})", "$3/$2/$1");
        assert_eq!(apply(&r, "2026-11-26 och 2026-12-24", DEFAULT_TIMEOUT).unwrap(), "26/11/2026 och 24/12/2026");
        let r = rule(r"(?P<user>\w+)@(?P<host>[\w.]+)", "${host}:${user}");
        assert_eq!(apply(&r, "bjorn@example.se", DEFAULT_TIMEOUT).unwrap(), "example.se:bjorn");
    }

    #[test]
    fn tracking_parameters() {
        let r = rule(r"[?&](utm_[a-z]+|fbclid|gclid)=[^&#\s]*", "");
        assert_eq!(apply(&r, "https://x.se/a?utm_source=nl", DEFAULT_TIMEOUT).unwrap(), "https://x.se/a");
    }

    #[test]
    fn errors() {
        assert!(matches!(apply(&rule("(", ""), "x", DEFAULT_TIMEOUT), Err(RuleError::Invalid(_))));
        assert_eq!(apply(&rule("zzz", ""), "abc", DEFAULT_TIMEOUT), Err(RuleError::NoMatch));
        // A pattern whose compiled form is too large is refused instead of hanging.
        assert!(matches!(apply(&rule(r"\w{1000}{1000}", ""), "abc", DEFAULT_TIMEOUT), Err(RuleError::Invalid(_))));
    }

    #[test]
    fn large_multibyte_text() {
        // A character across the 1 MiB mark must not panic.
        let text = format!("{}åäö", "a".repeat((1 << 20) - 1));
        assert!(apply(&rule("ö", "o"), &text, std::time::Duration::from_secs(5)).unwrap().ends_with("åäo"));
    }
}
