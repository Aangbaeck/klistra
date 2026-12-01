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

/// The app was called klipp before. Moves its folders to the new names once,
/// so settings, history and images carry over. A folder is only moved when
/// the new one does not exist yet.
pub fn migrate_from_klipp() {
    let pairs = [
        (xdg("XDG_CONFIG_HOME", ".config").join("klipp"), config_dir()),
        (xdg("XDG_DATA_HOME", ".local/share").join("klipp"), data_dir()),
        (xdg("XDG_CACHE_HOME", ".cache").join("klipp"), cache_dir()),
    ];
    for (old, new) in pairs {
        if old.is_dir() && !new.exists() {
            match std::fs::rename(&old, &new) {
                Ok(()) => log::info!("moved {} to {}", old.display(), new.display()),
                Err(e) => log::warn!("could not move {} to {}: {e}", old.display(), new.display()),
            }
        }
    }
}

/// `~/.config/klistra`
pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("klistra")
}

/// `~/.config/klistra/config.toml`
pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

/// `~/.local/share/klistra`, holds the history and image files.
pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("klistra")
}

/// `~/.cache/klistra`, holds downloaded GIF previews.
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("klistra")
}

/// Socket of a resident popup (performance mode Fast), `$XDG_RUNTIME_DIR/klistra-ui.sock`.
/// The settings window's socket: a second `klistra settings` asks the open
/// window to come forward instead of opening another.
pub fn settings_socket() -> PathBuf {
    socket().with_file_name("klistra-settings.sock")
}

pub fn ui_socket() -> PathBuf {
    socket().with_file_name("klistra-ui.sock")
}

/// The daemon's socket, `$XDG_RUNTIME_DIR/klistra.sock`.
pub fn socket() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v).join("klistra.sock"),
        // No runtime dir: use a private directory under the cache instead of
        // a guessable name in /tmp that another user could take first.
        _ => {
            let dir = cache_dir();
            let _ = std::fs::create_dir_all(&dir);
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            dir.join("klistra.sock")
        }
    }
}
