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
        let names = ["Plugins", "Shortcut", "Permissions", "Done"];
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
                    if status.hotkey.is_empty() {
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
                    ui.space(6.0);
                    style::row(ui, "Shortcut", |ui| *changed |= ui.add(TextEdit::new(&mut cfg.hotkey.trigger).width(130.0)).changed());
                    ui.caption("If no shortcut works, bind the command `klipp toggle` to a key in the system settings. It always works.");
                    if ui.add(Button::new("Restart klippd to apply").icon(Icon::Flash)).clicked() {
                        done = Some(Done::RestartDaemon);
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
                        cfg.onboarded = true;
                        *changed = true;
                        done = Some(Done::Finished);
                    } else {
                        self.step += 1;
                    }
                }
                if !last && ui.add(Button::new("Skip").plain()).clicked() {
                    cfg.onboarded = true;
                    *changed = true;
                    done = Some(Done::Finished);
                }
            });
        });
        done
    }
}
