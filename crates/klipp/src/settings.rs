//! The settings window: a sidebar with General pages and one page per
//! plugin, and the settings as cards on the right. Every field of the
//! configuration can be changed here. Changes are saved shortly after they
//! are made and the daemon is told to reload.

use std::time::Duration;

use klipp_core::config::{Config, PasteKey, Performance, ThemeMode};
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
        "emoji" => Icon::Smile,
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
}

/// Corner radius of the settings window.
const RADIUS: f32 = 22.0;

fn status() -> Status {
    match ipc::send(&Request::Status) {
        Ok(Reply::Status(s)) => s,
        _ => Status::default(),
    }
}

pub fn run(page: Page) -> Result<(), String> {
    let cfg = Config::load();
    let options = Options {
        title: "klipp settings".into(),
        size: (960.0, 680.0),
        min_size: (760.0, 500.0),
        vsync: true,
        low_power: cfg.ui.low_power_gpu,
        decorations: false,
        always_on_top: false,
        resizable: true,
        app_id: Some("klipp-settings".into()),
        transparent: cfg.ui.window_glass,
        blur_behind: cfg.ui.window_glass.then_some(RADIUS),
        start_hidden: false,
        position: None,
    };
    rust_glass::run(options, SettingsApp::new(cfg, status(), page))
}

impl SettingsApp {
    pub fn new(cfg: Config, status: Status, page: Page) -> SettingsApp {
        SettingsApp { dark: style::is_dark(&cfg), cfg, plugins: plugins::all(), status, page, fields: Fields::default(), dirty: false, dirty_at: 0.0, offline: false }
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
        let order = self.cfg.plugins.ordered();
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
        let page = self.page;
        ScrollArea::new().id("settings-page").fade(10.0, 18.0).show(ui, |ui| {
            ui.spacing = 10.0;
            match page {
                Page::General => self.general(ui, &mut c),
                Page::Appearance => self.appearance(ui, &mut c),
                Page::Privacy => self.privacy(ui, &mut c),
                Page::Pasting => self.pasting(ui, &mut c),
                Page::About => self.about(ui),
                Page::Plugin(id) => self.plugin(ui, id, &mut c),
            }
            if page != Page::About {
                ui.space(10.0);
                if ui.add(Button::new("Reset this page to defaults").icon(Icon::Backward).plain()).tip(ui, "Your own content stays: templates, rules, patterns you added and API keys.").clicked() {
                    self.reset(page);
                    self.fields.ignored = None;
                    self.fields.terminals = None;
                    c = true;
                }
            }
            ui.space(40.0);
        });
        c
    }

