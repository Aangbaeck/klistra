//! The settings window: a sidebar with General pages and one page per
//! plugin, and the settings as cards on the right. Every field of the
//! configuration can be changed here. Changes are saved shortly after they
//! are made and the daemon is told to reload.

use std::time::Duration;

use klipp_core::config::{Config, PasteKey, ThemeMode};
use klipp_core::formats::BUILTINS;
use klipp_core::ipc::{self, Reply, Request, Status};
use klipp_core::rules::{self, Rule};
use klipp_core::secrets::{SecretFilter, SecretPattern, default_patterns};
use rust_glass::prelude::*;

use crate::plugins::{self, Plugin};
use crate::style::{self, ACCENTS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Appearance,
    Privacy,
    Pasting,
    About,
    Plugin(&'static str),
}

const GENERAL: &[(Page, Icon, &str)] = &[
    (Page::General, Icon::Sliders, "General"),
    (Page::Appearance, Icon::Palette, "Appearance"),
    (Page::Privacy, Icon::Eye, "Privacy"),
    (Page::Pasting, Icon::Keyboard, "Shortcut & pasting"),
    (Page::About, Icon::Info, "About"),
];

fn plugin_icon(id: &str) -> Icon {
    match id {
        "history" => Icon::Copy,
        "favorites" => Icon::Star,
        "templates" => Icon::Layers,
        "emoji" | "kaomoji" | "emoticons" => Icon::Smile,
        "symbols" => Icon::Grid,
        "cjk" => Icon::Pencil,
        _ => Icon::Play,
    }
}

#[derive(Default)]
struct Fields {
    ignored: Option<String>,
    terminals: Option<String>,
    new_pattern: (String, String),
    pattern_test: String,
    rule_test: String,
    confirm_clear: bool,
    /// Which app list has its chooser open ("terminals" or "ignored").
    picker: Option<&'static str>,
    app_search: String,
    /// Settings before the last reset, and when it happened, for Undo.
    undo: Option<(Config, f64)>,
}

pub struct SettingsApp {
    cfg: Config,
    plugins: Vec<Box<dyn Plugin>>,
    status: Status,
    pub page: Page,
    fields: Fields,
    dirty: bool,
    dirty_at: f64,
    dark: bool,
    offline: bool,
    /// Rows drawn in the last frame (title, top left, title width).
    last_rows: Vec<(String, Vec2, f32)>,
    /// Listens for a second `klipp settings`, which brings this window forward.
    single: Option<std::os::unix::net::UnixListener>,
}

/// Corner radius of the settings window.
const RADIUS: f32 = 22.0;

/// Sidebar margin (x) and width (y).
const SIDE: Vec2 = vec2(12.0, 240.0);

fn status() -> Status {
    match ipc::send(&Request::Status) {
        Ok(Reply::Status(s)) => s,
        _ => Status::default(),
    }
}

pub fn run(page: Page) -> Result<(), String> {
    use std::io::Write;
    // One settings window: if one is open, bring it forward and stop here.
    let sock = klipp_core::paths::settings_socket();
    if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&sock) {
        let _ = s.write_all(b"show\n");
        return Ok(());
    }
    let _ = std::fs::remove_file(&sock);
    let single = std::os::unix::net::UnixListener::bind(&sock).ok();
    let cfg = Config::load();
    let options = Options {
        title: "klipp settings".into(),
        size: (960.0, 680.0),
        min_size: (760.0, 500.0),
        vsync: true,
        low_power: true,
        decorations: false,
        always_on_top: false,
        resizable: true,
        app_id: Some("klipp-settings".into()),
        transparent: cfg.ui.window_glass,
        blur_behind: cfg.ui.window_glass.then_some(RADIUS),
        start_hidden: false,
        position: None,
    };
    let mut app = SettingsApp::new(cfg, status(), page);
    app.single = single;
    rust_glass::run(options, app)
}

impl SettingsApp {
    pub fn new(cfg: Config, status: Status, page: Page) -> SettingsApp {
        style::set_blur(status.blur);
        SettingsApp { dark: style::is_dark(&cfg), cfg, plugins: plugins::all(), status, page, fields: Fields::default(), dirty: false, dirty_at: 0.0, offline: false, last_rows: Vec::new(), single: None }
    }

    pub fn offline(mut self) -> Self {
        self.offline = true;
        self
    }

    fn save(&mut self) {
        if !self.dirty || self.offline {
            return;
        }
        self.dirty = false;
        if let Err(e) = self.cfg.save() {
            log::error!("saving settings: {e}");
        }
        std::thread::spawn(|| {
            let _ = ipc::send(&Request::Reload);
        });
        self.dark = style::is_dark(&self.cfg);
    }

