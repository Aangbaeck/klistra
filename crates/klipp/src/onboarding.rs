//! First start: choose plugins, set the shortcut, grant permissions.
//! Everything can be changed later in the settings.

use klipp_core::config::Config;
use klipp_core::ipc::Status;
use rust_glass::prelude::*;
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
    installing: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    install_error: Option<String>,
    /// Languages to turn on for OCR once the install finishes.
    installing_langs: Vec<String>,
}

pub enum Done {
    Finished,
    RestartDaemon,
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

fn klipp_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "klipp".into())
}

/// Sway's config file for klipp's binding, read through the config.d
/// include most distributions' sway configs have.
fn sway_conf() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"));
    base.join("sway/config.d/60-klipp.conf")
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
    let line = format!("bindsym Mod4+v exec {} toggle", klipp_path());
    let _ = std::process::Command::new("swaymsg").arg(&line).output();
    if !sway_reads_config_d() {
        return false;
    }
    let f = sway_conf();
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    // klipp's windows float without a border, like on other desktops.
    let rules = "for_window [app_id=\"^klipp\"] floating enable, border none\n";
    let _ = std::process::Command::new("swaymsg").arg(rules.trim()).output();
    std::fs::write(&f, format!("# Added by klipp: Super+V opens the clipboard history; its windows float.\n{line}\n{rules}")).is_ok()
}

/// The languages of the desktop as Tesseract codes, English left out: the
/// interface language and the regional formats (a desktop in English with
/// Swedish dates and numbers still copies Swedish text).
pub fn tesseract_langs() -> Vec<&'static str> {
    let mut out = Vec::new();
    let vars = ["LC_ALL", "LC_MESSAGES", "LANG", "LC_TIME", "LC_NUMERIC", "LC_MONETARY", "LC_PAPER", "LC_ADDRESS"];
    let mut locales: Vec<String> = std::env::var("LANGUAGE").unwrap_or_default().split(':').map(String::from).collect();
    locales.extend(vars.iter().filter_map(|v| std::env::var(v).ok()));
    for l in locales {
        if let Some(code) = l.get(..2).and_then(tesseract_code)
            && !out.contains(&code)
        {
            out.push(code);
        }
    }
    out
}

/// Tesseract's code for a two letter language code, when it is not English.
fn tesseract_code(two: &str) -> Option<&'static str> {
    Some(match two {
        "sv" => "swe",
        "de" => "deu",
        "fr" => "fra",
        "es" => "spa",
        "fi" => "fin",
        "nb" | "nn" | "no" => "nor",
        "da" => "dan",
        "nl" => "nld",
        "it" => "ita",
        "pl" => "pol",
        "pt" => "por",
        _ => return None,
    })
}

/// The English name of a Tesseract language code.
pub fn language_name(code: &str) -> &str {
    match code {
        "swe" => "Swedish",
        "deu" => "German",
        "fra" => "French",
        "spa" => "Spanish",
        "fin" => "Finnish",
        "nor" => "Norwegian",
        "dan" => "Danish",
        "nld" => "Dutch",
        "ita" => "Italian",
        "pol" => "Polish",
        "por" => "Portuguese",
        "eng" => "English",
        _ => code,
    }
}

/// The package manager command that installs Tesseract with the desktop's
/// languages (`with_tesseract`), or only those languages' data.
pub fn tesseract_install_langs(langs: &[&str], with_tesseract: bool) -> Option<Vec<String>> {
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let ids: String = os.lines().filter(|l| l.starts_with("ID=") || l.starts_with("ID_LIKE=")).map(|l| l.split_once('=').map_or("", |x| x.1).trim_matches('"').to_string() + " ").collect();
    let (cmd, base, pack): (&[&str], &[&str], &str) = if ids.contains("debian") || ids.contains("ubuntu") {
        (&["apt-get", "install", "-y"], &["tesseract-ocr"], "tesseract-ocr-")
    } else if ids.contains("fedora") || ids.contains("rhel") {
        (&["dnf", "install", "-y"], &["tesseract"], "tesseract-langpack-")
    } else if ids.contains("arch") {
        (&["pacman", "-S", "--noconfirm"], &["tesseract", "tesseract-data-eng"], "tesseract-data-")
    } else if ids.contains("suse") {
        (&["zypper", "--non-interactive", "install"], &["tesseract-ocr"], "tesseract-ocr-traineddata-")
    } else {
        return None;
    };
    let mut v: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
    if with_tesseract {
        v.extend(base.iter().map(|s| s.to_string()));
    }
    v.extend(langs.iter().map(|l| format!("{pack}{l}")));
    Some(v)
}