    /// Restores the defaults of one page; the user's own content stays.
    fn reset(&mut self, page: Page) {
        let d = Config::default();
        let cfg = &mut self.cfg;
        match page {
            Page::General => {
                cfg.ui.performance = d.ui.performance;
                cfg.ui.animation_speed = d.ui.animation_speed;
                cfg.ui.low_power_gpu = d.ui.low_power_gpu;
                cfg.ui.follow_mouse = d.ui.follow_mouse;
                cfg.ui.close_on_blur = d.ui.close_on_blur;
                cfg.ui.tray_icon = d.ui.tray_icon;
                cfg.plugins.order = d.plugins.order;
                cfg.plugins.start_tab = d.plugins.start_tab;
            }
            Page::Appearance => {
                let keep = (cfg.ui.performance, cfg.ui.animation_speed, cfg.ui.low_power_gpu, cfg.ui.follow_mouse, cfg.ui.close_on_blur, cfg.ui.tray_icon);
                cfg.ui = d.ui;
                (cfg.ui.performance, cfg.ui.animation_speed, cfg.ui.low_power_gpu, cfg.ui.follow_mouse, cfg.ui.close_on_blur, cfg.ui.tray_icon) = keep;
            }
            Page::Privacy => {
                let own: Vec<_> = cfg.privacy.patterns.iter().filter(|p| !d.privacy.patterns.iter().any(|q| q.name == p.name)).cloned().collect();
                let apps = cfg.privacy.ignored_apps.clone();
                cfg.privacy = d.privacy;
                cfg.privacy.patterns.extend(own);
                for a in apps {
                    if !cfg.privacy.ignored_apps.contains(&a) {
                        cfg.privacy.ignored_apps.push(a);
                    }
                }
            }
            Page::Pasting => {
                cfg.hotkey = d.hotkey;
                let terms = cfg.paste.terminal_apps.clone();
                cfg.paste = d.paste;
                for t in terms {
                    if !cfg.paste.terminal_apps.contains(&t) {
                        cfg.paste.terminal_apps.push(t);
                    }
                }
            }
            Page::About => {}
            Page::Plugin(id) => match id {
                "history" => {
                    cfg.plugins.history = d.plugins.history;
                    cfg.history = d.history;
                    let langs = cfg.ocr.languages.clone();
                    cfg.ocr = d.ocr;
                    cfg.ocr.languages = langs;
                    cfg.formats = d.formats;
                }
                "favorites" => cfg.plugins.favorites = d.plugins.favorites,
                "templates" => cfg.plugins.templates.prefix = d.plugins.templates.prefix,
                "emoji" => {
                    let recent = std::mem::take(&mut cfg.plugins.emoji.recent);
                    cfg.plugins.emoji = d.plugins.emoji;
                    cfg.plugins.emoji.recent = recent;
                }
                _ => {
                    let g = &mut cfg.plugins.gifs;
                    let (key, url, id) = (std::mem::take(&mut g.api_key), std::mem::take(&mut g.base_url), std::mem::take(&mut g.customer_id));
                    *g = d.plugins.gifs;
                    (g.api_key, g.base_url, g.customer_id) = (key, url, id);
                }
            },
        }
    }

