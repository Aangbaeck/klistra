//! XDG locations. No external crate: the rules are short.

use std::path::PathBuf;

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

/// `~/.config/klipp`
pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("klipp")
}

/// `~/.config/klipp/config.toml`
pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

/// `~/.local/share/klipp`, holds the history and image files.
pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("klipp")
}

/// `~/.cache/klipp`, holds downloaded GIF previews.
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("klipp")
}

/// Socket of a resident popup (performance mode Fast), `$XDG_RUNTIME_DIR/klipp-ui.sock`.
/// The settings window's socket: a second `klipp settings` asks the open
/// window to come forward instead of opening another.
pub fn settings_socket() -> PathBuf {
    socket().with_file_name("klipp-settings.sock")
}

pub fn ui_socket() -> PathBuf {
    socket().with_file_name("klipp-ui.sock")
}

/// The daemon's socket, `$XDG_RUNTIME_DIR/klipp.sock`.
pub fn socket() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v).join("klipp.sock"),
        // No runtime dir: use a private directory under the cache instead of
        // a guessable name in /tmp that another user could take first.
        _ => {
            let dir = cache_dir();
            let _ = std::fs::create_dir_all(&dir);
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            dir.join("klipp.sock")
        }
    }
}
