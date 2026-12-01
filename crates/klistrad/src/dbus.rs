//! Session bus: the daemon's own service, the XDG GlobalShortcuts portal and
//! the KWin script.

use std::collections::HashMap;
use std::sync::Arc;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const APP_ID: &str = "se.klistra.Klistra";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

pub trait Hooks: Send + Sync + 'static {
    fn active_window(&self, class: String, caption: String);
    fn toggle(&self);
    fn set_paused(&self, paused: bool);
    fn paused(&self) -> bool;
    fn hotkey_bound(&self, description: String);
}

struct Service(Arc<dyn Hooks>);

#[zbus::interface(name = "se.klistra.Daemon")]
impl Service {
    fn active_window(&self, class: String, caption: String) {
        self.0.active_window(class, caption);
    }
    /// Opens or closes the popup. Bind a custom shortcut to
    /// `dbus-send --session --dest=se.klistra.Daemon /se/klistra/Daemon se.klistra.Daemon.Toggle`
    /// or simply to `klistra toggle`.
    fn toggle(&self) {
        self.0.toggle();
    }
    fn set_paused(&self, paused: bool) {
        self.0.set_paused(paused);
    }
    #[zbus(property)]
    fn paused(&self) -> bool {
        self.0.paused()
    }
}

/// Connects to the session bus and publishes the service.
pub fn connect(hooks: Arc<dyn Hooks>) -> zbus::Result<Connection> {
    zbus::blocking::connection::Builder::session()?
        .name("se.klistra.Daemon")?
        .serve_at("/se/klistra/Daemon", Service(hooks))?
        .build()
}

