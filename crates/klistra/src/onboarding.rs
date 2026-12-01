//! First start: a short guide where each step is tried out: copy, the
//! shortcut, finding and pasting, the tabs, and text in images. Everything
//! can be changed later in the settings.

use klistra_core::clip::{Clip, ClipData};
use klistra_core::config::Config;
use klistra_core::ipc::Status;
use rust_glass::input::Key;
use rust_glass::prelude::*;
use crate::i18n::tr;
use crate::style;

use crate::plugins::Plugin;

const COPY: usize = 0;
const SHORTCUT: usize = 1;
const PRACTICE: usize = 2;
const TABS: usize = 3;
const OCR: usize = 4;
const STEPS: usize = 5;

/// Lines to copy in the first step, and to practise on in the third.
fn samples() -> [&'static str; 4] {
    [
        tr("See you at 14:00 by the main entrance"),
        "https://example.com/report",
        tr("Thanks, that sounds good!"),
        "hello@example.com",
    ]
}

#[derive(Default)]
pub struct Onboarding {
    pub step: usize,
    /// GNOME: whether Super+V still opens the notification list (asked once).
    gnome_v: Option<bool>,
    /// Result of binding the shortcut on Sway or Hyprland.
    note: Option<String>,
    /// Tesseract being installed through pkexec.
    langs: crate::ocr_langs::Installer,
    /// klistrad restarts when the guide ends, for a changed shortcut.
    pub restart_at_end: bool,
    /// The desktop's languages were chosen for OCR (once).
    langs_seeded: bool,
    /// The popup was hidden on the shortcut step, and then shown again: the
    /// shortcut works.
    hidden_on_shortcut: bool,
    shortcut_ok: bool,
    /// "Not working?" opened on the shortcut step.
    help: bool,
    /// Ask for the history again at this time (after copying a sample).
    refresh_at: Option<f64>,
    /// Newest clip when the guide began, so new ones can be marked.
    first_seen: Option<u64>,
    practice: Practice,
}

#[derive(Default)]
struct Practice {
    query: String,
    sel: usize,
    moved: bool,
    searched: bool,
    pasted: bool,
    pasted_as: bool,
    result: Option<String>,
}

pub enum Done {
    Finished,
    /// klistrad reads the configuration again (no restart: that would also
    /// end this guide, which runs in klistrad's popup).
    Reload,
    /// Read the history again: a sample was copied.
    Refresh,
}

fn kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("KDE")
}

fn gnome() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("GNOME")
}

fn sway() -> bool {
    std::env::var_os("SWAYSOCK").is_some()
}

fn hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

fn klistra_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "klistra".into())
}

/// Sway's config file for klistra's binding, read through the config.d
/// include most distributions' sway configs have.
fn sway_conf() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"));
    base.join("sway/config.d/60-klistra.conf")
}