    fn sidebar(&mut self, ctx: &mut Context, r: Rect, quick: &mut bool) {
        let page = self.page;
        // Plugins that are on; the others are turned on under General → Tabs.
        let order: Vec<&'static str> = self.cfg.plugins.ordered().into_iter().filter(|id| self.cfg.plugins.enabled(id) || Page::Plugin(id) == self.page).collect();
        let titles: Vec<(&'static str, &'static str)> =
            order.iter().filter_map(|id| self.plugins.iter().find(|p| p.id() == *id).map(|p| (*id, p.title()))).collect();
        let mut picked = None;
        Panel::new("sidebar", r).padding(14.0).corner(Corner::Radius(RADIUS - 6.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let at = ui.next_pos() + vec2(12.0, 16.0);
                let accent = ui.ctx.theme.accent;
                ui.painter().icon(at, 22.0, Icon::Copy, accent);
                ui.space(30.0);
                ui.heading("klipp");
            });
            ui.space(8.0);
            ui.caption("GENERAL");
            let items: Vec<(Icon, &str)> = GENERAL.iter().map(|g| (g.1, g.2)).collect();
            let mut sel = GENERAL.iter().position(|g| g.0 == page).unwrap_or(usize::MAX);
            if nav_list(ui, &mut sel, &items) && sel < GENERAL.len() {
                picked = Some(GENERAL[sel].0);
            }
            ui.space(10.0);
            ui.caption("PLUGINS");
            let items: Vec<(Icon, &str)> = titles.iter().map(|(id, t)| (plugin_icon(id), *t)).collect();
            let mut sel = titles.iter().position(|(id, _)| Page::Plugin(id) == page).unwrap_or(usize::MAX);
            if nav_list(ui, &mut sel, &items) && sel < titles.len() {
                picked = Some(Page::Plugin(titles[sel].0));
            }
            // Quick look controls at the bottom, as in the rust-glass showcase.
            let bottom = ui.available_height() - 104.0;
            {
                ui.space(bottom.max(6.0));
                ui.separator();
                ui.caption("Glass: clear to tinted");
                if ui.add(Slider::new(&mut self.cfg.ui.frost, 0.0..=1.0)).changed() {
                    *quick = true;
                }
                let themes = [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark];
                let mut t = themes.iter().position(|x| *x == self.cfg.ui.theme).unwrap_or(0);
                let w = ui.available_width();
                if ui.add(Segmented::new(&mut t, &["Auto", "Light", "Dark"]).width(w)).changed() {
                    self.cfg.ui.theme = themes[t];
                    *quick = true;
                }
            }
        });
        if let Some(p) = picked {
            self.page = p;
        }
    }

    fn content(&mut self, ui: &mut Ui) -> bool {
        let mut c = false;
        style::take_rows();
        CARDS.with(|cs| cs.borrow_mut().clear());
        let page = self.page;
        ScrollArea::new().id("settings-page").gutter(18.0).bar_track(64.0, 10.0).fade(10.0, 18.0).show(ui, |ui| {
            ui.spacing = 10.0;
            match page {
                Page::General => self.general(ui, &mut c),
                Page::Appearance => self.appearance(ui, &mut c),
                Page::Privacy => self.privacy(ui, &mut c),
                Page::Pasting => self.pasting(ui, &mut c),
                Page::About => self.about(ui),
                Page::Plugin(id) => self.plugin(ui, id, &mut c),
            }
            // A reset mark next to each setting that differs from its default.
            let d = Config::default();
            self.last_rows = style::take_rows();
            for (title, top, tw) in self.last_rows.clone() {
                let Some((false, default)) = field(&self.cfg, &d, &title) else { continue };
                let at = Rect::from_center_size(vec2(top.x + 40.0 + tw + 38.0, top.y + 20.0), vec2(22.0, 22.0));
                let id = ui.make_id(("reset", &title));
                let r = ui.interact(id, at, Sense::Click);
                let accent = ui.ctx.theme.accent;
                if r.hovered {
                    ui.painter().fill(at, Corner::Capsule, accent.alpha(0.18));
                    tooltip(ui.ctx, id, at, &format!("Changed. Click to reset to the default: {default}"));
                }
                ui.painter().icon(at.center(), 14.0, Icon::Reset, accent);
                if r.clicked() {
                    reset_field(&mut self.cfg, &d, &title);
                    self.fields.ignored = None;
                    self.fields.terminals = None;
                    c = true;
                }
            }
            // A Reset button on each card with changed settings.
            let cards = CARDS.with(|cs| std::mem::take(&mut *cs.borrow_mut()));
            for (title, head, range) in cards {
                let changed: Vec<String> = self.last_rows.get(range).unwrap_or(&[]).iter().map(|r| r.0.clone()).filter(|t| matches!(field(&self.cfg, &d, t), Some((false, _)))).collect();
                if changed.is_empty() {
                    continue;
                }
                let label = ui.layout_text("Reset", &TextStyle::new(ui.ctx.theme.caption).weight(Weight::Medium));
                let br = Rect::from_min_size(vec2(head.max.x - label.size.x - 34.0, head.min.y - 3.0), vec2(label.size.x + 30.0, 24.0));
                let id = ui.make_id(("card-reset", &title));
                let r = ui.interact(id, br, Sense::Click);
                let accent = ui.ctx.theme.accent;
                ui.painter().fill(br, Corner::Capsule, accent.alpha(if r.hovered { 0.22 } else { 0.12 }));
                ui.painter().icon(vec2(br.min.x + 13.0, br.center().y), 12.0, Icon::Reset, accent);
                ui.painter().text(vec2(br.min.x + 23.0, br.center().y - label.size.y * 0.5), &label, accent);
                if r.hovered {
                    tooltip(ui.ctx, id, br, &format!("Back to the defaults: {}", changed.join(", ")));
                }
                if r.clicked() {
                    self.fields.undo = Some((self.cfg.clone(), ui.ctx.time));
                    for t in &changed {
                        reset_field(&mut self.cfg, &d, t);
                    }
                    self.fields.ignored = None;
                    self.fields.terminals = None;
                    c = true;
                }
            }
            ui.space(40.0);
        });
        c
    }

    fn general(&mut self, ui: &mut Ui, c: &mut bool) {
        header(ui, "General", "How klipp opens and behaves. Each plugin has its own page in the sidebar.");
        let u = &mut self.cfg.ui;
        card(ui, "Window", |ui| {
            toggle(ui, "Open at the mouse pointer", &mut u.follow_mouse, c);
            toggle(ui, "Close when focus moves away", &mut u.close_on_blur, c);
            toggle(ui, "Close instantly", &mut u.instant_close, c);
            style::row(ui, "Animation speed", |ui| *c |= ui.add(Slider::new(&mut u.animation_speed, 0.5..=3.0).width(180.0)).changed());
            toggle(ui, "Icon in the system tray", &mut u.tray_icon, c);
            ui.caption("The tray icon appears or disappears after klippd restarts. The pin in the popup keeps it open and on top.");
        });
        let order = self.cfg.plugins.ordered();
        let plugins = &self.plugins;
        let pcfg = &mut self.cfg.plugins;
        card(ui, "Tabs", |ui| {
            ui.caption("Drag a row to change the order of the tabs; the switch turns a tab on or off.");
            let mut ids: Vec<String> = order.iter().map(|s| s.to_string()).collect();
            let cfg_cell = std::cell::RefCell::new(&mut *pcfg);
            let changed = std::cell::Cell::new(false);
            let moved = ui.reorder("tab-order", &mut ids, |ui, id| {
                let Some(p) = plugins.iter().find(|p| p.id() == id.as_str()) else { return };
                ui.horizontal(|ui| {
                    let mut pc = cfg_cell.borrow_mut();
                    let mut on = pc.enabled(id);
                    if id == "history" {
                        // Always on: a switch that cannot move would only confuse.
                        ui.alloc(vec2(40.0, ui.ctx.theme.control_height));
                    } else if ui.add(Toggle::new(&mut on).scale(0.8)).changed() {
                        pc.set_enabled(id, on);
                        changed.set(true);
                    }
                    let col = if on { ui.surface.text() } else { ui.surface.tertiary() };
                    let at = ui.alloc(vec2(24.0, ui.ctx.theme.control_height));
                    ui.painter().icon(at.center(), 15.0, plugin_icon(id), col);
                    ui.text_with(p.title(), TextStyle::new(ui.ctx.theme.body), col);
                    ui.horizontal_right(|ui| {
                        let g = ui.surface.tertiary();
                        let r = ui.alloc(vec2(20.0, ui.ctx.theme.control_height));
                        for k in 0..3 {
                            let y = r.center().y - 5.0 + k as f32 * 5.0;
                            ui.painter().line(vec2(r.min.x + 3.0, y), vec2(r.max.x - 3.0, y), 1.5, g);
                        }
                    });
                });
            });
            if moved {
                cfg_cell.borrow_mut().order = ids.clone();
                changed.set(true);
            }
            *c |= changed.get();
            let pcfg = cfg_cell.into_inner();
            let ids: Vec<&str> = pcfg.ordered().into_iter().filter(|id| pcfg.enabled(id)).collect();
            let titles: Vec<&str> = ids.iter().filter_map(|id| plugins.iter().find(|p| p.id() == *id).map(|p| p.title())).collect();
            let mut start = ids.iter().position(|i| *i == pcfg.start_tab).unwrap_or(0);
            style::row(ui, "Tab shown first", |ui| {
                if (ComboBox { selected: &mut start, options: &titles, width: 160.0 }).show(ui) {
                    pcfg.start_tab = ids[start].to_string();
                    *c = true;
                }
            });
        });
        card(ui, "Setup", |ui| {
            ui.horizontal(|ui| {
                if ui.add(Button::new("Run the setup guide").icon(Icon::Sliders)).clicked() {
                    spawn(&["setup"]);
                }
                if ui.add(Button::new("Open the config file").icon(Icon::Folder).plain()).clicked() {
                    let _ = std::process::Command::new("xdg-open").arg(klipp_core::paths::config_file()).spawn();
                }
            });
        });
    }

    fn appearance(&mut self, ui: &mut Ui, c: &mut bool) {
        header(ui, "Appearance", "Look of the popup.");
        let u = &mut self.cfg.ui;
        let dark = ui.ctx.theme.dark;
        card(ui, "Theme", |ui| {
            *c |= theme_grid(ui, u, dark);
        });
        card(ui, "Colors", |ui| {
            let themes = [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark];
            let mut t = themes.iter().position(|x| *x == u.theme).unwrap_or(0);
            style::segmented_row(ui, "Light or dark", 260.0, |ui| {
                if ui.add(Segmented::new(&mut t, &["System", "Light", "Dark"]).width(260.0)).changed() {
                    u.theme = themes[t];
                    *c = true;
                }
            });
            style::row(ui, "Accent", |ui| {
                // The theme's own accent first, when it is not one of the plain ones.
                let own = crate::themes::get(&u.look).accent;
                let own = (!ACCENTS.iter().any(|a| a.0 == own)).then(|| (own, style::accent(own)));
                for (name, col) in own.iter().chain(ACCENTS.iter()) {
                    let r = ui.alloc_interact(vec2(22.0, 22.0), Sense::Click);
                    let mut p = ui.painter();
                    p.fill(r.rect, Corner::Capsule, *col);
                    if u.accent == *name {
                        p.stroke(r.rect.expand(3.0), Corner::Capsule, 2.0, *col);
                    }
                    if r.clicked() {
                        u.accent = name.to_string();
                        *c = true;
                    }
                }
            });
            toggle(ui, "Increased contrast", &mut u.high_contrast, c);
        });
        card(ui, "Glass window", |ui| {
            toggle(ui, "Rounded, translucent window", &mut u.window_glass, c);
            ui.add_enabled(u.window_glass, |ui| {
                style::row(ui, "Corner radius", |ui| *c |= ui.add(Slider::new(&mut u.corner_radius, 0.0..=32.0).step(1.0).width(180.0)).changed());
                style::row(ui, "Window opacity", |ui| *c |= ui.add(Slider::new(&mut u.window_opacity, 0.3..=1.0).width(180.0)).changed());
            });
            style::row(ui, "Glass tint of controls", |ui| *c |= ui.add(Slider::new(&mut u.frost, 0.0..=1.0).width(180.0)).changed());
            ui.caption("On KDE Plasma the desktop behind the window is blurred. Desktops without blur keep the window at least 92% opaque.");
        });
        card(ui, "Size", |ui| {
            style::row(ui, "Text size", |ui| *c |= ui.add(Slider::new(&mut u.font_size, 11.0..=20.0).step(1.0).width(180.0)).changed());
            style::row(ui, "Width", |ui| *c |= style::number(ui, "u.width", &mut u.width, 320.0..=1200.0, " pt"));
            style::row(ui, "Height", |ui| *c |= style::number(ui, "u.height", &mut u.height, 360.0..=1400.0, " pt"));
            ui.caption("Size applies the next time the popup opens.");
        });
    }

    fn privacy(&mut self, ui: &mut Ui, c: &mut bool) {
        header(ui, "Privacy", "Passwords and keys are secrets. A secret is never written to disk: klipp keeps it in memory for a while so you can paste it again, then forgets it.");
        let ocr_on = self.cfg.ocr.enabled;
        let p = &mut self.cfg.privacy;
        let o = &mut self.cfg.ocr;
        let f = &mut self.fields;
        card(ui, "Secrets", |ui| {
            let mut mins = p.keep_secrets_minutes as f32;
            style::row(ui, "Keep secrets in memory for", |ui| {
                *c |= style::number(ui, "mins", &mut mins, 0.0..=1440.0, " min");
            });
            p.keep_secrets_minutes = mins.round() as u32;
            ui.caption(&if p.keep_secrets_minutes == 0 {
                "0: a secret is not kept at all, it is only on the clipboard until you copy something else.".to_string()
            } else {
                format!("Secrets show with a lock in the history and are gone after {} min, or when klippd stops. The same goes for every kind below. Images that are secrets are never kept.", p.keep_secrets_minutes)
            });
        });
        card(ui, "Password managers", |ui| {
            toggle(ui, "Clips a password manager marks as secret", &mut p.respect_password_hints, c);
            ui.caption("KeePassXC, Bitwarden and KDE apps mark the passwords they copy.");
        });
        card(ui, "Secret apps", |ui| {
            ui.caption("Everything copied in these apps is a secret, marked or not.");
            app_picker(ui, f, "ignored", &mut p.secret_apps, c);
        });
        card(ui, "Patterns", |ui| {
            toggle(ui, "Text that looks like a key or token", &mut p.filter_patterns, c);
            toggle(ui, "Single random-looking words", &mut p.entropy_check, c);
            toggle(ui, "Images whose text looks like a key or token", &mut o.filter_secrets, c);
            if !ocr_on {
                ui.caption("Images need text in images turned on, under Clipboard.");
            }
            let mut remove = None;
            for (i, pat) in p.patterns.iter_mut().enumerate() {
                ui.scope_id(Id::new(("pat", i)), |ui| {
                    ui.horizontal(|ui| {
                        *c |= ui.add(Toggle::new(&mut pat.enabled).scale(0.8)).changed();
                        ui.label(&pat.name);
                        ui.horizontal_right(|ui| {
                            if ui.add(Button::icon_only(Icon::Trash).plain().small()).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                });
            }
            if let Some(i) = remove {
                p.patterns.remove(i);
                *c = true;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(TextEdit::new(&mut f.new_pattern.0).hint("Name").width(160.0));
                ui.add(TextEdit::new(&mut f.new_pattern.1).hint("Regex").width(260.0));
            });
            let valid = rules::validate(&f.new_pattern.1);
            if let Err(e) = &valid
                && !f.new_pattern.1.is_empty()
            {
                ui.caption(&format!("Invalid: {}", e.lines().last().unwrap_or(e)));
            }
            ui.horizontal(|ui| {
                let ok = valid.is_ok() && !f.new_pattern.0.trim().is_empty() && !f.new_pattern.1.is_empty();
                ui.add_enabled(ok, |ui| {
                    if ui.add(Button::new("Add pattern").icon(Icon::Plus)).clicked() {
                        p.patterns.push(SecretPattern { name: f.new_pattern.0.trim().into(), pattern: std::mem::take(&mut f.new_pattern.1), enabled: true });
                        f.new_pattern.0.clear();
                        *c = true;
                    }
                });
                if ui.add(Button::new("Restore defaults").plain()).clicked() {
                    p.patterns = default_patterns();
                    *c = true;
                }
            });
        });
        card(ui, "Try it", |ui| {
            let w = ui.available_width();
            ui.add(TextEdit::new(&mut f.pattern_test).hint("Paste something to see whether it would be saved").width(w));
            if !f.pattern_test.is_empty() {
                let verdict = SecretFilter::new(&p.patterns, p.entropy_check).check(&f.pattern_test);
                ui.caption(&match verdict {
                    Some(why) if p.keep_secrets_minutes > 0 => format!("A secret ({why}): kept in memory for {} min, never saved.", p.keep_secrets_minutes),
                    Some(why) => format!("A secret ({why}): not kept."),
                    None => "Not a secret: saved in the history.".into(),
                });
            }
        });
    }

    fn pasting(&mut self, ui: &mut Ui, c: &mut bool) {
        header(ui, "Shortcut & pasting", "How the popup opens and how klipp pastes into the app you came from.");
        let status_hotkey = self.status.hotkey.clone();
        let paste_ready = self.status.paste_ready;
        let h = &mut self.cfg.hotkey;
        card(ui, "Shortcut", |ui| {
            style::row(ui, "Preferred", |ui| *c |= style::shortcut_field(ui, "trigger", &mut h.trigger, 200.0));
            style::row(ui, "Fallback (X11)", |ui| *c |= style::shortcut_field(ui, "fallback", &mut h.fallback, 200.0));
            toggle(ui, "Register through the desktop portal (Wayland)", &mut h.use_portal, c);
            ui.caption(&if status_hotkey.is_empty() {
                "No shortcut is active. Bind the command `klipp toggle` to a key in the system settings.".to_string()
            } else {
                format!("Active: {status_hotkey}. Changes apply after klippd restarts; on KDE the key can also be changed in System Settings → Shortcuts.")
            });
        });
        let p = &mut self.cfg.paste;
        let f = &mut self.fields;
        card(ui, "Pasting", |ui| {
            toggle(ui, "Paste right away (off: only copy)", &mut p.auto_paste, c);
            let keys = [PasteKey::CtrlV, PasteKey::CtrlShiftV, PasteKey::ShiftInsert];
            let mut k = keys.iter().position(|x| *x == p.key).unwrap_or(0);
            style::segmented_row(ui, "Paste key", 360.0, |ui| {
                if ui.add(Segmented::new(&mut k, &["Ctrl+V", "Ctrl+Shift+V", "Shift+Insert"]).width(360.0)).changed() {
                    p.key = keys[k];
                    *c = true;
                }
            });
            let mut delay = p.delay_ms as f32;
            style::row(ui, "Wait before pasting", |ui| *c |= style::number(ui, "delay", &mut delay, 0.0..=2000.0, " ms"));
            p.delay_ms = delay.round() as u64;
            toggle(ui, "Also set the primary selection (middle click)", &mut p.set_primary, c);
            if !paste_ready {
                ui.caption("Pasting is off: klippd cannot open /dev/uinput. Run `sudo ./packaging/install.sh --permissions`.");
            }
        });
        card(ui, "Terminals", |ui| {
            ui.caption("These get Ctrl+Shift+V instead of Ctrl+V.");
            app_picker(ui, f, "terminals", &mut p.terminal_apps, c);
        });
    }

    fn about(&mut self, ui: &mut Ui) {
        ui.heading("About");
        ui.secondary("klipp, a clipboard history for Linux.");
        ui.space(6.0);
        let s = &self.status;
        card(ui, "Status", |ui| {
            let rows = [
                ("klipp", env!("CARGO_PKG_VERSION").to_string()),
                ("klippd", if s.version.is_empty() { "not running".into() } else { s.version.clone() }),
                ("Clipboard", s.backend.clone()),
                ("Clips", s.items.to_string()),
                ("On disk", format!("{:.1} MB", s.disk_bytes as f64 / 1e6)),
                ("Shortcut", if s.hotkey.is_empty() { "none".into() } else { s.hotkey.clone() }),
                ("Pasting", if s.paste_ready { "ready".into() } else { "copy only".into() }),
                ("Text in images", s.ocr.clone()),
            ];
            for (k, v) in rows {
                Row { icon: None, title: k }.show(ui, |ui| {
                    ui.secondary(&v);
                });
            }
            for p in &s.problems {
                ui.caption(&format!("⚠ {p}"));
            }
        });
        card(ui, "Files", |ui| {
            ui.caption(&format!("Settings: {}", klipp_core::paths::config_file().display()));
            ui.caption(&format!("History: {}", klipp_core::paths::data_dir().display()));
        });
    }

    fn plugin(&mut self, ui: &mut Ui, id: &'static str, c: &mut bool) {
        let Some(idx) = self.plugins.iter().position(|p| p.id() == id) else { return };
        let (title, desc) = (self.plugins[idx].title(), self.plugins[idx].description());
        ui.horizontal(|ui| {
            ui.heading(title);
            ui.horizontal_right(|ui| {
                if id != "history" {
                    let mut on = self.cfg.plugins.enabled(id);
                    if ui.add(Toggle::new(&mut on)).changed() {
                        self.cfg.plugins.set_enabled(id, on);
                        *c = true;
                    }
                }
            });
        });
        ui.secondary(desc);
        ui.space(6.0);
        let enabled = self.cfg.plugins.enabled(id);
        ui.add_enabled(enabled, |ui| {
            let (plugins, cfg) = (&mut self.plugins, &mut self.cfg);
            card(ui, "Options", |ui| {
                *c |= plugins[idx].settings(ui, cfg);
            });
            if id == "history" {
                self.history_extra(ui, c);
            }
        });
    }

    /// Storage, text in images, formats and rules: the clipboard plugin's other cards.
    fn history_extra(&mut self, ui: &mut Ui, c: &mut bool) {
        let (items, disk) = (self.status.items, self.status.disk_bytes);
        let h = &mut self.cfg.history;
        let mut clear = false;
        card(ui, "Storage", |ui| {
            ui.caption("Every clip is stored on disk with a search index. Only the newest are also kept in memory.");
            let mut max = h.max_items as f32;
            style::row(ui, "Clips kept (favorites not counted)", |ui| *c |= style::number(ui, "max", &mut max, 10.0..=100_000.0, ""));
            h.max_items = max.round() as usize;
            let mut mem = h.memory_items as i32;
            style::row(ui, "Newest clips kept in memory", |ui| *c |= style::stepper(ui, &mut mem, 0..=500).changed());
            h.memory_items = mem.max(0) as usize;
            let mut days = h.max_age_days as f32;
            style::row(ui, "Forget after (days, 0 = never)", |ui| *c |= style::number(ui, "days", &mut days, 0.0..=3650.0, " d"));
            h.max_age_days = days.round() as u32;
            toggle(ui, "Save images", &mut h.save_images, c);
            let mut mb = (h.max_image_bytes / (1024 * 1024)) as f32;
            style::row(ui, "Largest image", |ui| *c |= style::number(ui, "mb", &mut mb, 1.0..=200.0, " MB"));
            h.max_image_bytes = (mb.round() as usize).max(1) * 1024 * 1024;
            let mut kb = (h.max_text_bytes / 1024) as f32;
            style::row(ui, "Longest text", |ui| *c |= style::number(ui, "kb", &mut kb, 1.0..=65536.0, " KB"));
            h.max_text_bytes = (kb.round() as usize).max(1) * 1024;
            toggle(ui, "Pasting an old clip moves it to the top", &mut h.move_to_top_on_paste, c);
            toggle(ui, "Ignore whitespace-only text", &mut h.ignore_blank, c);
            ui.caption(&format!("{items} clips, {:.1} MB on disk.", disk as f64 / 1e6));
            clear = ui.add(Button::new("Clear history…").icon(Icon::Trash).tinted(Color::RED)).clicked();
        });
        if clear {
            self.fields.confirm_clear = true;
        }
        let o = &mut self.cfg.ocr;
        let installed = self.status.ocr_languages.clone();
        let ocr_status = self.status.ocr.clone();
        card(ui, "Text in images (OCR)", |ui| {
            toggle(ui, "Read text in copied images", &mut o.enabled, c);
            ui.caption("The text is searchable and can be pasted. Tesseract runs in the background at low priority.");
            if installed.is_empty() {
                match crate::onboarding::tesseract_install() {
                    Some(cmd) => ui.caption(&format!("Tesseract is not installed: sudo {}", cmd.join(" "))),
                    None => ui.caption("Tesseract is not installed: install the tesseract package."),
                };
            } else {
                ui.strong("Languages");
                ui.horizontal(|ui| {
                    for lang in &installed {
                        let mut on = o.languages.contains(lang);
                        if ui.checkbox(&mut on, lang).changed() {
                            o.languages.retain(|l| l != lang);
                            if on {
                                o.languages.push(lang.clone());
                            }
                            *c = true;
                        }
                    }
                });
                ui.caption("More languages come as packages, for example tesseract-ocr-swe (Debian, Ubuntu) or tesseract-langpack-swe (Fedora).");
            }
            style::row(ui, "Largest image for OCR", |ui| *c |= style::number(ui, "o.max_megapixels", &mut o.max_megapixels, 1.0..=200.0, " MP"));
            ui.caption(&format!("Status: {ocr_status}"));
        });
        let rule_ids: Vec<(String, String)> = self.cfg.rules.iter().filter(|r| r.enabled).map(|r| (r.id(), r.name.clone())).collect();
        let fmt = &mut self.cfg.formats;
        card(ui, "Paste formats", |ui| {
            ui.caption("Shift+Enter lists these. Drag a row to change the order; the switch shows or hides a format.");
            style::row(ui, "Between picked clips", |ui| *c |= ui.add(TextEdit::new(&mut fmt.separator).hint("\\n").width(120.0)).changed());
            ui.caption("Pick several clips with Ctrl+click or Shift+Up/Down; Enter pastes them with this between. \\n is a new line, \\t a tab.");
            // Built in formats and enabled rules, in the user's order.
            let mut all: Vec<(String, String, bool)> = BUILTINS.iter().map(|b| (b.id.to_string(), b.name.to_string(), b.default_visible)).collect();
            all.extend(rule_ids.iter().map(|(id, name)| (id.clone(), name.clone(), true)));
            let mut ordered: Vec<String> = fmt.ordered(all.iter().map(|a| a.0.as_str())).into_iter().map(String::from).collect();
            let fmt_cell = std::cell::RefCell::new(&mut *fmt);
            let changed_cell = std::cell::Cell::new(false);
            let moved = ui.reorder("formats-settings", &mut ordered, |ui, id| {
                let Some((_, name, default_visible)) = all.iter().find(|a| &a.0 == id) else { return };
                ui.horizontal(|ui| {
                    let mut f = fmt_cell.borrow_mut();
                    let mut vis = f.is_visible(id, *default_visible);
                    if ui.add(Toggle::new(&mut vis).scale(0.8)).changed() {
                        f.set_visible(id, vis);
                        changed_cell.set(true);
                    }
                    let ic = ui.layout_text(crate::picker::icon(id), &TextStyle::new(16.0).emoji());
                    let at = ui.alloc(vec2(26.0, ui.ctx.theme.control_height));
                    ui.painter().text(vec2(at.min.x + 4.0, at.center().y - ic.size.y * 0.5), &ic, Color::WHITE);
                    ui.label(name);
                    let about = crate::picker::about(id);
                    if !about.is_empty() {
                        let t = ui.surface.tertiary();
                        ui.text_with(about, TextStyle::new(ui.ctx.theme.caption), t);
                    }
                    ui.horizontal_right(|ui| {
                        let g = ui.surface.tertiary();
                        let r = ui.alloc(vec2(20.0, ui.ctx.theme.control_height));
                        for k in 0..3 {
                            let y = r.center().y - 5.0 + k as f32 * 5.0;
                            ui.painter().line(vec2(r.min.x + 3.0, y), vec2(r.max.x - 3.0, y), 1.5, g);
                        }
                    });
                });
            });
            if moved {
                fmt_cell.borrow_mut().order = ordered.clone();
                changed_cell.set(true);
            }
            *c |= changed_cell.get();
        });
        let rules_list = &mut self.cfg.rules;
        let test = &mut self.fields.rule_test;
        card(ui, "Own rules (regex)", |ui| {
            ui.caption("A rule replaces every match; $1 or ${name} insert capture groups. Rules appear among the formats. Each run stops after 250 ms.");
            let w = ui.available_width();
            ui.add(TextEdit::new(test).hint("Test text").width(w));
            let mut remove = None;
            for (i, r) in rules_list.iter_mut().enumerate() {
                ui.scope_id(Id::new(("rule", i)), |ui| {
                    ui.separator();
                    ui.horizontal(|ui| {
                        *c |= ui.add(Toggle::new(&mut r.enabled).scale(0.8)).changed();
                        *c |= ui.add(TextEdit::new(&mut r.name).hint("Name").width(240.0)).changed();
                        ui.horizontal_right(|ui| {
                            if ui.add(Button::icon_only(Icon::Trash).plain().small()).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                    let w = ui.available_width();
                    *c |= ui.add(TextEdit::new(&mut r.pattern).hint("Pattern").width(w)).changed();
                    *c |= ui.add(TextEdit::new(&mut r.replacement).hint("Replacement").width(w)).changed();
                    if let Err(e) = rules::validate(&r.pattern) {
                        ui.caption(&format!("Invalid: {}", e.lines().last().unwrap_or(&e)));
                    } else if !test.is_empty() {
                        ui.caption(&match rules::apply(r, test, rules::DEFAULT_TIMEOUT) {
                            Ok(s) => format!("→ {}", style::clamp_text(&s, 2, 80)),
                            Err(e) => format!("→ {e}"),
                        });
                    }
                });
            }
            if let Some(i) = remove {
                rules_list.remove(i);
                *c = true;
            }
            if ui.add(Button::new("Add rule").icon(Icon::Plus)).clicked() {
                rules_list.push(Rule { name: format!("Rule {}", rules_list.len() + 1), pattern: String::new(), replacement: String::new(), enabled: true });
                *c = true;
            }
        });
    }
}

fn spawn(args: &[&str]) {
    let exe = std::env::current_exe().unwrap_or_else(|_| "klipp".into());
    let _ = std::process::Command::new(exe).args(args).spawn();
}

/// Page title and what the page is about.
fn header(ui: &mut Ui, title: &str, detail: &str) {
    ui.heading(title);
    ui.secondary(detail);
    ui.space(6.0);
}

/// Shows a value for a tooltip: on/off, numbers without trailing zeros, names in words.
fn describe(title: &str, debug: String) -> String {
    let v = debug.trim_matches('"').to_string();
    match title {
        "Longest text" => return format!("{} KB", v.parse::<usize>().unwrap_or(0) / 1024),
        "Largest image" => return format!("{} MB", v.parse::<usize>().unwrap_or(0) / (1024 * 1024)),
        "Wait before pasting" => return format!("{v} ms"),
        "Keep keys and tokens for" => return format!("{v} min"),
        "Width" | "Height" | "Corner radius" | "Text size" | "Cell size" => return format!("{} pt", v.trim_end_matches(".0")),
        _ => {}
    }
    match v.as_str() {
        "true" => "on".into(),
        "false" => "off".into(),
        _ if v.ends_with(".0") => v.trim_end_matches(".0").into(),
        _ if v.chars().next().is_some_and(char::is_uppercase) && !v.contains(' ') => {
            // Enum names: CtrlShiftV -> Ctrl Shift V
            let mut out = String::new();
            for (i, ch) in v.chars().enumerate() {
                if i > 0 && ch.is_uppercase() {
                    out.push(' ');
                }
                out.push(ch);
            }
            out
        }
        _ if v.is_empty() => "empty".into(),
        _ => v,
    }
}

/// Settings that can be reset one by one, by row title.
macro_rules! fields {
    ($($title:literal => $($path:ident).+;)*) => {
        /// Whether the setting is at its default, and the default described.
        fn field(c: &Config, d: &Config, title: &str) -> Option<(bool, String)> {
            match title {
                $($title => Some((c.$($path).+ == d.$($path).+, describe(title, format!("{:?}", d.$($path).+)))),)*
                _ => None,
            }
        }
        fn reset_field(c: &mut Config, d: &Config, title: &str) {
            match title {
                $($title => c.$($path).+ = d.$($path).+.clone(),)*
                _ => {}
            }
        }
    };
}

fields! {
    "Animation speed" => ui.animation_speed;
    "Open at the mouse pointer" => ui.follow_mouse;
    "Close when focus moves away" => ui.close_on_blur;
    "Close instantly" => ui.instant_close;
    "Icon in the system tray" => ui.tray_icon;
    "Tab shown first" => plugins.start_tab;
    "Light or dark" => ui.theme;
    "Accent" => ui.accent;
    "Increased contrast" => ui.high_contrast;
    "Rounded, translucent window" => ui.window_glass;
    "Corner radius" => ui.corner_radius;
    "Window opacity" => ui.window_opacity;
    "Glass tint of controls" => ui.frost;
    "Text size" => ui.font_size;
    "Width" => ui.width;
    "Height" => ui.height;
    "Show the app a clip came from" => ui.show_source_app;
    "Show how long ago" => ui.show_times;
    "Show how often a clip was pasted" => ui.show_use_count;
    "Clips a password manager marks as secret" => privacy.respect_password_hints;
    "Text that looks like a key or token" => privacy.filter_patterns;
    "Single random-looking words" => privacy.entropy_check;
    "Keep secrets in memory for" => privacy.keep_secrets_minutes;
    "Preferred" => hotkey.trigger;
    "Fallback (X11)" => hotkey.fallback;
    "Register through the desktop portal (Wayland)" => hotkey.use_portal;
    "Paste right away (off: only copy)" => paste.auto_paste;
    "Paste key" => paste.key;
    "Wait before pasting" => paste.delay_ms;
    "Also set the primary selection (middle click)" => paste.set_primary;
    "Between picked clips" => formats.separator;
    "Clips kept (favorites not counted)" => history.max_items;
    "Newest clips kept in memory" => history.memory_items;
    "Forget after (days, 0 = never)" => history.max_age_days;
    "Save images" => history.save_images;
    "Largest image" => history.max_image_bytes;
    "Longest text" => history.max_text_bytes;
    "Pasting an old clip moves it to the top" => history.move_to_top_on_paste;
    "Ignore whitespace-only text" => history.ignore_blank;
    "Read text in copied images" => ocr.enabled;
    "Images whose text looks like a key or token" => ocr.filter_secrets;
    "Largest image for OCR" => ocr.max_megapixels;
    "Image thumbnails" => plugins.history.thumbnails;
    "Fuzzy search" => plugins.history.fuzzy_search;
    "Templates in search results" => plugins.history.include_templates;
    "Preview lines" => plugins.history.preview_lines;
    "Also show them in the clipboard tab" => plugins.favorites.show_in_history;
    "Search prefix" => plugins.templates.prefix;
    "Skin tone" => plugins.emoji.skin_tone;
    "Cell size" => plugins.emoji.cell_size;
    "Show recently used first" => plugins.emoji.recents;
    "Recent emoji kept" => plugins.emoji.recent_max;
    "Provider" => plugins.gifs.provider;
    "Content rating" => plugins.gifs.rating;
    "Locale" => plugins.gifs.locale;
    "Paste as" => plugins.gifs.paste_as;
    "Results per page" => plugins.gifs.limit;
    "Play the selected GIF" => plugins.gifs.autoplay;
}

thread_local! {
    /// Cards drawn this frame: title, title row, and the range of setting
    /// rows (from `style::rows_len`) inside, for their Reset button.
    static CARDS: std::cell::RefCell<Vec<(String, Rect, std::ops::Range<usize>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A titled group of settings on a card.
fn card(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui)) {
    ui.scope_id(Id::new(("card", title)), |ui| {
        ui.space(6.0);
        let first = style::rows_len();
        let head = Rect::from_min_size(ui.next_pos(), vec2(ui.available_width(), 22.0));
        let c = ui.surface.secondary();
        ui.text_with(title, TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold), c);
        ui.card(f);
        let last = style::rows_len();
        CARDS.with(|cs| cs.borrow_mut().push((title.to_string(), head, first..last)));
    });
}

fn toggle(ui: &mut Ui, title: &str, v: &mut bool, changed: &mut bool) {
    style::row(ui, title, |ui| *changed |= ui.add(Toggle::new(v)).changed());
}

/// The apps in `list` as chips with a remove mark, and a chooser listing
/// installed apps: suggestions first (terminals, or password managers for
/// the ignored list), then everything, with a search field.
fn app_picker(ui: &mut Ui, f: &mut Fields, kind: &'static str, list: &mut Vec<String>, changed: &mut bool) {
    let apps = crate::apps::installed();
    let name_of = |key: &str| apps.iter().find(|a| a.key == key.to_lowercase()).map_or_else(|| key.to_string(), |a| a.name.clone());
    // Chips, flowing over lines.
    let w = ui.available_width();
    let st = TextStyle::new(ui.ctx.theme.body - 1.0);
    let labels: Vec<_> = list.iter().map(|k| ui.layout_text(&name_of(k), &st)).collect();
    let (ch, gap) = (28.0, 6.0);
    let mut pos = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    for l in &labels {
        let cw = l.size.x + 40.0;
        if x > 0.0 && x + cw > w {
            x = 0.0;
            y += ch + gap;
        }
        pos.push((x, y, cw));
        x += cw + gap;
    }
    let height = if list.is_empty() { 0.0 } else { y + ch };
    let area = ui.alloc(vec2(w, height));
    let mut remove = None;
    for (i, ((x, y, cw), l)) in pos.iter().zip(&labels).enumerate() {
        let r = Rect::from_min_size(area.min + vec2(*x, *y), vec2(*cw, ch));
        let fill = ui.surface.fill();
        let fg = ui.surface.text();
        ui.painter().fill(r, Corner::Capsule, fill);
        ui.painter().text(vec2(r.min.x + 12.0, r.center().y - l.size.y * 0.5), l, fg);
        let xr = Rect::from_center_size(vec2(r.max.x - 15.0, r.center().y), vec2(20.0, 20.0));
        let xb = ui.interact(ui.make_id((kind, "chip-x", i)), xr, Sense::Click);
        let xc = if xb.hovered { Color::RED } else { ui.surface.tertiary() };
        ui.painter().icon(xr.center(), 11.0, Icon::Close, xc);
        if xb.hovered {
            tooltip(ui.ctx, xb.id, xr, &format!("Remove {} ({})", name_of(&list[i]), list[i]));
        }
        if xb.clicked() {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        list.remove(i);
        *changed = true;
    }
    if list.is_empty() {
        ui.caption("None yet.");
    }
    let open = f.picker == Some(kind);
    ui.horizontal(|ui| {
        let label = if open { "Done" } else { "Choose apps…" };
        if ui.add(Button::new(label).icon(if open { Icon::Check } else { Icon::Plus }).plain()).clicked() {
            f.picker = if open { None } else { Some(kind) };
            f.app_search.clear();
        }
    });
    if !open {
        return;
    }
    let w = ui.available_width();
    ui.add(TextEdit::new(&mut f.app_search).hint("Search apps, or type a window class to add").width(w));
    let q = f.app_search.trim().to_lowercase();
    let suggested = |a: &crate::apps::App| if kind == "terminals" { a.terminal } else { a.password_manager };
    let matches = |a: &crate::apps::App| q.is_empty() || a.name.to_lowercase().contains(&q) || a.key.contains(&q);
    let mut toggle_key: Option<(String, bool)> = None;
    ScrollArea::new().id(if kind == "terminals" { "app-picker-terminals" } else { "app-picker-ignored" }).gutter(12.0).height(260.0).show(ui, |ui| {
        let mut section = |ui: &mut Ui, title: &str, items: Vec<&crate::apps::App>| {
            if items.is_empty() {
                return;
            }
            ui.caption(title);
            for a in items {
                let mut on = list.iter().any(|k| a.key.contains(&k.to_lowercase()) || k.to_lowercase() == a.key);
                ui.scope_id(Id::new((kind, "app", &a.key)), |ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut on, &a.name).changed() {
                            toggle_key = Some((a.key.clone(), on));
                        }
                        let t = ui.surface.tertiary();
                        ui.text_with(&a.key, TextStyle::new(ui.ctx.theme.caption).mono(), t);
                    });
                });
            }
            ui.space(6.0);
        };
        section(ui, if kind == "terminals" { "FOUND ON THIS COMPUTER: TERMINALS" } else { "FOUND ON THIS COMPUTER: PASSWORD MANAGERS" }, apps.iter().filter(|a| suggested(a) && matches(a)).collect());
        section(ui, "ALL APPS", apps.iter().filter(|a| !suggested(a) && matches(a)).collect());
    });
    // A name that is no installed app: add it as typed.
    if !q.is_empty() && !list.iter().any(|k| k.to_lowercase() == q) {
        ui.horizontal(|ui| {
            if ui.add(Button::new(&format!("Add \"{q}\" as typed")).icon(Icon::Plus).plain()).clicked() {
                toggle_key = Some((q.clone(), true));
            }
        });
    }
    if let Some((key, on)) = toggle_key {
        list.retain(|k| k.to_lowercase() != key && !key.contains(&k.to_lowercase()));
        if on {
            list.push(key);
        }
        *changed = true;
    }
}

impl App for SettingsApp {
    fn setup(&mut self, ctx: &mut Context) {
        if let (Some(listener), Some(waker)) = (self.single.take(), ctx.waker.clone()) {
            std::thread::spawn(move || {
                for conn in listener.incoming().flatten() {
                    drop(conn);
                    waker.show();
                }
            });
        }
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        use rust_glass::context::HostCmd;
        use rust_glass::input::Key;
        style::apply(ctx, &self.cfg, self.dark);
        ctx.theme.spacing = 8.0;
        let body = style::Body { glass: self.cfg.ui.window_glass, radius: if self.cfg.ui.window_glass { RADIUS } else { 0.0 }, opacity: style::no_blur_floor(self.cfg.ui.window_opacity.max(0.82)), look: self.cfg.ui.look.clone() };
        style::backdrop(ctx, &body);
        let close_key = !self.fields.confirm_clear && !style::recording(ctx) && ctx.input.take_key(Key::Escape);
        if close_key || (ctx.input.modifiers.command && ctx.input.take_key(Key::Char('w'))) {
            self.save();
            ctx.host.push(HostCmd::Close);
        }
        let s = ctx.screen;
        // Borderless: drag by the top strip, close with the button, resize
        // from the bottom right corner.
        let mut close = false;
        style::chrome(ctx, true);
        let content_x = SIDE.x + SIDE.y + 28.0;
        style::title_handle(ctx, (content_x + s.max.x) * 0.5);
        // A grip in the bottom right corner shows the window can be resized.
        let grip = Rect::from_min_size(s.max - vec2(24.0, 24.0), vec2(18.0, 18.0));
        region(ctx, "grip", grip, |ui| {
            let tc = ui.surface.tertiary();
            for k in 0..3 {
                let o = 5.0 + k as f32 * 4.5;
                ui.painter().line(grip.max - vec2(o, 2.0), grip.max - vec2(2.0, o), 1.4, tc);
            }
        });
        let changed_quick = {
            let mut q = false;
            let side = rect(SIDE.x, SIDE.x, SIDE.y, s.height() - 2.0 * SIDE.x);
            self.sidebar(ctx, side, &mut q);
            q
        };
        let content = Rect { min: vec2(content_x, style::TITLE_BAND + 6.0), max: vec2(s.max.x - 10.0, s.max.y - 26.0) };
        let changed = region(ctx, ("settings", format!("{:?}", self.page)), content, |ui| self.content(ui));
        if changed || changed_quick {
            self.dirty = true;
        }

        // Close button in the window's top right corner.
        let cr = Rect::from_center_size(vec2(s.max.x - 30.0, 30.0), vec2(28.0, 28.0));
        region(ctx, "close", cr, |ui| {
            let b = ui.interact(ui.make_id("close"), cr, Sense::Click);
            let fill = if b.hovered { Color::RED.alpha(0.85) } else { ui.surface.fill() };
            ui.painter().fill(cr, Corner::Capsule, fill);
            let ic = if b.hovered { Color::WHITE } else { ui.surface.secondary() };
            ui.painter().icon(cr.center(), 13.0, Icon::Close, ic);
            if b.hovered {
                tooltip(ui.ctx, b.id, cr, "Close (Esc)");
            }
            close |= b.clicked();
        });
        if close {
            self.save();
            ctx.host.push(HostCmd::Close);
        }
        let mut open = self.fields.confirm_clear;
        let picked = alert(ctx, Id::new("confirm-clear"), &mut open, "Clear the history?", "Favorites are kept. This cannot be undone.", &["Cancel", "Clear"]);
        self.fields.confirm_clear = open;
        // After a card was reset: Undo, for a while.
        if let Some((before, at)) = &self.fields.undo {
            if ctx.time - at < 8.0 {
                let bar = Rect::from_center_size(vec2((252.0 + s.max.x) * 0.5, s.max.y - 44.0), vec2(320.0, 48.0));
                let mut undo = false;
                Panel::new("undo-bar", bar).corner(Corner::Capsule).padding(8.0).order(Order::Popup).show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.space(8.0);
                        ui.label("Settings reset");
                        ui.horizontal_right(|ui| undo = ui.add(Button::new("Undo").icon(Icon::Reset)).clicked());
                    });
                });
                if undo {
                    self.cfg = before.clone();
                    self.fields.undo = None;
                    self.fields.ignored = None;
                    self.fields.terminals = None;
                    self.dirty = true;
                } else {
                    ctx.request_repaint();
                }
            } else {
                self.fields.undo = None;
            }
        }
        if picked == Some(1) && !self.offline {
            let _ = ipc::send_with_timeout(&Request::Clear { keep_pinned: true }, Duration::from_secs(3));
            self.status = status();
            ctx.toast(Some(Icon::Trash), "History cleared");
        }
        // Save shortly after the last change.
        if self.dirty {
            if self.dirty_at <= 0.0 {
                self.dirty_at = ctx.time;
            }
            if ctx.time - self.dirty_at > 0.6 {
                self.dirty_at = 0.0;
                self.save();
            } else {
                ctx.request_repaint();
            }
        }
    }
}

