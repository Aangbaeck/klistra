//! Tray icon: a StatusNotifierItem with a small menu (com.canonical.dbusmenu),
//! served on the daemon's session bus connection. KDE Plasma, and GNOME with
//! the AppIndicator extension, show it in the system tray.
//!
//! Left click opens the popup; the menu has Open, Settings, Setup guide and
//! Quit.

use std::collections::HashMap;
use std::sync::Arc;

use zbus::blocking::{Connection, Proxy};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};

pub trait Actions: Send + Sync + 'static {
    fn toggle(&self);
    fn settings(&self);
    fn setup(&self);
    fn quit(&self);
}

struct Item {
    actions: Arc<dyn Actions>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "klistra"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "klistra"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        "se.klistra.Klistra-symbolic"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        klistra_core::paths::data_dir().parent().map(|p| p.join("icons").to_string_lossy().into_owned()).unwrap_or_default()
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        ("se.klistra.Klistra-symbolic".into(), Vec::new(), "klistra".into(), "Clipboard history".into())
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> zbus::zvariant::OwnedObjectPath {
        zbus::zvariant::OwnedObjectPath::try_from("/MenuBar").unwrap()
    }

    fn activate(&self, _x: i32, _y: i32) {
        self.actions.toggle();
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        self.actions.toggle();
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Menu entries: id, label, icon. Id 0 is the root; separators have no label.
const ENTRIES: &[(i32, &str, &str)] = &[
    (1, "Open klistra", "se.klistra.Klistra"),
    (2, "Settings…", "configure"),
    (3, "", ""),
    (4, "Setup guide", "help-hint"),
    (5, "", ""),
    (6, "Quit klistra", "application-exit"),
];

struct Menu {
    actions: Arc<dyn Actions>,
}

fn props(id: i32) -> HashMap<String, OwnedValue> {
    let mut m = HashMap::new();
    let ov = |v: Value| OwnedValue::try_from(v).unwrap();
    if id == 0 {
        m.insert("children-display".into(), ov(Value::from("submenu")));
        return m;
    }
    if let Some((_, label, icon)) = ENTRIES.iter().find(|e| e.0 == id) {
        if label.is_empty() {
            m.insert("type".into(), ov(Value::from("separator")));
        } else {
            m.insert("label".into(), ov(Value::from(*label)));
            if !icon.is_empty() {
                m.insert("icon-name".into(), ov(Value::from(*icon)));
            }
        }
    }
    m
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn layout(id: i32) -> Layout {
    let children = if id == 0 {
        ENTRIES
            .iter()
            .map(|e| {
                let child: (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) = (e.0, props(e.0), Vec::new());
                OwnedValue::try_from(Value::from(child)).unwrap()
            })
            .collect()
    } else {
        Vec::new()
    };
    (id, props(id), children)
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(&self, parent_id: i32, _depth: i32, _names: Vec<String>) -> (u32, Layout) {
        (1, layout(parent_id))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let ids = if ids.is_empty() { ENTRIES.iter().map(|e| e.0).collect() } else { ids };
        ids.into_iter().map(|id| (id, props(id))).collect()
    }

    fn get_property(&self, id: i32, name: String) -> OwnedValue {
        props(id).remove(&name).unwrap_or_else(|| OwnedValue::try_from(Value::from("")).unwrap())
    }

    fn event(&self, id: i32, event_id: String, _data: Value<'_>, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        match id {
            1 => self.actions.toggle(),
            2 => self.actions.settings(),
            4 => self.actions.setup(),
            6 => self.actions.quit(),
            _ => {}
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, ev, data, ts) in events {
            self.event(id, ev, Value::from(data), ts);
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(signal)]
    async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;
}

/// Publishes the tray icon on `conn` and registers it with the tray host.
pub fn start(conn: &Connection, actions: Arc<dyn Actions>) -> Result<(), String> {
    let server = conn.object_server();
    server.at("/StatusNotifierItem", Item { actions: actions.clone() }).map_err(|e| e.to_string())?;
    server.at("/MenuBar", Menu { actions }).map_err(|e| e.to_string())?;
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    conn.request_name(name.as_str()).map_err(|e| e.to_string())?;
    let watcher = Proxy::new(conn, "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher").map_err(|e| e.to_string())?;
    let r: zbus::Result<()> = watcher.call("RegisterStatusNotifierItem", &(name.as_str(),));
    r.map_err(|e| format!("no tray host: {e}"))?;
    log::info!("tray icon registered");
    Ok(())
}
