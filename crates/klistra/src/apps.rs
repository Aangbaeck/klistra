//! Installed apps, read from their .desktop files, for choosing terminals
//! and secret apps from a list instead of typing window classes.

use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    /// What klistra matches against window classes and app ids (lowercase).
    pub key: String,
    pub terminal: bool,
    pub password_manager: bool,
}

/// Names that mark a password manager or a key store.
const PASSWORD_WORDS: &[&str] = &[
    "keepass", "bitwarden", "1password", "enpass", "protonpass", "proton pass", "kwalletmanager", "seahorse", "passwords and keys", "secrets",
    "authenticator", "buttercup", "nordpass", "dashlane", "lastpass", "gopass", "passbolt", "padloc",
];

fn dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data_home = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let mut v: Vec<PathBuf> = std::iter::once(data_home).chain(data_dirs.split(':').map(String::from)).map(|d| PathBuf::from(d).join("applications")).collect();
    v.push(PathBuf::from(format!("{home}/.local/share/flatpak/exports/share/applications")));
    v.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    v
}

/// The key for an app: its window class when the file names one, else the
/// program name, else the last meaningful part of the file name.
fn key_of(id: &str, exec: &str, wm_class: Option<&str>) -> String {
    if let Some(c) = wm_class.filter(|c| !c.is_empty()) {
        return c.to_lowercase();
    }
    let mut words = exec.split_whitespace().filter(|w| !w.contains('=') || w.starts_with('/'));
    let mut prog = words.next().unwrap_or("");
    if prog.ends_with("env") {
        prog = words.next().unwrap_or(prog);
    }
    if prog.ends_with("flatpak") {
        // flatpak run [--options] org.example.App
        prog = words.find(|w| !w.starts_with('-') && *w != "run").unwrap_or(id);
    }
    let base = prog.rsplit('/').next().unwrap_or(prog);
    let base = if base.contains('.') { last_part(base) } else { base };
    if !base.is_empty() {
        return base.to_lowercase();
    }
    last_part(id).to_lowercase()
}

/// org.kde.konsole -> konsole; com.bitwarden.desktop -> bitwarden.
fn last_part(id: &str) -> &str {
    let parts: Vec<&str> = id.split('.').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [.., a, b] if ["desktop", "app", "application"].contains(&b.to_lowercase().as_str()) => a,
        [.., b] => b,
        [] => id,
    }
}

fn parse(id: &str, text: &str) -> Option<App> {
    let mut in_entry = false;
    let (mut name, mut exec, mut wm, mut cats) = (None, String::new(), None, String::new());
    let mut hidden = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "Name" => name = Some(v.trim().to_string()),
            "Exec" => exec = v.trim().to_string(),
            "StartupWMClass" => wm = Some(v.trim().to_string()),
            "Categories" => cats = v.to_string(),
            "NoDisplay" | "Hidden" => hidden |= v.trim() == "true",
            "Type" if v.trim() != "Application" => return None,
            _ => {}
        }
    }
    let name = name?;
    if hidden || exec.is_empty() {
        return None;
    }
    let key = key_of(id, &exec, wm.as_deref());
    let low = format!("{} {}", name.to_lowercase(), key);
    Some(App {
        terminal: cats.split(';').any(|c| c == "TerminalEmulator"),
        password_manager: PASSWORD_WORDS.iter().any(|w| low.contains(w)),
        name,
        key,
    })
}

/// Installed apps, sorted by name, one per key. Read once.
pub fn installed() -> &'static [App] {
    static APPS: OnceLock<Vec<App>> = OnceLock::new();
    APPS.get_or_init(|| {
        let mut out: Vec<App> = Vec::new();
        for dir in dirs() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("desktop") {
                    continue;
                }
                let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let Ok(text) = std::fs::read_to_string(&p) else { continue };
                if let Some(a) = parse(id, &text)
                    && !out.iter().any(|o| o.key == a.key)
                {
                    out.push(a);
                }
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    })
}

/// Terminals installed here, as keys.
pub fn terminals() -> Vec<String> {
    installed().iter().filter(|a| a.terminal).map(|a| a.key.clone()).collect()
}

/// Password managers installed here, as keys.
pub fn password_managers() -> Vec<String> {
    installed().iter().filter(|a| a.password_manager).map(|a| a.key.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_from_desktop_files() {
        let konsole = parse("org.kde.konsole", "[Desktop Entry]\nType=Application\nName=Konsole\nExec=konsole\nCategories=Qt;KDE;System;TerminalEmulator;\n").unwrap();
        assert_eq!((konsole.key.as_str(), konsole.terminal), ("konsole", true));
        let bw = parse("com.bitwarden.desktop", "[Desktop Entry]\nType=Application\nName=Bitwarden\nExec=/usr/bin/flatpak run --branch=stable com.bitwarden.desktop\n").unwrap();
        assert_eq!((bw.key.as_str(), bw.password_manager), ("bitwarden", true));
        let k = parse("org.keepassxc.KeePassXC", "[Desktop Entry]\nType=Application\nName=KeePassXC\nExec=keepassxc %f\nStartupWMClass=keepassxc\n").unwrap();
        assert_eq!((k.key.as_str(), k.password_manager), ("keepassxc", true));
        assert!(parse("x", "[Desktop Entry]\nType=Application\nName=X\nExec=x\nNoDisplay=true\n").is_none());
    }
}
