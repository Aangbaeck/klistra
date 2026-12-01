//! The focused window on compositors without klistra's KWin script: Sway
//! through its IPC, Hyprland through hyprctl, X11 through _NET_ACTIVE_WINDOW. Used to pick the paste key
//! for terminals and to note where a clip came from.

use std::process::Command;

use serde_json::Value;

/// App id (Wayland) or class (XWayland) of the focused window, if the
/// compositor tells.
pub fn focused_app() -> Option<String> {
    if std::env::var_os("SWAYSOCK").is_some() {
        let out = Command::new("swaymsg").args(["-t", "get_tree", "-r"]).output().ok()?;
        let tree: Value = serde_json::from_slice(&out.stdout).ok()?;
        return find_focused(&tree);
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let out = Command::new("hyprctl").args(["-j", "activewindow"]).output().ok()?;
        let w: Value = serde_json::from_slice(&out.stdout).ok()?;
        return w.get("class").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    }
    // An X11 session: the window manager names the active window.
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_some() {
        return x11_active();
    }
    None
}

fn x11_active() -> Option<String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let (c, screen) = x11rb::connect(None).ok()?;
    let root = c.setup().roots[screen].root;
    let active = c.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok()?.reply().ok()?.atom;
    let w = c.get_property(false, root, active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?.value32()?.next()?;
    let class = c.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?;
    // WM_CLASS is "instance\0Class\0"; the class names the app.
    let parts: Vec<&[u8]> = class.value.split(|b| *b == 0).filter(|p| !p.is_empty()).collect();
    parts.last().map(|p| String::from_utf8_lossy(p).into_owned())
}

fn find_focused(node: &Value) -> Option<String> {
    if node.get("focused").and_then(Value::as_bool) == Some(true) {
        let app = node.get("app_id").and_then(Value::as_str).filter(|s| !s.is_empty());
        let class = node.pointer("/window_properties/class").and_then(Value::as_str);
        if let Some(a) = app.or(class) {
            return Some(a.to_string());
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(Value::as_array) {
            for c in children {
                if let Some(a) = find_focused(c) {
                    return Some(a);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_focused_window_in_a_sway_tree() {
        let tree = serde_json::json!({"nodes": [{"nodes": [
            {"focused": false, "app_id": "firefox"},
            {"focused": true, "app_id": null, "window_properties": {"class": "XTerm"}}
        ]}], "floating_nodes": []});
        assert_eq!(super::find_focused(&tree).as_deref(), Some("XTerm"));
        let tree = serde_json::json!({"nodes": [], "floating_nodes": [{"focused": true, "app_id": "foot"}]});
        assert_eq!(super::find_focused(&tree).as_deref(), Some("foot"));
    }
}
