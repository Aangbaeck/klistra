//! Text templates with variables.
//!
//! Variables, written in braces:
//! - `{date}` today as `2026-11-26`, `{time}` as `16:05`, `{datetime}` both,
//! - `{date:%A %e %B}` any strftime format,
//! - `{weekday}`, `{week}` ISO week number,
//! - `{clipboard}` the newest text in the history,
//! - `{cursor}` where the caret ends up after pasting.
//!
//! `{{` and `}}` give literal braces. Unknown variables are left as written.

use chrono::format::{Item, StrftimeItems};
use chrono::{Datelike, Local};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Template {
    pub name: String,
    pub body: String,
    /// Typed after `/` in the search field to find this template quickly.
    #[serde(default)]
    pub keyword: String,
}

pub fn defaults() -> Vec<Template> {
    vec![
        Template { name: "Today's date".into(), body: "{date}".into(), keyword: "date".into() },
        Template { name: "Timestamp".into(), body: "{datetime}".into(), keyword: "ts".into() },
        Template {
            name: "Email reply".into(),
            body: "Hi,\n\n{cursor}\n\nBest regards\n".into(),
            keyword: "reply".into(),
        },
        Template { name: "Markdown link from clipboard".into(), body: "[{cursor}]({clipboard})".into(), keyword: "link".into() },
    ]
}

/// The expanded text and how many characters from its end the caret should
/// move back to reach `{cursor}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Expanded {
    pub text: String,
    pub cursor_back: usize,
}

pub fn expand(body: &str, clipboard: &str) -> Expanded {
    expand_at(body, clipboard, Local::now())
}

pub fn expand_at<Tz: chrono::TimeZone>(body: &str, clipboard: &str, now: chrono::DateTime<Tz>) -> Expanded
where
    Tz::Offset: std::fmt::Display,
{
    let mut out = String::with_capacity(body.len());
    let mut cursor: Option<usize> = None;
    let mut rest = body;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push(tail.as_bytes()[0] as char);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('}') {
            out.push('}');
            rest = &tail[1..];
            continue;
        }
        let Some(end) = tail.find('}') else {
            out.push_str(tail);
            rest = "";
            break;
        };
        let var = &tail[1..end];
        let (name, arg) = match var.split_once(':') {
            Some((n, a)) => (n.trim(), Some(a)),
            None => (var.trim(), None),
        };
        // A malformed format (`{date:%Q}`) is left as written instead of panicking.
        let fmt = |default: &str| {
            let f = arg.unwrap_or(default);
            if StrftimeItems::new(f).any(|i| matches!(i, Item::Error)) { None } else { Some(now.format(f).to_string()) }
        };
        match name {
            "date" | "time" | "datetime" => {
                let default = match name {
                    "date" => "%Y-%m-%d",
                    "time" => "%H:%M",
                    _ => "%Y-%m-%d %H:%M",
                };
                match fmt(default) {
                    Some(s) => out.push_str(&s),
                    None => out.push_str(&tail[..=end]),
                }
            }
            "weekday" => out.push_str(&now.format("%A").to_string()),
            "week" => out.push_str(&now.iso_week().week().to_string()),
            "year" => out.push_str(&now.year().to_string()),
            "clipboard" | "clip" => out.push_str(clipboard),
            "cursor" if cursor.is_none() => cursor = Some(out.chars().count()),
            "cursor" => {}
            _ => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    let total = out.chars().count();
    Expanded { cursor_back: cursor.map_or(0, |c| total - c), text: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn at(body: &str) -> Expanded {
        expand_at(body, "https://klistra.se", Utc.with_ymd_and_hms(2026, 11, 26, 16, 5, 0).unwrap())
    }

    #[test]
    fn variables() {
        assert_eq!(at("{date}").text, "2026-11-26");
        assert_eq!(at("{datetime}").text, "2026-11-26 16:05");
        assert_eq!(at("{date:%d/%m}").text, "26/11");
        assert_eq!(at("v{week}").text, "v48");
        assert_eq!(at("{clipboard}").text, "https://klistra.se");
        assert_eq!(at("{{date}} {nope}").text, "{date} {nope}");
        assert_eq!(at("{date:%Q}").text, "{date:%Q}");
        assert_eq!(at("{date:%}").text, "{date:%}");
    }

    #[test]
    fn cursor_position() {
        let e = at("[{cursor}]({clipboard})");
        assert_eq!(e.text, "[](https://klistra.se)");
        assert_eq!(e.cursor_back, "](https://klistra.se)".chars().count());
        assert_eq!(at("no cursor").cursor_back, 0);
        assert_eq!(at("åäö{cursor}ö").cursor_back, 1);
    }
}
