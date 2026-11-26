//! Paste formats: transformations shown in the Shift+Enter list.
//!
//! Built in formats have stable ids so the user's favorites and hidden list
//! survive renames. User rules (see `rules`) join the same list with ids
//! `rule:<name>`.

use base64::Engine;

#[derive(Clone, Copy, Debug)]
pub struct Builtin {
    pub id: &'static str,
    pub name: &'static str,
    /// Shown by default; the rest start hidden and can be turned on.
    pub default_visible: bool,
    pub apply: fn(&str) -> Option<String>,
}

pub const BUILTINS: &[Builtin] = &[
    Builtin { id: "plain", name: "Plain text", default_visible: true, apply: |s| Some(s.to_string()) },
    Builtin { id: "upper", name: "UPPERCASE", default_visible: true, apply: |s| Some(s.to_uppercase()) },
    Builtin { id: "lower", name: "lowercase", default_visible: true, apply: |s| Some(s.to_lowercase()) },
    Builtin { id: "pascal", name: "PascalCase", default_visible: true, apply: |s| Some(pascal(s)) },
    Builtin { id: "camel", name: "camelCase", default_visible: true, apply: |s| Some(camel(s)) },
    Builtin { id: "snake", name: "snake_case", default_visible: true, apply: |s| Some(joined(s, "_", false)) },
    Builtin { id: "kebab", name: "kebab-case", default_visible: true, apply: |s| Some(joined(s, "-", false)) },
    Builtin { id: "constant", name: "CONSTANT_CASE", default_visible: false, apply: |s| Some(joined(s, "_", true)) },
    Builtin { id: "title", name: "Title Case", default_visible: true, apply: |s| Some(title(s)) },
    Builtin { id: "sentence", name: "Sentence case", default_visible: false, apply: |s| Some(sentence(s)) },
    Builtin { id: "trim", name: "Trimmed", default_visible: true, apply: |s| Some(trim_lines(s)) },
    Builtin { id: "one_line", name: "One line", default_visible: true, apply: |s| Some(one_line(s)) },
    Builtin { id: "url_encode", name: "URL encoded", default_visible: false, apply: |s| Some(url_encode(s)) },
    Builtin { id: "url_decode", name: "URL decoded", default_visible: false, apply: url_decode },
    Builtin { id: "base64_encode", name: "Base64 encoded", default_visible: false, apply: |s| Some(base64::engine::general_purpose::STANDARD.encode(s)) },
    Builtin { id: "base64_decode", name: "Base64 decoded", default_visible: false, apply: base64_decode },
    Builtin { id: "json_pretty", name: "JSON, indented", default_visible: false, apply: json_pretty },
    Builtin { id: "json_compact", name: "JSON, compact", default_visible: false, apply: json_compact },
    Builtin { id: "quote", name: "Quoted (Markdown)", default_visible: false, apply: |s| Some(s.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n")) },
    Builtin { id: "code_block", name: "Code block (Markdown)", default_visible: false, apply: |s| Some(format!("```\n{}\n```", s.trim_end())) },
];

pub fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|b| b.id == id)
}

/// Splits text into words at spaces, punctuation and case changes, so
/// `"HTTPServer error_code"` becomes `["HTTP", "Server", "error", "code"]`.
pub fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut cur = String::new();
    for i in 0..chars.len() {
        let c = chars[i];
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(prev) = cur.chars().last() {
            let next = chars.get(i + 1).copied();
            let boundary = (prev.is_lowercase() && c.is_uppercase())
                || (prev.is_uppercase() && c.is_uppercase() && next.is_some_and(|n| n.is_lowercase()));
            if boundary {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect(),
        None => String::new(),
    }
}

pub fn pascal(s: &str) -> String {
    words(s).iter().map(|w| capitalize(w)).collect()
}

pub fn camel(s: &str) -> String {
    let ws = words(s);
    let mut out = String::new();
    for (i, w) in ws.iter().enumerate() {
        if i == 0 {
            out.push_str(&w.to_lowercase());
        } else {
            out.push_str(&capitalize(w));
        }
    }
    out
}

pub fn joined(s: &str, sep: &str, upper: bool) -> String {
    let ws: Vec<String> = words(s).iter().map(|w| if upper { w.to_uppercase() } else { w.to_lowercase() }).collect();
    ws.join(sep)
}

/// Capitalizes each word, keeps everything else as is.
pub fn title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            start = false;
        } else {
            out.push(c);
            start = c.is_whitespace() || c == '-' || c == '_' || c == '/';
        }
    }
    out
}

pub fn sentence(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut start = true;
    for c in lower.chars() {
        if start && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            start = false;
        } else {
            out.push(c);
            if matches!(c, '.' | '!' | '?' | '\n') {
                start = true;
            }
        }
    }
    out
}

pub fn trim_lines(s: &str) -> String {
    let lines: Vec<&str> = s.lines().map(str::trim_end).collect();
    let text = lines.join("\n");
    text.trim().to_string()
}

pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn url_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn base64_decode(s: &str) -> Option<String> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let e = base64::engine::general_purpose::STANDARD;
    let u = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let bytes = e.decode(&clean).or_else(|_| u.decode(clean.trim_end_matches('='))).ok()?;
    String::from_utf8(bytes).ok()
}

fn json_pretty(s: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(s.trim()).ok()?;
    serde_json::to_string_pretty(&v).ok()
}

fn json_compact(s: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(s.trim()).ok()?;
    serde_json::to_string(&v).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HW: &str = "Hello world";

    #[test]
    fn spec_examples() {
        let f = |id: &str| (builtin(id).unwrap().apply)(HW).unwrap();
        assert_eq!(f("plain"), "Hello world");
        assert_eq!(f("upper"), "HELLO WORLD");
        assert_eq!(f("lower"), "hello world");
        assert_eq!(f("pascal"), "HelloWorld");
        assert_eq!(f("camel"), "helloWorld");
        assert_eq!(f("snake"), "hello_world");
        assert_eq!(f("kebab"), "hello-world");
    }

    #[test]
    fn word_splitting() {
        assert_eq!(words("HTTPServer error_code"), ["HTTP", "Server", "error", "code"]);
        assert_eq!(words("getUserID2"), ["get", "User", "ID2"]);
        assert_eq!(words("  räksmörgås  ÅngBäck "), ["räksmörgås", "Ång", "Bäck"]);
        assert_eq!(camel("Dagens Datum"), "dagensDatum");
        assert_eq!(joined("someValue-here", "_", true), "SOME_VALUE_HERE");
    }

    #[test]
    fn other_formats() {
        assert_eq!(title("hello wORLD-wide"), "Hello World-Wide");
        assert_eq!(sentence("HELLO. WORLD"), "Hello. World");
        assert_eq!(one_line("a\n  b\tc"), "a b c");
        assert_eq!(url_encode("å b"), "%C3%A5%20b");
        assert_eq!(url_decode("%C3%A5%20b+c").unwrap(), "å b c");
        assert_eq!((builtin("base64_decode").unwrap().apply)("aGVq").unwrap(), "hej");
        assert_eq!(json_compact("{ \"a\" : 1 }").unwrap(), "{\"a\":1}");
        assert!(json_pretty("not json").is_none());
    }
}