impl Drop for SettingsApp {
    fn drop(&mut self) {
        if !self.offline {
            let _ = std::fs::remove_file(klipp_core::paths::settings_socket());
        }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_glass::headless::Headless;
    use rust_glass::input::Event;

    /// Typing into a number field changes the setting. Needs a GPU, so it
    /// runs only on request: `cargo test -p klipp -- --ignored number_field`.
    #[test]
    #[ignore]
    fn number_field_takes_typing() {
        let mut app = SettingsApp::new(Config::default(), Status::default(), Page::Plugin("history")).offline();
        let mut hl = Headless::new(960, 680, 1.0).unwrap();
        app.setup(&mut hl.ctx);
        hl.settle(&mut app, 1.0);
        // Find the "Forget after" row and click its field near the right edge.
        let (_, top, _) = app.last_rows.iter().find(|r| r.0.starts_with("Forget after")).cloned().expect("row drawn");
        let field = vec2(960.0 - 28.0 - 34.0 - 46.0, top.y + 20.0);
        for ev in [vec![Event::PointerMoved(field)], vec![Event::PointerDown], vec![Event::PointerUp]] {
            hl.step(&mut app, 1.0 / 60.0, &ev);
        }
        // Select all, type 30, then click somewhere empty to leave the field.
        hl.step(&mut app, 1.0 / 60.0, &[Event::Modifiers(rust_glass::input::Modifiers { command: true, ctrl: true, ..Default::default() }), Event::Key(rust_glass::input::Key::Char('a'))]);
        hl.step(&mut app, 1.0 / 60.0, &[Event::Modifiers(Default::default()), Event::Text("30".into())]);
        for ev in [vec![Event::PointerMoved(vec2(600.0, 8.0))], vec![Event::PointerDown], vec![Event::PointerUp]] {
            hl.step(&mut app, 1.0 / 60.0, &ev);
        }
        hl.settle(&mut app, 0.2);
        assert_eq!(app.cfg.history.max_age_days, 30);
    }
}

/// The themes as small pictures in the current mode, three or four to a
/// row. Choosing one also sets its accent.
fn theme_grid(ui: &mut Ui, u: &mut klipp_core::config::Ui, dark: bool) -> bool {
    use crate::themes::THEMES;
    let mut changed = false;
    let w = ui.available_width();
    let cols = if w > 560.0 { 4 } else { 3 };
    let gap = 12.0;
    let cell_w = ((w - gap * (cols - 1) as f32) / cols as f32).floor();
    let pic_h = (cell_w * 0.62).round();
    let label_h = 24.0;
    for row in THEMES.chunks(cols) {
        let r = ui.alloc(vec2(w, pic_h + label_h));
        for (k, t) in row.iter().enumerate() {
            let cell = Rect::from_min_size(vec2(r.min.x + k as f32 * (cell_w + gap), r.min.y), vec2(cell_w, pic_h + label_h));
            let pic = Rect::from_min_size(cell.min, vec2(cell_w, pic_h));
            let resp = ui.interact(ui.make_id(("theme", t.id)), cell, Sense::Click);
            let chosen = u.look == t.id;
            {
                let mut p = ui.painter();
                crate::themes::swatch(&mut p, pic, t, dark);
                // A sample selection row, in the theme's accent.
                let a = style::accent(t.accent);
                let row_r = Rect::from_min_size(vec2(pic.min.x + 10.0, pic.max.y - 26.0), vec2(cell_w - 20.0, 16.0));
                p.fill(row_r, Corner::Radius(5.0), a.alpha(0.35));
                p.stroke(row_r, Corner::Radius(5.0), 1.0, a.alpha(0.8));
                let ring = if chosen { 2.5 } else if resp.hovered { 1.5 } else { 1.0 };
                let rc = if chosen { a } else if dark { Color::white(if resp.hovered { 0.35 } else { 0.14 }) } else { Color::black(if resp.hovered { 0.25 } else { 0.10 }) };
                p.stroke(pic.expand(if chosen { 2.0 } else { 0.0 }), Corner::Radius(if chosen { 12.0 } else { 10.0 }), ring, rc);
            }
            let name = ui.layout_text(t.name, &TextStyle::new(ui.ctx.theme.body - 1.0).weight(if chosen { Weight::Semibold } else { Weight::Regular }));
            let fg = if chosen { ui.surface.text() } else { ui.surface.secondary() };
            ui.painter().text(vec2(pic.min.x + 2.0, pic.max.y + 5.0), &name, fg);
            if resp.hovered {
                tooltip(ui.ctx, resp.id, cell, t.about);
                ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
            }
            if resp.clicked && !chosen {
                u.look = t.id.to_string();
                u.accent = t.accent.to_string();
                changed = true;
            }
        }
        ui.space(4.0);
    }
    changed
}
