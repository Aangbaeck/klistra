//! First start: choose plugins, set the shortcut, grant permissions.
//! Everything can be changed later in the settings.

use klistra_core::config::Config;
use klistra_core::ipc::Status;
use rust_glass::prelude::*;
use crate::i18n::{tr, trf};
use crate::style;

use crate::plugins::Plugin;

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
}

pub enum Done {
    Finished,
    /// klistrad reads the configuration again (no restart: that would also
    /// end this guide, which runs in klistrad's popup).
    Reload,
}

const STEPS: usize = 4;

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

impl Onboarding {
    pub fn show(&mut self, ui: &mut Ui, cfg: &mut Config, plugins: &[Box<dyn Plugin>], status: &Status, changed: &mut bool) -> Option<Done> {
        let mut done = None;
        let names = [tr("Tabs"), tr("Shortcut"), tr("Permissions"), tr("Done")];
        ui.horizontal(|ui| {
            for (i, n) in names.iter().enumerate() {
                let col = if i == self.step { ui.ctx.theme.accent } else { ui.surface.tertiary() };
                ui.text_with(&format!("{}. {n}", i + 1), TextStyle::new(ui.ctx.theme.caption).weight(Weight::Semibold), col);
            }
        });
        ui.space(8.0);
        let h = ui.available_height() - 56.0;
        let w = ui.available_width();
        let body = ui.alloc(vec2(w, h));
        ui.in_rect(("onboarding", self.step), body, |ui| {
            ScrollArea::new().id("onboarding").gutter(12.0).show(ui, |ui| match self.step {
                0 => {
                    ui.heading(tr("Welcome to klistra"));
                    *changed |= crate::settings::language_row(ui, &mut cfg.ui.language);
                    ui.space(4.0);
                    ui.label(tr("The clipboard history is always there. Choose which other tabs you want:"));
                    ui.space(6.0);
                    for p in plugins.iter().filter(|p| p.id() != "history") {
                        ui.scope_id(Id::new(("ob", p.id())), |ui| {
                            ui.card(|ui| {
                                let mut on = cfg.plugins.enabled(p.id());
                                ui.horizontal(|ui| {
                                    if ui.add(Toggle::new(&mut on)).changed() {
                                        cfg.plugins.set_enabled(p.id(), on);
                                        *changed = true;
                                    }
                                    ui.strong(p.title());
                                });
                                ui.caption(p.description());
                            });
                        });
                    }
                }
                1 => {
                    ui.heading(tr("Shortcut"));
                    // Sway and Hyprland bind keys in their own config: no portal.
                    let own_config = sway() || hyprland();
                    if own_config {
                    } else if status.hotkey.is_empty() {
                        ui.label(&trf("klistra asks the desktop for {key} when the daemon starts. On Wayland the desktop shows a dialog to confirm it.", &[("key", &cfg.hotkey.trigger)]));
                    } else {
                        ui.label(&trf("The shortcut is active: {key}.", &[("key", &status.hotkey)]));
                    }
                    ui.space(6.0);
                    if kde() {
                        ui.secondary(tr("On KDE Plasma, Klipper already uses Meta+V. Remove it under System Settings → Keyboard → Shortcuts → Plasma Workspace → \"Show Clipboard Items at Mouse Position\", then restart klistrad so it can take Meta+V."));
                        ui.horizontal(|ui| {
                            if ui.add(Button::new(tr("Open shortcut settings")).icon(Icon::Keyboard)).clicked() {
                                let _ = std::process::Command::new("systemsettings").arg("kcm_keys").spawn();
                            }
                        });
                    } else if sway() {
                        if sway_conf().exists() {
                            ui.label(tr("Super+V opens klistra (in ~/.config/sway/config.d/60-klistra.conf)."));
                        } else {
                            ui.secondary(tr("Sway has no shortcut service for apps; the key is bound in Sway's config. klistra can add Super+V for you."));
                            ui.horizontal(|ui| {
                                if ui.add(Button::new(tr("Add Super+V to Sway")).icon(Icon::Keyboard)).clicked() {
                                    self.note = Some(if bind_sway() {
                                        tr("Done: Super+V works now and after a restart.").into()
                                    } else {
                                        format!("{}\nbindsym $mod+v exec {} toggle", tr("Super+V works until Sway restarts. To keep it, add to ~/.config/sway/config:"), klistra_path())
                                    });
                                }
                            });
                        }
                        if let Some(n) = &self.note {
                            ui.caption(n);
                        }
                    } else if hyprland() {
                        ui.secondary(tr("Hyprland binds keys in its config. Add this line to ~/.config/hypr/hyprland.conf:"));
                        ui.text_with(&format!("bind = SUPER, V, exec, {} toggle", klistra_path()), TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.text());
                        ui.horizontal(|ui| {
                            if ui.add(Button::new(tr("Bind it now")).icon(Icon::Keyboard)).clicked() {
                                let _ = std::process::Command::new("hyprctl").args(["keyword", "bind", &format!("SUPER,V,exec,{} toggle", klistra_path())]).output();
                                self.note = Some(tr("Super+V works until Hyprland restarts; the line above keeps it.").into());
                            }
                        });
                        if let Some(n) = &self.note {
                            ui.caption(n);
                        }
                    } else if gnome() {
                        let taken = *self.gnome_v.get_or_insert_with(gnome_super_v_taken);
                        if taken {
                            ui.secondary(tr("GNOME opens the notification list with Super+V (and Super+M). klistra can leave it on Super+M only, so Super+V opens klistra. GNOME then asks once to confirm the shortcut."));
                            ui.horizontal(|ui| {
                                if ui.add(Button::new(tr("Free Super+V")).icon(Icon::Keyboard)).clicked() && free_gnome_super_v() {
                                    self.gnome_v = Some(false);
                                    self.restart_at_end = true;
                                }
                            });
                        } else {
                            ui.secondary(tr("GNOME asks once to confirm the shortcut, in a dialog titled Add Keyboard Shortcuts. It can be changed later under Settings → Apps → klistra."));
                        }
                    }
                    if !own_config {
                        ui.space(6.0);
                        let mut new_key = false;
                        style::row(ui, tr("Shortcut"), |ui| new_key = style::shortcut_field(ui, "onboarding", &mut cfg.hotkey.trigger, 200.0));
                        *changed |= new_key;
                        ui.caption(tr("If no shortcut works, bind the command `klistra toggle` to a key in the system settings. It always works."));
                        // Restarting klistrad now would end this guide (it runs in
                        // klistrad's popup), so a new shortcut applies at the end.
                        if new_key {
                            self.restart_at_end = true;
                        }
                        if self.restart_at_end {
                            ui.caption(tr("The new shortcut works once you finish this guide."));
                        }
                    }
                }
                2 => {
                    ui.heading(tr("Permissions"));
                    if status.paste_ready {
                        ui.label(tr("Pasting works: klistrad can type the paste key through /dev/uinput."));
                    } else {
                        ui.label(tr("To paste for you, klistrad needs write access to /dev/uinput. Without it klistra copies and you press Ctrl+V yourself."));
                        ui.space(4.0);
                        ui.secondary(tr("Run once, then log out and in:"));
                        ui.text_with("  sudo ./packaging/install.sh --permissions", TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.text());
                        ui.caption(tr("It installs a udev rule that gives the logged in user access to /dev/uinput."));
                    }
                    ui.space(8.0);
                    // Text in images: on by default, needs Tesseract.
                    ui.space(4.0);
                    ui.strong(tr("Text in images"));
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
                    if status.ocr_languages.is_empty() {
                        ui.caption(tr("Reading text needs Tesseract, which is not installed. Choose the languages you copy text in; they are installed with it."));
                    } else {
                        ui.caption(tr("Choose the languages you copy text in. Letters such as å, ä, ö and ü are only read with their language."));
                    }
                    let (c, installed_now) = crate::ocr_langs::chooser(ui, &mut cfg.ocr, &status.ocr_languages, &mut self.langs, false);
                    *changed |= c;
                    if installed_now {
                        done = Some(Done::Reload);
                    }
                    ui.space(8.0);
                    match status.backend.as_str() {
                        "wayland" => ui.label(tr("Clipboard: Wayland data control, works without extra permissions.")),
                        "x11" => ui.label(tr("Clipboard: X11.")),
                        "xwayland" => ui.label(tr("Clipboard: through XWayland (this desktop has no Wayland clipboard protocol for managers).")),
                        _ => ui.label(tr("The clipboard watcher is not running. Check `klistra status`.")),
                    };
                    for p in &status.problems {
                        ui.caption(&format!("⚠ {p}"));
                    }
                }
                _ => {
                    ui.heading(tr("Done"));
                    ui.label(tr("Press the shortcut anywhere to open klistra."));
                    ui.space(6.0);
                    for line in [
                        "Enter pastes · Shift+Enter picks a format · Ctrl+Enter only copies",
                        "Tab or Shift+←/→ switches tabs · Ctrl+click or Shift+↑/↓ picks several",
                        "Ctrl+P adds to favorites · Shift+Del deletes · Ctrl+E edits",
                        "Type / to search templates · Ctrl+, opens the settings",
                    ] {
                        ui.secondary(tr(line));
                    }
                    ui.space(6.0);
                    ui.caption(tr("Everything can be changed later in the settings."));
                }
            });
        });
        ui.horizontal(|ui| {
            if self.step > 0 && ui.button(tr("Back")).clicked() {
                self.step -= 1;
            }
            ui.horizontal_right(|ui| {
                let last = self.step + 1 == STEPS;
                if ui.prominent_button(if last { tr("Start") } else { tr("Next") }).clicked() || ui.ctx.input.take_key(rust_glass::input::Key::Enter) {
                    if last {
                        finish(cfg);
                        *changed = true;
                        done = Some(Done::Finished);
                    } else {
                        self.step += 1;
                    }
                }
                if !last && ui.add(Button::new(tr("Skip")).plain()).clicked() {
                    finish(cfg);
                    *changed = true;
                    done = Some(Done::Finished);
                }
            });
        });
        done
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
