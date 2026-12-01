//! KDE Plasma: a KWin window rule for the popup, so it never shows in the
//! taskbar, pager or task switcher and stays above other windows. A rule
//! applies when the window is created, before the taskbar sees it.

use std::process::Command;

const RULE: &str = "klistra-popup";

fn read(group: &str, key: &str) -> String {
    Command::new("kreadconfig6")
        .args(["--file", "kwinrulesrc", "--group", group, "--key", key])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn write(group: &str, key: &str, value: &str) -> bool {
    Command::new("kwriteconfig6").args(["--file", "kwinrulesrc", "--group", group, "--key", key, value]).status().is_ok_and(|s| s.success())
}

/// Adds or refreshes the rule and asks KWin to reload its rules.
pub fn ensure_window_rule(conn: &zbus::blocking::Connection) -> Result<(), String> {
    let settings = [
        ("Description", "klistra popup"),
        ("wmclass", "klistra"),
        ("wmclassmatch", "1"),
        ("wmclasscomplete", "false"),
        ("skiptaskbar", "true"),
        ("skiptaskbarrule", "2"),
        ("skippager", "true"),
        ("skippagerrule", "2"),
        ("skipswitcher", "true"),
        ("skipswitcherrule", "2"),
        ("above", "true"),
        ("aboverule", "2"),
    ];
    for (k, v) in settings {
        if !write(RULE, k, v) {
            return Err("kwriteconfig6 is not available".into());
        }
    }
    let rules = read("General", "rules");
    let mut list: Vec<&str> = rules.split(',').map(str::trim).filter(|r| !r.is_empty()).collect();
    // The rule of the app's old name (klipp) matches nothing now.
    let old = list.len();
    list.retain(|r| *r != "klipp-popup");
    if !list.contains(&RULE) || list.len() != old {
        if !list.contains(&RULE) {
            list.push(RULE);
        }
        write("General", "rules", &list.join(","));
        write("General", "count", &list.len().to_string());
    }
    let kwin = zbus::blocking::Proxy::new(conn, "org.kde.KWin", "/KWin", "org.kde.KWin").map_err(|e| e.to_string())?;
    let _: zbus::Result<()> = kwin.call("reconfigure", &());
    Ok(())
}