    fn general(&mut self, ui: &mut Ui, c: &mut bool) {
        header(ui, "General", "How klipp starts and behaves. Each plugin has its own page in the sidebar.");
        let u = &mut self.cfg.ui;
        card(ui, "Performance", |ui| {
            let modes = [Performance::Fast, Performance::Balanced, Performance::Pretty];
            let mut mode = modes.iter().position(|m| *m == u.performance).unwrap_or(1);
            style::segmented_row(ui, "Mode", 300.0, |ui| {
                if ui.add(Segmented::new(&mut mode, &["Fast", "Balanced", "Pretty"]).width(300.0)).changed() {
                    u.performance = modes[mode];
                    *c = true;
                }
            });
            ui.caption(match u.performance {
                Performance::Fast => "Opens in about 30 ms: the popup stays loaded in the background. Short animations. Uses memory while hidden (mostly the GPU driver).",
                Performance::Balanced => "Opens in about 0.2 s: started on each use and gone afterwards. Quick animations.",
                Performance::Pretty => "Opens in about 0.2 s, with liquid animations and a short opening animation.",
            });
            style::row(ui, "Animation speed", |ui| *c |= ui.add(Slider::new(&mut u.animation_speed, 0.5..=3.0).width(180.0)).changed());
            toggle(ui, "Prefer the integrated GPU", &mut u.low_power_gpu, c);
        });
        card(ui, "Window", |ui| {
            toggle(ui, "Open at the mouse pointer", &mut u.follow_mouse, c);
            toggle(ui, "Close when focus moves away", &mut u.close_on_blur, c);
            toggle(ui, "Icon in the system tray", &mut u.tray_icon, c);
            ui.caption("The tray icon appears or disappears after klippd restarts.");
        });
        let order = self.cfg.plugins.ordered();
        let plugins = &self.plugins;
        let pcfg = &mut self.cfg.plugins;
        card(ui, "Tabs", |ui| {
            ui.caption("Order of the tabs in the popup. Turn plugins on or off on their own pages.");
            let mut new_order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
            for (pos, id) in order.iter().enumerate() {
                let Some(p) = plugins.iter().find(|p| p.id() == *id) else { continue };
                ui.scope_id(Id::new(("tab-order", *id)), |ui| {
                    ui.horizontal(|ui| {
                        let col = if pcfg.enabled(id) { ui.surface.text() } else { ui.surface.tertiary() };
                        let off = if pcfg.enabled(id) { "" } else { "  (off)" };
                        ui.text_with(&format!("{}.  {}{off}", pos + 1, p.title()), TextStyle::new(ui.ctx.theme.body), col);
                        ui.horizontal_right(|ui| {
                            if pos + 1 < order.len() && ui.add(Button::icon_only(Icon::ChevronDown).plain().small()).clicked() {
                                new_order.swap(pos, pos + 1);
                                *c = true;
                            }
                            if pos > 0 && ui.add(Button::icon_only(Icon::ChevronUp).plain().small()).clicked() {
                                new_order.swap(pos, pos - 1);
                                *c = true;
                            }
                        });
                    });
                });
            }
            if new_order != pcfg.order {
                pcfg.order = new_order;
            }
            let ids: Vec<&str> = order.iter().copied().filter(|id| pcfg.enabled(id)).collect();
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
        card(ui, "Colors", |ui| {
            let themes = [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark];
            let mut t = themes.iter().position(|x| *x == u.theme).unwrap_or(0);
            style::segmented_row(ui, "Theme", 260.0, |ui| {
                if ui.add(Segmented::new(&mut t, &["System", "Light", "Dark"]).width(260.0)).changed() {
                    u.theme = themes[t];
                    *c = true;
                }
            });
            style::row(ui, "Accent", |ui| {
                for (name, col) in ACCENTS {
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
            ui.caption("On KDE Plasma the desktop behind the window is blurred.");
        });
        card(ui, "Size and text", |ui| {
            style::row(ui, "Text size", |ui| *c |= ui.add(Slider::new(&mut u.font_size, 11.0..=20.0).step(1.0).width(180.0)).changed());
            style::row(ui, "Width", |ui| *c |= ui.add(DragValue::new(&mut u.width).range(320.0..=1200.0).speed(2.0).decimals(0).suffix(" pt")).changed());
            style::row(ui, "Height", |ui| *c |= ui.add(DragValue::new(&mut u.height).range(360.0..=1400.0).speed(2.0).decimals(0).suffix(" pt")).changed());
            toggle(ui, "Show the app a clip came from", &mut u.show_source_app, c);
            toggle(ui, "Show how long ago", &mut u.show_times, c);
            ui.caption("Size applies the next time the popup opens.");
        });
    }

    fn privacy(&mut self, ui: &mut Ui, c: &mut bool) {
        header(ui, "Privacy", "Passwords and keys never reach the history: password manager flags, ignored apps, patterns, and text found in images.");
        let p = &mut self.cfg.privacy;
        let f = &mut self.fields;
        card(ui, "Password managers", |ui| {
            toggle(ui, "Skip clips flagged by password managers", &mut p.respect_password_hints, c);
            ui.caption("KeePassXC, Bitwarden and KDE apps mark secrets with x-kde-passwordManagerHint; such clips are never read.");
        });
        card(ui, "Ignored apps", |ui| {
            ui.caption("One per line. Matches the window class or app id, ignoring case.");
            list_editor(ui, &mut f.ignored, &mut p.ignored_apps, "keepassxc", c);
        });
        card(ui, "Patterns", |ui| {
            toggle(ui, "Skip text that looks like keys and tokens", &mut p.filter_patterns, c);
            toggle(ui, "Skip single random-looking tokens", &mut p.entropy_check, c);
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
                    Some(why) => format!("Would be skipped: {why}"),
                    None => "Would be saved.".into(),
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
            style::row(ui, "Preferred", |ui| *c |= ui.add(TextEdit::new(&mut h.trigger).width(150.0)).changed());
            style::row(ui, "Fallback (X11)", |ui| *c |= ui.add(TextEdit::new(&mut h.fallback).width(150.0)).changed());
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
            style::row(ui, "Wait before pasting", |ui| *c |= ui.add(DragValue::new(&mut delay).range(0.0..=2000.0).speed(5.0).decimals(0).suffix(" ms")).changed());
            p.delay_ms = delay.round() as u64;
            toggle(ui, "Also set the primary selection (middle click)", &mut p.set_primary, c);
            if !paste_ready {
                ui.caption("Pasting is off: klippd cannot open /dev/uinput. Run `sudo ./packaging/install.sh --permissions`.");
            }
        });
        card(ui, "Terminals", |ui| {
            ui.caption("These get Ctrl+Shift+V. One per line, matched against the window class.");
            list_editor(ui, &mut f.terminals, &mut p.terminal_apps, "konsole", c);
        });
    }

    fn about(&mut self, ui: &mut Ui) {
        header(ui, "About", "klipp, a clipboard history for Linux.");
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
            if id != "history" {
                ui.horizontal_right(|ui| {
                    let mut on = self.cfg.plugins.enabled(id);
                    if ui.add(Toggle::new(&mut on)).changed() {
                        self.cfg.plugins.set_enabled(id, on);
                        *c = true;
                    }
                });
            }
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
            style::row(ui, "Clips kept (favorites not counted)", |ui| *c |= ui.add(DragValue::new(&mut max).range(10.0..=100_000.0).speed(10.0).decimals(0)).changed());
            h.max_items = max.round() as usize;
            let mut mem = h.memory_items as i32;
            style::row(ui, "Newest clips kept in memory", |ui| *c |= style::stepper(ui, &mut mem, 0..=500).changed());
            h.memory_items = mem.max(0) as usize;
            let mut days = h.max_age_days as f32;
            style::row(ui, "Forget after (days, 0 = never)", |ui| *c |= ui.add(DragValue::new(&mut days).range(0.0..=3650.0).speed(0.5).decimals(0).suffix(" d")).changed());
            h.max_age_days = days.round() as u32;
            toggle(ui, "Save images", &mut h.save_images, c);
            let mut mb = (h.max_image_bytes / (1024 * 1024)) as f32;
            style::row(ui, "Largest image", |ui| *c |= ui.add(DragValue::new(&mut mb).range(1.0..=200.0).decimals(0).suffix(" MB")).changed());
            h.max_image_bytes = (mb.round() as usize).max(1) * 1024 * 1024;
            let mut kb = (h.max_text_bytes / 1024) as f32;
            style::row(ui, "Longest text", |ui| *c |= ui.add(DragValue::new(&mut kb).range(1.0..=65536.0).speed(16.0).decimals(0).suffix(" KB")).changed());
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
                ui.caption("Tesseract is not installed: sudo apt install tesseract-ocr tesseract-ocr-swe");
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
                ui.caption("More languages: sudo apt install tesseract-ocr-<code>, for example tesseract-ocr-swe.");
            }
            toggle(ui, "Remove an image whose text looks like a secret", &mut o.filter_secrets, c);
            style::row(ui, "Largest image", |ui| *c |= ui.add(DragValue::new(&mut o.max_megapixels).range(1.0..=200.0).decimals(0).suffix(" MP")).changed());
            ui.caption(&format!("Status: {ocr_status}"));
        });
        let fmt = &mut self.cfg.formats;
        card(ui, "Paste formats", |ui| {
            ui.caption("Shift+Enter lists these. Starred ones come first; hidden ones are left out.");
            for b in BUILTINS {
                ui.scope_id(Id::new(("fmt-set", b.id)), |ui| {
                    ui.horizontal(|ui| {
                        let mut vis = fmt.is_visible(b.id, b.default_visible);
                        if ui.add(Toggle::new(&mut vis).scale(0.8)).changed() {
                            fmt.set_visible(b.id, vis);
                            *c = true;
                        }
                        ui.label(b.name);
                        ui.horizontal_right(|ui| {
                            let btn = Button::icon_only(Icon::Star).plain().small().selected(fmt.is_favorite(b.id));
                            if ui.add(btn).tip(ui, "Pin to top").clicked() {
                                fmt.toggle_favorite(b.id);
                                *c = true;
                            }
                        });
                    });
                });
            }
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

fn header(ui: &mut Ui, title: &str, detail: &str) {
    ui.heading(title);
    ui.secondary(detail);
    ui.space(6.0);
}

/// A titled group of settings on a card.
fn card(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui)) {
    ui.scope_id(Id::new(("card", title)), |ui| {
        ui.space(6.0);
        let c = ui.surface.secondary();
        ui.text_with(title, TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold), c);
        ui.card(f);
    });
}

fn toggle(ui: &mut Ui, title: &str, v: &mut bool, changed: &mut bool) {
    style::row(ui, title, |ui| *changed |= ui.add(Toggle::new(v)).changed());
}

fn list_editor(ui: &mut Ui, buf: &mut Option<String>, list: &mut Vec<String>, hint: &str, changed: &mut bool) {
    let text = buf.get_or_insert_with(|| list.join("\n"));
    let w = ui.available_width();
    if ui.add(TextEdit::new(text).hint(hint).rows(4).width(w)).changed() {
        *list = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
        *changed = true;
    }
}

impl App for SettingsApp {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        use rust_glass::context::{Cursor, HostCmd};
        use rust_glass::input::Key;
        style::apply(ctx, &self.cfg, self.dark);
        ctx.theme.spacing = 8.0;
        let body = style::Body { glass: self.cfg.ui.window_glass, radius: if self.cfg.ui.window_glass { RADIUS } else { 0.0 }, opacity: self.cfg.ui.window_opacity.max(0.82) };
        style::backdrop(ctx, &body);
        let close_key = ctx.input.take_key(Key::Escape) && !self.fields.confirm_clear;
        if close_key || (ctx.input.modifiers.command && ctx.input.take_key(Key::Char('w'))) {
            self.save();
            ctx.host.push(HostCmd::Close);
        }
        let s = ctx.screen;
        // Borderless: drag by the top strip, close with the button, resize
        // from the bottom right corner.
        let top = Rect::from_min_size(s.min, vec2(s.width(), 22.0));
        let close_r = Rect::from_center_size(vec2(s.max.x - 26.0, 26.0), vec2(26.0, 26.0));
        let grip = Rect::from_min_size(s.max - vec2(22.0, 22.0), vec2(22.0, 22.0));
        let mut drag = false;
        let mut close = false;
        let mut resize = false;
        region(ctx, "chrome", s, |ui| {
            let r = ui.interact(ui.make_id("drag"), top, Sense::Drag);
            drag = r.pressed;
            if r.hovered {
                ui.ctx.cursor = Cursor::Grab;
            }
            let g = ui.interact(ui.make_id("grip"), grip, Sense::Drag);
            resize = g.pressed;
            let tc = ui.surface.tertiary();
            for k in 0..3 {
                let o = 6.0 + k as f32 * 4.0;
                ui.painter().line(grip.max - vec2(o, 4.0), grip.max - vec2(4.0, o), 1.2, tc);
            }
        });
        let changed_quick = {
            let mut q = false;
            let side = rect(12.0, 12.0, 240.0, s.height() - 24.0);
            self.sidebar(ctx, side, &mut q);
            q
        };
        let content = Rect { min: vec2(252.0 + 28.0, 26.0), max: vec2(s.max.x - 24.0, s.max.y - 6.0) };
        let changed = region(ctx, ("settings", format!("{:?}", self.page)), content, |ui| self.content(ui));
        if changed || changed_quick {
            self.dirty = true;
        }
        region(ctx, "close", close_r.expand(4.0), |ui| {
            let r = ui.interact(ui.make_id("close"), close_r, Sense::Click);
            let c = if r.hovered { Color::RED.alpha(0.85) } else { ui.surface.fill_strong() };
            ui.painter().fill(close_r, Corner::Capsule, c);
            let ic = if r.hovered { Color::WHITE } else { ui.surface.secondary() };
            ui.painter().icon(close_r.center(), 13.0, Icon::Close, ic);
            close = r.clicked();
        });
        if drag {
            ctx.drag_window();
        }
        if resize {
            ctx.host.push(HostCmd::DragResize);
        }
        if close {
            self.save();
            ctx.host.push(HostCmd::Close);
        }
        let mut open = self.fields.confirm_clear;
        let picked = alert(ctx, Id::new("confirm-clear"), &mut open, "Clear the history?", "Favorites are kept. This cannot be undone.", &["Cancel", "Clear"]);
        self.fields.confirm_clear = open;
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
        self.save();
    }
}