/// Calls a portal method that answers through a Request object and waits for
/// the answer.
fn portal_request(
    conn: &Connection,
    iface: &Proxy<'_>,
    method: &str,
    token: &str,
    args: impl Fn(HashMap<&str, Value<'_>>) -> zbus::Result<zbus::message::Message>,
) -> Result<HashMap<String, OwnedValue>, String> {
    let sender = conn.unique_name().ok_or("no bus name")?.trim_start_matches(':').replace('.', "_");
    let path = format!("{PORTAL_PATH}/request/{sender}/{token}");
    let req = Proxy::new(conn, PORTAL, path.as_str(), "org.freedesktop.portal.Request").map_err(|e| e.to_string())?;
    let mut answers = req.receive_signal("Response").map_err(|e| e.to_string())?;
    let mut opts = HashMap::new();
    opts.insert("handle_token", Value::from(token));
    args(opts).map_err(|e| format!("{method}: {e}"))?;
    let _ = iface;
    let msg = answers.next().ok_or("the portal did not answer")?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = msg.body().deserialize().map_err(|e| e.to_string())?;
    match code {
        0 => Ok(results),
        1 => Err(format!("{method} was cancelled by the user")),
        _ => Err(format!("{method} failed")),
    }
}

/// Registers the hotkey through the GlobalShortcuts portal and calls
/// `on_press` each time it is pressed. Blocks for as long as the session
/// lives. On first use the desktop asks the user to confirm the shortcut.
pub fn global_shortcut(conn: &Connection, trigger: &str, hooks: Arc<dyn Hooks>) -> Result<(), String> {
    // KDE: the app was called klipp before, and its shortcut still holds the
    // key under that name. Let it go so the new name can take it.
    if let Ok(ga) = Proxy::new(conn, "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel") {
        let r: zbus::Result<bool> = ga.call("unregister", &("se.klipp.Klipp", "toggle"));
        if let Ok(true) = r {
            log::info!("released the shortcut of klipp (the old name)");
        }
    }
    // Tell the portal who we are; it then matches our .desktop file.
    if let Ok(reg) = Proxy::new(conn, PORTAL, PORTAL_PATH, "org.freedesktop.host.portal.Registry") {
        let r: zbus::Result<()> = reg.call("Register", &(APP_ID, HashMap::<&str, Value>::new()));
        if let Err(e) = r {
            log::warn!("portal registry: {e}");
        }
    }
    let gs = Proxy::new(conn, PORTAL, PORTAL_PATH, "org.freedesktop.portal.GlobalShortcuts").map_err(|e| e.to_string())?;
    let session = portal_request(conn, &gs, "CreateSession", "klistra_create", |mut o| {
        o.insert("session_handle_token", Value::from("klistra_session"));
        gs.call_method("CreateSession", &(o,))
    })?;
    let handle = session.get("session_handle").ok_or("no session handle")?;
    let handle: OwnedObjectPath = match String::try_from(handle.try_clone().map_err(|e| e.to_string())?) {
        Ok(s) => OwnedObjectPath::try_from(s).map_err(|e| e.to_string())?,
        Err(_) => OwnedObjectPath::try_from(handle.try_clone().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?,
    };
    let trigger = xdg_trigger(trigger);
    let mut details = HashMap::new();
    details.insert("description", Value::from("Open the clipboard history"));
    details.insert("preferred_trigger", Value::from(trigger.as_str()));
    let shortcuts = vec![("toggle", details)];
    let bound = portal_request(conn, &gs, "BindShortcuts", "klistra_bind", |o| gs.call_method("BindShortcuts", &(&handle, &shortcuts, "", o)))?;
    let desc = readable_trigger(&describe(&bound).unwrap_or_else(|| trigger.clone()));
    log::info!("global shortcut bound: {desc}");
    hooks.hotkey_bound(desc);

    let signals = gs.receive_signal("Activated").map_err(|e| e.to_string())?;
    for msg in signals {
        let body = msg.body();
        let Ok((session, id, _ts, _opts)) = body.deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>() else { continue };
        if session == handle && id == "toggle" {
            hooks.toggle();
        }
    }
    Err("the portal session ended".into())
}

/// Writes a trigger in the XDG shortcut format, whose modifiers are CTRL,
/// ALT, SHIFT, NUM and LOGO: `SUPER+V` and `Meta+V` become `LOGO+V`.
pub fn xdg_trigger(t: &str) -> String {
    t.split('+')
        .map(|p| match p.trim().to_ascii_uppercase().as_str() {
            "SUPER" | "META" | "WIN" | "WINDOWS" | "LOGO" | "CMD" => "LOGO".to_string(),
            "CONTROL" | "CTRL" => "CTRL".to_string(),
            "ALT" => "ALT".to_string(),
            "SHIFT" => "SHIFT".to_string(),
            k if k.chars().count() == 1 => k.to_string(),
            _ => p.trim().to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    #[test]
    fn triggers() {
        assert_eq!(super::xdg_trigger("SUPER+V"), "LOGO+V");
        assert_eq!(super::xdg_trigger("Ctrl+Alt+v"), "CTRL+ALT+V");
        assert_eq!(super::xdg_trigger("meta+period"), "LOGO+period");
    }
}

/// The trigger the desktop actually assigned, such as `Meta+V`.
fn describe(results: &HashMap<String, OwnedValue>) -> Option<String> {
    let v = results.get("shortcuts")?.try_clone().ok()?;
    let list: Vec<(String, HashMap<String, OwnedValue>)> = v.try_into().ok()?;
    let (_, props) = list.into_iter().find(|(id, _)| id == "toggle")?;
    let t = props.get("trigger_description")?.try_clone().ok()?;
    String::try_from(t).ok().filter(|s| !s.is_empty())
}

/// Opens the desktop's dialog for changing the shortcut (portal version 2).
#[allow(dead_code)]
pub fn configure_shortcuts(conn: &Connection, session: &OwnedObjectPath) -> zbus::Result<()> {
    let gs = Proxy::new(conn, PORTAL, PORTAL_PATH, "org.freedesktop.portal.GlobalShortcuts")?;
    gs.call_method("ConfigureShortcuts", &(session, "", HashMap::<&str, Value>::new()))?;
    Ok(())
}

/// Loads the KWin script. Returns false when KWin is not running.
/// Whether KWin's blur effect is loaded (off with software rendering, or
/// when the user turned it off). False on other desktops.
pub fn kwin_blur(conn: &Connection) -> bool {
    let Ok(fx) = Proxy::new(conn, "org.kde.KWin", "/Effects", "org.kde.kwin.Effects") else { return false };
    fx.call::<_, _, bool>("isEffectLoaded", &("blur",)).unwrap_or(false)
}

pub fn load_kwin_script(conn: &Connection, follow_mouse: bool, instant_close: bool) -> Result<(), String> {
    let scripting = Proxy::new(conn, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting").map_err(|e| e.to_string())?;
    let dir = klistra_core::paths::data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("kwin-script.js");
    let flag = |b: bool| if b { "true" } else { "false" };
    let src = include_str!("kwin.js").replace("__FOLLOW_MOUSE__", flag(follow_mouse)).replace("__INSTANT_CLOSE__", flag(instant_close));
    std::fs::write(&path, src).map_err(|e| e.to_string())?;
    let _: zbus::Result<bool> = scripting.call("unloadScript", &("klistra",));
    // The script of the app's old name (klipp), if that is still loaded.
    let _: zbus::Result<bool> = scripting.call("unloadScript", &("klipp",));
    let id: i32 = scripting.call("loadScript", &(path.to_string_lossy().as_ref(), "klistra")).map_err(|e| e.to_string())?;
    if id < 0 {
        return Err("KWin refused the script".into());
    }
    let _: () = scripting.call("start", &()).map_err(|e| e.to_string())?;
    log::info!("KWin script loaded");
    Ok(())
}

/// GNOME describes a binding as "Press <Super>v"; shows it as "Super+V".
pub fn readable_trigger(s: &str) -> String {
    let s = s.trim().strip_prefix("Press ").unwrap_or(s.trim());
    if !s.contains('<') {
        return s.to_string();
    }
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>') else { break };
        let m = &rest[start + 1..start + end];
        out.push(match m.to_lowercase().as_str() {
            "control" | "ctrl" | "primary" => "Ctrl".to_string(),
            "super" | "logo" | "meta" => "Super".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            other => other.to_string(),
        });
        rest = &rest[start + end + 1..];
    }
    if !rest.is_empty() {
        out.push(rest.to_uppercase());
    }
    out.join("+")
}

#[cfg(test)]
mod trigger_tests {
    #[test]
    fn readable() {
        assert_eq!(super::readable_trigger("Press <Super>v"), "Super+V");
        assert_eq!(super::readable_trigger("<Control><Alt>v"), "Ctrl+Alt+V");
        assert_eq!(super::readable_trigger("Meta+V"), "Meta+V");
    }
}