/// Whether the running sway config includes ~/.config/sway/config.d.
fn sway_reads_config_d() -> bool {
    std::process::Command::new("swaymsg")
        .args(["-t", "get_config", "-r"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .and_then(|v| v.get("config").and_then(|c| c.as_str()).map(|c| c.contains("sway/config.d")))
        .unwrap_or(false)
}

/// Binds Super+V now, and in config.d when sway reads it. True if the
/// binding is kept across restarts.
fn bind_sway() -> bool {
    let line = format!("bindsym Mod4+v exec {} toggle", klistra_path());
    let _ = std::process::Command::new("swaymsg").arg(&line).output();
    if !sway_reads_config_d() {
        return false;
    }
    let f = sway_conf();
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    // klistra's windows float without a border, like on other desktops.
    let rules = "for_window [app_id=\"^klistra\"] floating enable, border none\n";
    let _ = std::process::Command::new("swaymsg").arg(rules.trim()).output();
    std::fs::write(&f, format!("# Added by klistra: Super+V opens the clipboard history; its windows float.\n{line}\n{rules}")).is_ok()
}

/// The end of the first run: terminals and password managers found on this
/// computer join the lists, and emoji search and GIFs follow the desktop's
/// language.
pub fn finish(cfg: &mut Config) {
    if !cfg.onboarded {
        merge(&mut cfg.paste.terminal_apps, crate::apps::terminals());
        merge(&mut cfg.privacy.secret_apps, crate::apps::password_managers());
        if let Some(locale) = crate::i18n::desktop_locale() {
            seed_languages(cfg, &locale, &crate::emoji::available_languages());
        }
    }
    cfg.onboarded = true;
}

/// Adds the apps in `found` that `list` does not have yet.
fn merge(list: &mut Vec<String>, found: Vec<String>) {
    for app in found {
        if !list.iter().any(|k| k.eq_ignore_ascii_case(&app)) {
            list.push(app);
        }
    }
}

/// Emoji search in the desktop's language and English, and GIFs for its
/// region, when they are still at the defaults. `locale` is like
/// `sv_SE.UTF-8`; `emoji` are the languages with emoji keywords.
fn seed_languages(cfg: &mut Config, locale: &str, emoji: &[String]) {
    let d = Config::default();
    let lang = locale.get(..2).unwrap_or("en");
    let e = &mut cfg.plugins.emoji;
    if lang != "en" && e.languages == d.plugins.emoji.languages && emoji.iter().any(|l| l == lang) {
        e.languages = vec![lang.to_string(), "en".to_string()];
    }
    // sv_SE.UTF-8@euro -> sv_SE
    let region = locale.split(['.', '@']).next().unwrap_or("");
    let g = &mut cfg.plugins.gifs;
    if g.locale == d.plugins.gifs.locale && region.len() == 5 && region.as_bytes()[2] == b'_' {
        g.locale = region.to_string();
    }
}

const TRAY_KEY: (&str, &str) = ("org.gnome.shell.keybindings", "toggle-message-tray");

/// GNOME binds Super+V to the notification list (with Super+M).
fn gnome_super_v_taken() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", TRAY_KEY.0, TRAY_KEY.1])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("<super>v"))
}

/// Leaves the notification list on Super+M only.
fn free_gnome_super_v() -> bool {
    std::process::Command::new("gsettings").args(["set", TRAY_KEY.0, TRAY_KEY.1, "['<Super>m']"]).status().is_ok_and(|s| s.success())
}

/// A key drawn as a key cap. `big` for the shortcut step.
fn keycap(ui: &mut Ui, label: &str, big: bool) -> Rect {
    let size = if big { ui.ctx.theme.title } else { ui.ctx.theme.caption };
    let st = TextStyle::new(size).weight(Weight::Semibold);
    let l = ui.layout_text(label, &st);
    let (px, h) = if big { (16.0, size * 2.1) } else { (7.0, size * 1.75) };
    let r = ui.alloc(vec2((l.size.x + 2.0 * px).max(h), h));
    let fill = ui.surface.fill_strong();
    let edge = ui.surface.separator();
    let text = ui.surface.text();
    let p = &mut ui.painter();
    // A lower edge, so it reads as a key.
    p.fill(Rect { min: r.min + vec2(0.0, 2.0), max: r.max + vec2(0.0, 2.0) }, Corner::Radius(if big { 10.0 } else { 5.0 }), edge);
    p.fill(r, Corner::Radius(if big { 10.0 } else { 5.0 }), fill);
    p.text(r.center() - l.size * 0.5, &l, text);
    r
}

/// Key caps joined by "+": `Meta+V`, `Shift+Enter`.
fn keys(ui: &mut Ui, combo: &str, big: bool) {
    ui.horizontal(|ui| {
        ui.spacing = if big { 8.0 } else { 3.0 };
        // "+" joins keys pressed together; a space separates alternatives.
        for (i, k) in combo.split('+').flat_map(|part| part.split(' ').enumerate()).filter(|(_, k)| !k.is_empty()).enumerate().map(|(n, (j, k))| (n > 0 && j == 0, k)) {
            if i {
                let c = ui.surface.tertiary();
                ui.text_with("+", TextStyle::new(if big { ui.ctx.theme.title } else { ui.ctx.theme.caption }), c);
            }
            let k = match k.to_ascii_uppercase().as_str() {
                "SUPER" | "LOGO" | "META" => "Meta".to_string(),
                "CTRL" | "CONTROL" => "Ctrl".to_string(),
                "SHIFT" => "Shift".to_string(),
                "ALT" => "Alt".to_string(),
                _ => k.to_string(),
            };
            keycap(ui, &k, big);
        }
    });
}

/// Icon on a colored tile, the step's title and one line under it.
fn hero(ui: &mut Ui, icon: Icon, color: Color, title: &str, line: &str) {
    ui.horizontal(|ui| {
        ui.spacing = 14.0;
        let r = ui.alloc(vec2(46.0, 46.0));
        ui.painter().fill(r, Corner::Radius(12.0), color);
        ui.painter().icon(r.center(), 24.0, icon, Color::WHITE);
        let w = ui.available_width();
        ui.vertical(w, |ui| {
            ui.spacing = 2.0;
            ui.heading(title);
            ui.secondary(line);
        });
    });
    ui.space(10.0);
}

/// A task in the practice step: a key cap and what it does, ticked when done.
fn task(ui: &mut Ui, combo: &str, what: &str, done: bool) {
    ui.horizontal(|ui| {
        ui.spacing = 8.0;
        let r = ui.alloc(vec2(18.0, 18.0));
        if done {
            ui.painter().fill(r, Corner::Capsule, Color::GREEN);
            ui.painter().icon(r.center(), 12.0, Icon::Check, Color::WHITE);
        } else {
            let c = ui.surface.tertiary();
            ui.painter().stroke(r, Corner::Capsule, 1.5, c);
        }
        keys(ui, combo, false);
        let c = if done { ui.surface.secondary() } else { ui.surface.text() };
        ui.text_with(what, TextStyle::new(ui.ctx.theme.body), c);
    });
}

fn preview(c: &Clip) -> String {
    match &c.data {
        ClipData::Text { text } => style::clamp_text(text, 1, 60),
        ClipData::Image { width, height, .. } => format!("{} {width}×{height}", tr("Image")),
    }
}

impl Onboarding {
    /// The popup is being hidden (shortcut, Esc or focus lost).
    pub fn hidden(&mut self) {
        if self.step == SHORTCUT {
            self.hidden_on_shortcut = true;
        }
    }

    /// The popup is shown again.
    pub fn shown(&mut self) {
        if std::mem::take(&mut self.hidden_on_shortcut) && self.step == SHORTCUT {
            self.shortcut_ok = true;
        }
    }

    fn progress(&mut self, ui: &mut Ui) {
        let accent = ui.ctx.theme.accent;
        let names = [tr("Copy"), tr("Shortcut"), tr("Paste"), tr("Tabs"), tr("Text in images")];
        ui.horizontal(|ui| {
            ui.spacing = 6.0;
            for (i, n) in names.iter().enumerate() {
                let w = if i == self.step { 26.0 } else { 8.0 };
                let r = ui.alloc(vec2(w, 8.0));
                let c = if i == self.step {
                    accent
                } else if i < self.step {
                    accent.alpha(0.45)
                } else {
                    ui.surface.fill_strong()
                };
                ui.painter().fill(r, Corner::Capsule, c);
                // The dots jump to their step.
                let hit = r.expand(4.0);
                let resp = ui.interact(Id::new(("ob-dot", i)), hit, Sense::Click);
                if resp.hovered {
                    tooltip(ui.ctx, resp.id, hit, n);
                }
                if resp.clicked() {
                    self.step = i;
                }
            }
        });
        ui.space(14.0);
    }

    pub fn show(&mut self, ui: &mut Ui, cfg: &mut Config, plugins: &[Box<dyn Plugin>], status: &Status, clips: &[Clip], changed: &mut bool) -> Option<Done> {
        let mut done = None;
        let now = ui.ctx.time;
        if self.first_seen.is_none() {
            self.first_seen = Some(clips.iter().map(|c| c.id).max().unwrap_or(0));
        }
        if let Some(t) = self.refresh_at {
            if now >= t {
                self.refresh_at = None;
                done = Some(Done::Refresh);
            } else {
                ui.ctx.request_repaint_at(t);
            }
        }
        // Enter goes on, except in the practice where it is the paste key
        // until every task there is done.
        let practice_done = { let p = &self.practice; p.moved && p.searched && p.pasted && p.pasted_as };
        let mut next = (self.step != PRACTICE || practice_done) && ui.ctx.input.take_key(Key::Enter);
        self.progress(ui);
        let h = ui.available_height() - 52.0;
        let w = ui.available_width();
        let body = ui.alloc(vec2(w, h));
        ui.in_rect(("onboarding", self.step), body, |ui| {
            ScrollArea::new().id("onboarding").gutter(12.0).show(ui, |ui| match self.step {
                COPY => self.copy_step(ui, cfg, clips, changed),
                SHORTCUT => self.shortcut_step(ui, cfg, status, changed),
                PRACTICE => self.practice_step(ui, status),
                TABS => self.tabs_step(ui, cfg, plugins, changed),
                OCR => {
                    if self.ocr_step(ui, cfg, status, changed) {
                        done = Some(Done::Reload);
                    }
                }
                _ => {}
            });
        });
        let last = self.step + 1 == STEPS;
        ui.horizontal(|ui| {
            if self.step > 0 && ui.add(Button::new(tr("Back")).icon(Icon::ChevronLeft).plain()).clicked() {
                self.step -= 1;
            }
            ui.horizontal_right(|ui| {
                next |= ui.prominent_button(if last { tr("Start") } else { tr("Next") }).clicked();
                if !last && ui.add(Button::new(tr("Skip the guide")).plain()).clicked() {
                    finish(cfg);
                    *changed = true;
                    done = Some(Done::Finished);
                }
            });
        });
        if next {
            if last {
                finish(cfg);
                *changed = true;
                done = Some(Done::Finished);
            } else {
                self.step += 1;
            }
        }
        done
    }

    fn copy_step(&mut self, ui: &mut Ui, cfg: &mut Config, clips: &[Clip], changed: &mut bool) {
        hero(ui, Icon::Copy, Color::BLUE, tr("Everything you copy is kept"), tr("Click a line to copy it, and watch it land in your history."));
        let accent = ui.ctx.theme.accent;
        for (i, s) in samples().iter().take(3).enumerate() {
            ui.scope_id(Id::new(("ob-sample", i)), |ui| {
                let b = ui.add(Button::new(s).icon(Icon::Copy).kind(ButtonKind::Glass));
                if b.clicked() {
                    ui.ctx.copy(s.to_string());
                    self.refresh_at = Some(ui.ctx.time + 0.35);
                }
            });
        }
        ui.space(12.0);
        ui.caption(tr("YOUR HISTORY"));
        let first = self.first_seen.unwrap_or(0);
        let w = ui.available_width();
        if clips.is_empty() {
            ui.secondary(tr("Nothing yet. Copy a line above, or anything in another app."));
        }
        for c in clips.iter().take(4) {
            let fresh = c.id > first;
            let r = ui.alloc(vec2(w, 34.0));
            let fill = if fresh { accent.alpha(0.18) } else { ui.surface.fill() };
            ui.painter().fill(r, Corner::Radius(8.0), fill);
            let st = TextStyle::new(ui.ctx.theme.body);
            let l = ui.layout_text(&preview(c), &st);
            let tc = ui.surface.text();
            ui.painter().text(vec2(r.min.x + 12.0, r.center().y - l.size.y * 0.5), &l, tc);
            if fresh {
                let n = ui.layout_text(tr("new"), &TextStyle::new(ui.ctx.theme.caption).weight(Weight::Semibold));
                ui.painter().text(vec2(r.max.x - 12.0 - n.size.x, r.center().y - n.size.y * 0.5), &n, accent);
            }
        }
        ui.space(14.0);
        *changed |= crate::settings::language_row(ui, &mut cfg.ui.language);
    }

    fn shortcut_step(&mut self, ui: &mut Ui, cfg: &mut Config, status: &Status, changed: &mut bool) {
        hero(ui, Icon::Keyboard, Color::PURPLE, tr("Open it from anywhere"), tr("Press the shortcut in any app. Try it now: it closes this window, press it again to come back."));
        let own_config = sway() || hyprland();
        let key = if !status.hotkey.is_empty() { status.hotkey.clone() } else if own_config { "Super+V".into() } else { cfg.hotkey.trigger.clone() };
        ui.space(6.0);
        ui.horizontal_centered(|ui| keys(ui, &key, true));
        ui.space(14.0);
        if self.shortcut_ok {
            ui.horizontal_centered(|ui| {
                ui.text_with(&format!("✓ {}", tr("It works")), TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold), Color::GREEN);
            });
        } else if status.hotkey.is_empty() && !own_config {
            ui.horizontal_centered(|ui| {
                ui.text_with(tr("Not active yet"), TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold), Color::ORANGE);
            });
            self.help = true;
        }
        ui.space(10.0);
        if !own_config {
            let mut new_key = false;
            style::row(ui, tr("Shortcut"), |ui| new_key = style::shortcut_field(ui, "onboarding", &mut cfg.hotkey.trigger, 200.0));
            *changed |= new_key;
            // Restarting klistrad now would end this guide (it runs in
            // klistrad's popup), so a new shortcut applies at the end.
            if new_key {
                self.restart_at_end = true;
            }
            if self.restart_at_end {
                ui.caption(tr("The new shortcut works once you finish this guide."));
            }
        }
        let label = if self.help { tr("Hide help") } else { tr("Not working?") };
        if ui.add(Button::new(label).icon(if self.help { Icon::ChevronDown } else { Icon::ChevronRight }).plain()).clicked() {
            self.help = !self.help;
        }
        if self.help {
            self.shortcut_help(ui);
        }
    }

    /// What to do per desktop when the shortcut does not open klistra.
    fn shortcut_help(&mut self, ui: &mut Ui) {
        if kde() {
            ui.secondary(tr("On KDE Plasma, Klipper already uses Meta+V. Remove it under System Settings → Keyboard → Shortcuts → Plasma Workspace → \"Show Clipboard Items at Mouse Position\", then restart klistrad so it can take Meta+V."));
            if ui.add(Button::new(tr("Open shortcut settings")).icon(Icon::Keyboard)).clicked() {
                let _ = std::process::Command::new("systemsettings").arg("kcm_keys").spawn();
            }
        } else if sway() {
            if sway_conf().exists() {
                ui.label(tr("Super+V opens klistra (in ~/.config/sway/config.d/60-klistra.conf)."));
            } else {
                ui.secondary(tr("Sway has no shortcut service for apps; the key is bound in Sway's config. klistra can add Super+V for you."));
                if ui.add(Button::new(tr("Add Super+V to Sway")).icon(Icon::Keyboard)).clicked() {
                    self.note = Some(if bind_sway() {
                        tr("Done: Super+V works now and after a restart.").into()
                    } else {
                        format!("{}\nbindsym $mod+v exec {} toggle", tr("Super+V works until Sway restarts. To keep it, add to ~/.config/sway/config:"), klistra_path())
                    });
                }
            }
        } else if hyprland() {
            ui.secondary(tr("Hyprland binds keys in its config. Add this line to ~/.config/hypr/hyprland.conf:"));
            ui.text_with(&format!("bind = SUPER, V, exec, {} toggle", klistra_path()), TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.text());
            if ui.add(Button::new(tr("Bind it now")).icon(Icon::Keyboard)).clicked() {
                let _ = std::process::Command::new("hyprctl").args(["keyword", "bind", &format!("SUPER,V,exec,{} toggle", klistra_path())]).output();
                self.note = Some(tr("Super+V works until Hyprland restarts; the line above keeps it.").into());
            }
        } else if gnome() {
            let taken = *self.gnome_v.get_or_insert_with(gnome_super_v_taken);
            if taken {
                ui.secondary(tr("GNOME opens the notification list with Super+V (and Super+M). klistra can leave it on Super+M only, so Super+V opens klistra. GNOME then asks once to confirm the shortcut."));
                if ui.add(Button::new(tr("Free Super+V")).icon(Icon::Keyboard)).clicked() && free_gnome_super_v() {
                    self.gnome_v = Some(false);
                    self.restart_at_end = true;
                }
            } else {
                ui.secondary(tr("GNOME asks once to confirm the shortcut, in a dialog titled Add Keyboard Shortcuts. It can be changed later under Settings → Apps → klistra."));
            }
        }
        if let Some(n) = &self.note {
            ui.caption(n);
        }
        ui.caption(tr("If no shortcut works, bind the command `klistra toggle` to a key in the system settings. It always works."));
    }

    fn practice_step(&mut self, ui: &mut Ui, status: &Status) {
        hero(ui, Icon::Flash, Color::ORANGE, tr("Find it and paste"), tr("Try the keys here. Nothing is pasted for real."));
        let items: Vec<&str> = {
            let q = self.practice.query.to_lowercase();
            samples().into_iter().filter(|s| q.is_empty() || s.to_lowercase().contains(&q)).collect()
        };
        let p = &mut self.practice;
        p.sel = p.sel.min(items.len().saturating_sub(1));
        let inp = &mut ui.ctx.input;
        let shift = inp.modifiers.shift;
        if inp.take_key(Key::Down) {
            p.sel = (p.sel + 1).min(items.len().saturating_sub(1));
            p.moved = true;
        }
        if inp.take_key(Key::Up) {
            p.sel = p.sel.saturating_sub(1);
            p.moved = true;
        }
        if inp.take_key(Key::Enter)
            && let Some(it) = items.get(p.sel)
        {
            if shift {
                p.pasted_as = true;
                p.result = Some(format!("{} {}", tr("Pasted as UPPERCASE:"), it.to_uppercase()));
            } else {
                p.pasted = true;
                p.result = Some(format!("{} {it}", tr("Pasted:")));
            }
        }
        let w = ui.available_width();
        let resp = ui.add(TextEdit::new(&mut p.query).hint(tr("Type to search")).search().icon(Icon::Search).width(w));
        ui.ctx.set_focus(Some(resp.id));
        if !p.query.is_empty() {
            p.searched = true;
        }
        let accent = ui.ctx.theme.accent;
        for (i, it) in items.iter().enumerate() {
            let r = ui.alloc(vec2(w, 32.0));
            let sel = i == p.sel;
            if sel {
                ui.painter().fill(r, Corner::Radius(8.0), accent.alpha(0.28));
                ui.painter().stroke(r, Corner::Radius(8.0), 1.0, accent.alpha(0.8));
            } else {
                let f = ui.surface.fill();
                ui.painter().fill(r, Corner::Radius(8.0), f);
            }
            let l = ui.layout_text(it, &TextStyle::new(ui.ctx.theme.body));
            let tc = ui.surface.text();
            ui.painter().text(vec2(r.min.x + 12.0, r.center().y - l.size.y * 0.5), &l, tc);
        }
        if items.is_empty() {
            ui.secondary(tr("No match. Esc in the real list clears the search."));
        }
        ui.space(4.0);
        match &p.result {
            Some(r) => {
                ui.text_with(r, TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold), Color::GREEN);
            }
            None => {
                ui.space(ui.ctx.theme.body * 1.3);
            }
        }
        ui.space(8.0);
        let (moved, searched, pasted, pasted_as) = (p.moved, p.searched, p.pasted, p.pasted_as);
        task(ui, "↑ ↓", tr("move"), moved);
        task(ui, "abc", tr("search by typing"), searched);
        task(ui, "Enter", tr("paste into the app you came from"), pasted);
        task(ui, "Shift+Enter", tr("paste in another format: plain, UPPERCASE, JSON…"), pasted_as);
        if moved && searched && pasted && pasted_as {
            ui.space(4.0);
            ui.caption(tr("Also: Ctrl+Enter only copies, Ctrl+P makes a favorite, Ctrl+E edits. Press Enter to go on."));
        }
        if !status.paste_ready {
            ui.space(8.0);
            ui.card(|ui| {
                ui.text_with(&format!("⚠ {}", tr("Pasting is off: klistra copies, and you press Ctrl+V.")), TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold), Color::ORANGE);
                if crate::style::packaged_udev_rule() {
                    ui.secondary(tr("Log out and back in once, and klistra pastes for you."));
                } else {
                    ui.secondary(tr("Run once, then log out and in:"));
                    ui.text_with("sudo ./packaging/install.sh --permissions", TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.text());
                }
            });
        }
    }

    fn tabs_step(&mut self, ui: &mut Ui, cfg: &mut Config, plugins: &[Box<dyn Plugin>], changed: &mut bool) {
        hero(ui, Icon::Layers, Color::TEAL, tr("Pick your tabs"), tr("More than the clipboard: click to turn a tab on or off."));
        let accent = ui.ctx.theme.accent;
        let cols = if ui.available_width() > 520.0 { 3 } else { 2 };
        let list: Vec<&Box<dyn Plugin>> = plugins.iter().collect();
        let gap = 8.0;
        let cw = (ui.available_width() - gap * (cols - 1) as f32) / cols as f32;
        let mut hovered: Option<&'static str> = None;
        for row in list.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing = gap;
                for p in row {
                    let id = p.id();
                    let always = id == "history";
                    let on = always || cfg.plugins.enabled(id);
                    let r = ui.alloc(vec2(cw, 44.0));
                    let resp = ui.interact(Id::new(("ob-tab", id)), r, Sense::Click);
                    let fill = if on { accent.alpha(if resp.hovered { 0.34 } else { 0.24 }) } else if resp.hovered { ui.surface.fill_strong() } else { ui.surface.fill() };
                    ui.painter().fill(r, Corner::Radius(10.0), fill);
                    if on {
                        ui.painter().stroke(r, Corner::Radius(10.0), 1.0, accent.alpha(0.7));
                    }
                    let ic = if on { ui.surface.text() } else { ui.surface.tertiary() };
                    ui.painter().icon(vec2(r.min.x + 22.0, r.center().y), 18.0, crate::settings::plugin_icon(id), ic);
                    let l = ui.layout_text(p.title(), &TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold));
                    let tc = if on { ui.surface.text() } else { ui.surface.secondary() };
                    ui.painter().text(vec2(r.min.x + 40.0, r.center().y - l.size.y * 0.5), &l, tc);
                    if on {
                        ui.painter().icon(vec2(r.max.x - 18.0, r.center().y), 14.0, Icon::Check, accent);
                    }
                    if resp.hovered {
                        hovered = Some(p.description());
                    }
                    if resp.clicked() && !always {
                        cfg.plugins.set_enabled(id, !on);
                        *changed = true;
                    }
                }
            });
        }
        ui.space(8.0);
        ui.secondary(hovered.unwrap_or(tr("Point at a tab to see what it does.")));
        ui.space(10.0);
        ui.horizontal(|ui| {
            ui.spacing = 8.0;
            keys(ui, "Tab", false);
            ui.secondary(tr("or"));
            keys(ui, "Shift+→", false);
            ui.secondary(tr("switches tabs in the popup"));
        });
    }

    /// True when a language was just installed.
    fn ocr_step(&mut self, ui: &mut Ui, cfg: &mut Config, status: &Status, changed: &mut bool) -> bool {
        hero(ui, Icon::Photo, Color::GREEN, tr("Text in images"), tr("Copy a screenshot and klistra reads its text, so you can search for it and paste it."));
        style::row(ui, tr("Read text in copied images"), |ui| *changed |= ui.add(Toggle::new(&mut cfg.ocr.enabled)).changed());
        // First visit: the desktop's languages are chosen too.
        if !self.langs_seeded {
            self.langs_seeded = true;
            if !cfg.onboarded {
                for l in crate::ocr_langs::desktop() {
                    if !cfg.ocr.languages.iter().any(|x| x == l) {
                        cfg.ocr.languages.push(l.to_string());
                        *changed = true;
                    }
                }
            }
        }
        if !cfg.ocr.enabled {
            return false;
        }
        ui.space(4.0);
        if status.ocr_languages.is_empty() {
            ui.caption(tr("Reading text needs Tesseract, which is not installed. Choose the languages you copy text in; they are installed with it."));
        } else {
            ui.caption(tr("Choose the languages you copy text in. Letters such as å, ä, ö and ü are only read with their language."));
        }
        let (c, installed_now) = crate::ocr_langs::chooser(ui, &mut cfg.ocr, &status.ocr_languages, &mut self.langs, false);
        *changed |= c;
        installed_now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swedish_desktop_seeds_swedish() {
        let mut cfg = Config::default();
        seed_languages(&mut cfg, "sv_SE.UTF-8", &["en".into(), "sv".into()]);
        assert_eq!(cfg.plugins.emoji.languages, ["sv", "en"]);
        assert_eq!(cfg.plugins.gifs.locale, "sv_SE");
    }

    #[test]
    fn english_desktop_keeps_defaults() {
        let mut cfg = Config::default();
        seed_languages(&mut cfg, "en_US.UTF-8", &["en".into(), "sv".into()]);
        assert_eq!(cfg.plugins.emoji.languages, ["en"]);
        assert_eq!(cfg.plugins.gifs.locale, "en_US");
        // No emoji keywords for the language: English only, region still set.
        let mut cfg = Config::default();
        seed_languages(&mut cfg, "de_DE.UTF-8", &["en".into()]);
        assert_eq!(cfg.plugins.emoji.languages, ["en"]);
        assert_eq!(cfg.plugins.gifs.locale, "de_DE");
    }

    #[test]
    fn found_apps_join_the_list() {
        let mut list = vec!["kitty".to_string(), "MyTerm".to_string()];
        merge(&mut list, vec!["myterm".into(), "konsole".into()]);
        assert_eq!(list, ["kitty", "MyTerm", "konsole"]);
    }
}
