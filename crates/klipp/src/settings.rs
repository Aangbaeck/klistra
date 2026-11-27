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
    /// Page whose defaults the user asked to restore, waiting for confirmation.
    confirm_reset: Option<Page>,
    /// Settings before the last restore, and when it happened, for Undo.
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
        style::set_blur(status.blur);
        SettingsApp { dark: style::is_dark(&cfg), cfg, plugins: plugins::all(), status, page, fields: Fields::default(), dirty: false, dirty_at: 0.0, offline: false, last_rows: Vec::new() }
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

    fn sidebar(&mut self, ctx: &mut Context, r: Rect, quick: &mut bool, close: &mut bool) {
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
            // Close button in the header corner of the sidebar.
            let cr = Rect::from_center_size(vec2(r.max.x - 26.0, r.min.y + 30.0), vec2(26.0, 26.0));
            ui.in_rect("close", cr, |ui| {
                let b = ui.interact(ui.make_id("close"), cr, Sense::Click);
                let fill = if b.hovered { Color::RED.alpha(0.85) } else { ui.surface.fill() };
                ui.painter().fill(cr, Corner::Capsule, fill);
                let ic = if b.hovered { Color::WHITE } else { ui.surface.secondary() };
                ui.painter().icon(cr.center(), 13.0, Icon::Close, ic);
                if b.hovered {
                    tooltip(ui.ctx, b.id, cr, "Close (Esc)");
                }
                *close |= b.clicked();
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
        if header(ui, "General", "How klipp starts and behaves. Each plugin has its own page in the sidebar.") {
            self.fields.confirm_reset = Some(Page::General);
        }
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
            toggle(ui, "Close instantly", &mut u.instant_close, c);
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
        if header(ui, "Appearance", "Look of the popup.") {
            self.fields.confirm_reset = Some(Page::Appearance);
        }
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
        card(ui, "Size and text", |ui| {
            style::row(ui, "Text size", |ui| *c |= ui.add(Slider::new(&mut u.font_size, 11.0..=20.0).step(1.0).width(180.0)).changed());
            style::row(ui, "Width", |ui| *c |= style::number(ui, "u.width", &mut u.width, 320.0..=1200.0, " pt"));
            style::row(ui, "Height", |ui| *c |= style::number(ui, "u.height", &mut u.height, 360.0..=1400.0, " pt"));
            toggle(ui, "Show the app a clip came from", &mut u.show_source_app, c);
            toggle(ui, "Show how long ago", &mut u.show_times, c);
            toggle(ui, "Show how often a clip was pasted", &mut u.show_use_count, c);
            ui.caption("Size applies the next time the popup opens.");
        });
    }

    fn privacy(&mut self, ui: &mut Ui, c: &mut bool) {
        if header(ui, "Privacy", "Passwords and keys never reach the history: password manager flags, ignored apps, patterns, and text found in images.") {
            self.fields.confirm_reset = Some(Page::Privacy);
        }
        let p = &mut self.cfg.privacy;
        let f = &mut self.fields;
        card(ui, "Password managers", |ui| {
            toggle(ui, "Treat password manager clips as secrets", &mut p.respect_password_hints, c);
            ui.caption("KeePassXC, Bitwarden and KDE apps mark copied passwords. They are kept like keys, for the time set under Patterns.");
        });
        card(ui, "Ignored apps", |ui| {
            ui.caption("One per line. Matches the window class or app id, ignoring case.");
            list_editor(ui, &mut f.ignored, &mut p.ignored_apps, "keepassxc", c);
        });
        card(ui, "Patterns", |ui| {
            toggle(ui, "Skip text that looks like keys and tokens", &mut p.filter_patterns, c);
            toggle(ui, "Skip single random-looking tokens", &mut p.entropy_check, c);
            let mut mins = p.keep_secrets_minutes as f32;
            style::row(ui, "Keep keys and tokens for", |ui| {
                *c |= style::number(ui, "mins", &mut mins, 0.0..=1440.0, " min");
            });
            p.keep_secrets_minutes = mins.round() as u32;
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
        if header(ui, "Shortcut & pasting", "How the popup opens and how klipp pastes into the app you came from.") {
            self.fields.confirm_reset = Some(Page::Pasting);
        }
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
            style::row(ui, "Wait before pasting", |ui| *c |= style::number(ui, "delay", &mut delay, 0.0..=2000.0, " ms"));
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
                if page_menu(ui) {
                    self.fields.confirm_reset = Some(Page::Plugin(id));
                }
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

/// Page title with a "…" menu at the right. Returns true when the user
/// chose to restore the page's defaults.
fn header(ui: &mut Ui, title: &str, detail: &str) -> bool {
    let mut restore = false;
    ui.horizontal(|ui| {
        ui.heading(title);
        ui.horizontal_right(|ui| restore = page_menu(ui));
    });
    ui.secondary(detail);
    ui.space(6.0);
    restore
}

/// The "…" menu of a page.
fn page_menu(ui: &mut Ui) -> bool {
    let mut restore = false;
    let m = MenuButton::new("").icon(Icon::Ellipsis).menu_width(250.0).show(ui, |ui| {
        if ui.add(MenuItem::new("Restore page defaults…").icon(Icon::Reset)).clicked() {
            restore = true;
        }
    });
    if restore {
        ui.ctx.set_popup(m.id, false);
    }
    m.tip(ui, "More");
    restore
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
    "Mode" => ui.performance;
    "Animation speed" => ui.animation_speed;
    "Prefer the integrated GPU" => ui.low_power_gpu;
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
    "Treat password manager clips as secrets" => privacy.respect_password_hints;
    "Skip text that looks like keys and tokens" => privacy.filter_patterns;
    "Skip single random-looking tokens" => privacy.entropy_check;
    "Keep keys and tokens for" => privacy.keep_secrets_minutes;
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
    "Remove an image whose text looks like a secret" => ocr.filter_secrets;
    "Largest image for OCR" => ocr.max_megapixels;
    "Image thumbnails" => plugins.history.thumbnails;
    "Fuzzy search" => plugins.history.fuzzy_search;
    "Templates in search results" => plugins.history.include_templates;
    "Preview lines" => plugins.history.preview_lines;
    "Also keep them on top of the clipboard tab" => plugins.favorites.show_in_history;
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
        use rust_glass::context::HostCmd;
        use rust_glass::input::Key;
        style::apply(ctx, &self.cfg, self.dark);
        ctx.theme.spacing = 8.0;
        let body = style::Body { glass: self.cfg.ui.window_glass, radius: if self.cfg.ui.window_glass { RADIUS } else { 0.0 }, opacity: style::no_blur_floor(self.cfg.ui.window_opacity.max(0.82)), look: self.cfg.ui.look.clone() };
        style::backdrop(ctx, &body);
        let close_key = !self.fields.confirm_clear && self.fields.confirm_reset.is_none() && ctx.input.take_key(Key::Escape);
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
            self.sidebar(ctx, side, &mut q, &mut close);
            q
        };
        let content = Rect { min: vec2(content_x, style::TITLE_BAND + 6.0), max: vec2(s.max.x - 10.0, s.max.y - 26.0) };
        let changed = region(ctx, ("settings", format!("{:?}", self.page)), content, |ui| self.content(ui));
        if changed || changed_quick {
            self.dirty = true;
        }

        if close {
            self.save();
            ctx.host.push(HostCmd::Close);
        }
        let mut open = self.fields.confirm_clear;
        let picked = alert(ctx, Id::new("confirm-clear"), &mut open, "Clear the history?", "Favorites are kept. This cannot be undone.", &["Cancel", "Clear"]);
        self.fields.confirm_clear = open;
        // Restoring a page's defaults: confirm, then offer Undo for a while.
        let mut open = self.fields.confirm_reset.is_some();
        let pick = alert(ctx, Id::new("confirm-reset"), &mut open, "Restore this page's defaults?", "Your own templates, rules, patterns, ignored apps and keys stay. You can undo this.", &["Cancel", "Restore"]);
        if pick == Some(1)
            && let Some(page) = self.fields.confirm_reset
        {
            self.fields.undo = Some((self.cfg.clone(), ctx.time));
            self.reset(page);
            self.fields.ignored = None;
            self.fields.terminals = None;
            self.dirty = true;
        }
        if !open {
            self.fields.confirm_reset = None;
        }
        if let Some((before, at)) = &self.fields.undo {
            if ctx.time - at < 8.0 {
                let bar = Rect::from_center_size(vec2((252.0 + s.max.x) * 0.5, s.max.y - 44.0), vec2(320.0, 48.0));
                let mut undo = false;
                Panel::new("undo-bar", bar).corner(Corner::Capsule).padding(8.0).order(Order::Popup).show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.space(8.0);
                        ui.label("Defaults restored");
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