/// The command that installs Tesseract and the desktop's languages.
pub fn tesseract_install() -> Option<Vec<String>> {
    tesseract_install_langs(&tesseract_langs(), true)
}

/// Runs a package install through pkexec in the background.
fn pkexec(cmd: Vec<String>, waker: Option<rust_glass::app::Waker>) -> std::sync::mpsc::Receiver<Result<(), String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = std::process::Command::new("pkexec").args(&cmd).status();
        let _ = tx.send(match r {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("the installer stopped ({s})")),
            Err(e) => Err(format!("pkexec: {e}")),
        });
        if let Some(w) = waker {
            w.wake();
        }
    });
    rx
}

/// The end of the first run: terminals and password managers found on this
/// computer replace the built in guesses.
fn finish(cfg: &mut Config) {
    if !cfg.onboarded {
        let terms = crate::apps::terminals();
        if !terms.is_empty() {
            cfg.paste.terminal_apps = terms;
        }
        let pws = crate::apps::password_managers();
        if !pws.is_empty() {
            cfg.privacy.secret_apps = pws;
        }
    }
    cfg.onboarded = true;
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
        let names = ["Tabs", "Shortcut", "Permissions", "Done"];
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
                    ui.heading("Welcome to klipp");
                    ui.label("The clipboard history is always there. Choose which other tabs you want:");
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
                    ui.heading("Shortcut");
                    // Sway and Hyprland bind keys in their own config: no portal.
                    let own_config = sway() || hyprland();
                    if own_config {
                    } else if status.hotkey.is_empty() {
                        ui.label(&format!("klipp asks the desktop for {} when the daemon starts. On Wayland the desktop shows a dialog to confirm it.", cfg.hotkey.trigger));
                    } else {
                        ui.label(&format!("The shortcut is active: {}.", status.hotkey));
                    }
                    ui.space(6.0);
                    if kde() {
                        ui.secondary("On KDE Plasma, Klipper already uses Meta+V. Remove it under System Settings → Keyboard → Shortcuts → Plasma Workspace → \"Show Clipboard Items at Mouse Position\", then restart klippd so it can take Meta+V.");
                        ui.horizontal(|ui| {
                            if ui.add(Button::new("Open shortcut settings").icon(Icon::Keyboard)).clicked() {
                                let _ = std::process::Command::new("systemsettings").arg("kcm_keys").spawn();
                            }
                        });
                    } else if sway() {
                        if sway_conf().exists() {
                            ui.label("Super+V opens klipp (in ~/.config/sway/config.d/60-klipp.conf).");
                        } else {
                            ui.secondary("Sway has no shortcut service for apps; the key is bound in Sway's config. klipp can add Super+V for you.");
                            ui.horizontal(|ui| {
                                if ui.add(Button::new("Add Super+V to Sway").icon(Icon::Keyboard)).clicked() {
                                    self.note = Some(if bind_sway() {
                                        "Done: Super+V works now and after a restart.".into()
                                    } else {
                                        format!("Super+V works until Sway restarts. To keep it, add to ~/.config/sway/config:\nbindsym $mod+v exec {} toggle", klipp_path())
                                    });
                                }
                            });
                        }
                        if let Some(n) = &self.note {
                            ui.caption(n);
                        }
                    } else if hyprland() {
                        ui.secondary("Hyprland binds keys in its config. Add this line to ~/.config/hypr/hyprland.conf:");
                        ui.text_with(&format!("bind = SUPER, V, exec, {} toggle", klipp_path()), TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.text());
                        ui.horizontal(|ui| {
                            if ui.add(Button::new("Bind it now").icon(Icon::Keyboard)).clicked() {
                                let _ = std::process::Command::new("hyprctl").args(["keyword", "bind", &format!("SUPER,V,exec,{} toggle", klipp_path())]).output();
                                self.note = Some("Super+V works until Hyprland restarts; the line above keeps it.".into());
                            }
                        });
                        if let Some(n) = &self.note {
                            ui.caption(n);
                        }
                    } else if gnome() {
                        let taken = *self.gnome_v.get_or_insert_with(gnome_super_v_taken);
                        if taken {
                            ui.secondary("GNOME opens the notification list with Super+V (and Super+M). klipp can leave it on Super+M only, so Super+V opens klipp. GNOME then asks once to confirm the shortcut.");
                            ui.horizontal(|ui| {
                                if ui.add(Button::new("Free Super+V").icon(Icon::Keyboard)).clicked() && free_gnome_super_v() {
                                    self.gnome_v = Some(false);
                                    done = Some(Done::RestartDaemon);
                                }
                            });
                        } else {
                            ui.secondary("GNOME asks once to confirm the shortcut, in a dialog titled Add Keyboard Shortcuts. It can be changed later under Settings → Apps → klipp.");
                        }
                    }
                    if !own_config {
                        ui.space(6.0);
                        style::row(ui, "Shortcut", |ui| *changed |= style::shortcut_field(ui, "onboarding", &mut cfg.hotkey.trigger, 200.0));
                        ui.caption("If no shortcut works, bind the command `klipp toggle` to a key in the system settings. It always works.");
                        if ui.add(Button::new("Restart klippd to apply").icon(Icon::Flash)).clicked() {
                            done = Some(Done::RestartDaemon);
                        }
                    }
                }
                2 => {
                    ui.heading("Permissions");
                    if status.paste_ready {
                        ui.label("Pasting works: klippd can type the paste key through /dev/uinput.");
                    } else {
                        ui.label("To paste for you, klippd needs write access to /dev/uinput. Without it klipp copies and you press Ctrl+V yourself.");
                        ui.space(4.0);
                        ui.secondary("Run once, then log out and in:");
                        ui.text_with("  sudo ./packaging/install.sh --permissions", TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.text());
                        ui.caption("It installs a udev rule that gives the logged in user access to /dev/uinput.");
                    }
                    ui.space(8.0);
                    // Text in images: on by default, needs Tesseract.
                    ui.space(4.0);
                    ui.strong("Text in images");
                    style::row(ui, "Read text in copied images", |ui| *changed |= ui.add(Toggle::new(&mut cfg.ocr.enabled)).changed());
                    if let Some(rx) = &self.installing
                        && let Ok(r) = rx.try_recv()
                    {
                        self.installing = None;
                        match r {
                            Ok(()) => {
                                // Read the new languages from now on.
                                for l in std::mem::take(&mut self.installing_langs) {
                                    if !cfg.ocr.languages.contains(&l) {
                                        cfg.ocr.languages.push(l);
                                    }
                                }
                                *changed = true;
                                done = Some(Done::RestartDaemon);
                            }
                            Err(e) => self.install_error = Some(e),
                        }
                    }
                    let wanted = tesseract_langs();
                    let missing: Vec<&str> = wanted.iter().copied().filter(|l| !status.ocr_languages.iter().any(|i| i == l)).collect();
                    let names = |v: &[&str]| v.iter().map(|l| language_name(l)).collect::<Vec<_>>().join(" and ");
                    if self.installing.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.caption(if status.ocr_languages.is_empty() { "Installing Tesseract…" } else { "Installing the language data…" });
                        });
                        ui.ctx.request_repaint();
                    } else if !status.ocr_languages.is_empty() {
                        ui.caption(&format!("Tesseract is installed ({}). The text in copied images becomes searchable.", status.ocr_languages.join(", ")));
                        // Installed languages of this desktop: read them too.
                        for l in wanted.iter().filter(|l| status.ocr_languages.iter().any(|i| i == *l)) {
                            let mut on = cfg.ocr.languages.iter().any(|x| x == l);
                            style::row(ui, &format!("Read {} text", language_name(l)), |ui| {
                                if ui.add(Toggle::new(&mut on)).changed() {
                                    cfg.ocr.languages.retain(|x| x != l);
                                    if on {
                                        cfg.ocr.languages.push(l.to_string());
                                    }
                                    *changed = true;
                                }
                            });
                        }
                        if !missing.is_empty()
                            && let Some(cmd) = tesseract_install_langs(&missing, false)
                        {
                            ui.caption(&format!("Only English is read well now: letters such as å, ä, ö and ü need the {} language data.", names(&missing)));
                            if ui.add(Button::new(&format!("Add {}", names(&missing))).icon(Icon::Plus)).clicked() {
                                self.installing = Some(pkexec(cmd.clone(), ui.ctx.waker.clone()));
                                self.installing_langs = missing.iter().map(|l| l.to_string()).collect();
                                self.install_error = None;
                            }
                            ui.text_with(&format!("  sudo {}", cmd.join(" ")), TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.secondary());
                        }
                    } else {
                        ui.caption("Reading text needs Tesseract, which is not installed.");
                        if let Some(cmd) = tesseract_install() {
                            let label = if wanted.is_empty() { "Install Tesseract".to_string() } else { format!("Install Tesseract with {}", names(&wanted)) };
                            if ui.add(Button::new(&label).icon(Icon::Plus)).clicked() {
                                self.installing = Some(pkexec(cmd.clone(), ui.ctx.waker.clone()));
                                self.installing_langs = wanted.iter().map(|l| l.to_string()).collect();
                                self.install_error = None;
                            }
                            ui.text_with(&format!("  sudo {}", cmd.join(" ")), TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.secondary());
                        } else {
                            ui.caption("Install the tesseract package with your package manager.");
                        }
                    }
                    if let Some(e) = &self.install_error {
                        ui.caption(&format!("Not installed: {e}"));
                    }
                    ui.space(8.0);
                    match status.backend.as_str() {
                        "wayland" => ui.label("Clipboard: Wayland data control, works without extra permissions."),
                        "x11" => ui.label("Clipboard: X11."),
                        "xwayland" => ui.label("Clipboard: through XWayland (this desktop has no Wayland clipboard protocol for managers)."),
                        _ => ui.label("The clipboard watcher is not running. Check `klipp status`."),
                    };
                    for p in &status.problems {
                        ui.caption(&format!("⚠ {p}"));
                    }
                }
                _ => {
                    ui.heading("Done");
                    ui.label("Press the shortcut anywhere to open klipp.");
                    ui.space(6.0);
                    for line in [
                        "Enter pastes · Shift+Enter picks a format · Ctrl+Enter only copies",
                        "Tab or Shift+←/→ switches tabs · Ctrl+click or Shift+↑/↓ picks several",
                        "Ctrl+P adds to favorites · Shift+Del deletes · Ctrl+E edits",
                        "Type / to search templates · Ctrl+, opens the settings",
                    ] {
                        ui.secondary(line);
                    }
                    ui.space(6.0);
                    ui.caption("Everything can be changed later in the settings.");
                }
            });
        });
        ui.horizontal(|ui| {
            if self.step > 0 && ui.button("Back").clicked() {
                self.step -= 1;
            }
            ui.horizontal_right(|ui| {
                let last = self.step + 1 == STEPS;
                if ui.prominent_button(if last { "Start" } else { "Next" }).clicked() || ui.ctx.input.take_key(rust_glass::input::Key::Enter) {
                    if last {
                        finish(cfg);
                        *changed = true;
                        done = Some(Done::Finished);
                    } else {
                        self.step += 1;
                    }
                }
                if !last && ui.add(Button::new("Skip").plain()).clicked() {
                    finish(cfg);
                    *changed = true;
                    done = Some(Done::Finished);
                }
            });
        });
        done
    }
}
