//! Settings page. Every field of the configuration can be changed here; each
//! plugin draws its own section. Changes are saved shortly after they are
//! made and the daemon is told to reload.

use klipp_core::config::{Config, PasteKey, Performance, ThemeMode};
use klipp_core::formats::BUILTINS;
use klipp_core::ipc::Status;
use klipp_core::rules::{self, Rule};
use klipp_core::secrets::{SecretFilter, SecretPattern, default_patterns};
use rust_glass::prelude::*;

use crate::plugins::Plugin;
use crate::style::ACCENTS;

#[derive(Default)]
pub struct State {
    ignored: Option<String>,
    terminals: Option<String>,
    new_pattern: (String, String),
    pattern_test: String,
    rule_test: String,
    confirm_clear: bool,
}

#[derive(Default)]
pub struct Out {
    pub changed: bool,
    pub clear_history: bool,
    pub onboarding: bool,
}

fn toggle_row(ui: &mut Ui, title: &str, v: &mut bool, changed: &mut bool) {
    Row { icon: None, title }.show(ui, |ui| *changed |= ui.add(Toggle::new(v)).changed());
}

fn list_editor(ui: &mut Ui, buf: &mut Option<String>, list: &mut Vec<String>, hint: &str, changed: &mut bool) {
    let text = buf.get_or_insert_with(|| list.join("\n"));
    let w = ui.available_width();
    if ui.add(TextEdit::new(text).hint(hint).rows(4).width(w)).changed() {
        *list = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
        *changed = true;
    }
}

pub fn show(ui: &mut Ui, cfg: &mut Config, plugins: &mut [Box<dyn Plugin>], st: &mut State, status: &Status) -> Out {
    let mut out = Out::default();
    let c = &mut out.changed;

    ScrollArea::new().id("settings").fade(8.0, 16.0).show(ui, |ui| {
        ui.heading("Settings");
        ui.caption(&format!("Saved to {}", klipp_core::paths::config_file().display()));
        ui.space(6.0);

        // ----- Plugins -----
        ui.collapsing("Tabs and plugins", |ui| {
            ui.caption("Each tab is a plugin. Turn them on or off, change their order and their settings. Clipboard is always on.");
            let order = cfg.plugins.ordered();
            let mut new_order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
            for (pos, id) in order.iter().enumerate() {
                let Some(p) = plugins.iter_mut().find(|p| p.id() == *id) else { continue };
                ui.scope_id(Id::new(("plugin", *id)), |ui| {
                    ui.card(|ui| {
                        ui.horizontal(|ui| {
                            let mut on = cfg.plugins.enabled(id);
                            ui.add_enabled(*id != "history", |ui| {
                                if ui.add(Toggle::new(&mut on)).changed() {
                                    cfg.plugins.set_enabled(id, on);
                                    *c = true;
                                }
                            });
                            ui.strong(p.title());
                            ui.horizontal_right(|ui| {
                                if pos + 1 < order.len() && ui.add(Button::icon_only(Icon::ChevronDown).plain().small()).tip(ui, "Move right").clicked() {
                                    new_order.swap(pos, pos + 1);
                                    *c = true;
                                }
                                if pos > 0 && ui.add(Button::icon_only(Icon::ChevronUp).plain().small()).tip(ui, "Move left").clicked() {
                                    new_order.swap(pos, pos - 1);
                                    *c = true;
                                }
                            });
                        });
                        ui.caption(p.description());
                        ui.collapsing(&format!("{} settings", p.title()), |ui| {
                            *c |= p.settings(ui, cfg);
                        });
                    });
                });
            }
            if new_order != cfg.plugins.order {
                cfg.plugins.order = new_order;
            }
            let titles: Vec<&str> = order.iter().filter(|id| cfg.plugins.enabled(id)).filter_map(|id| plugins.iter().find(|p| p.id() == *id).map(|p| p.title())).collect();
            let ids: Vec<&str> = order.iter().copied().filter(|id| cfg.plugins.enabled(id)).collect();
            let mut start = ids.iter().position(|i| *i == cfg.plugins.start_tab).unwrap_or(0);
            Row { icon: None, title: "Tab shown first" }.show(ui, |ui| {
                if (ComboBox { selected: &mut start, options: &titles, width: 150.0 }).show(ui) {
                    cfg.plugins.start_tab = ids[start].to_string();
                    *c = true;
                }
            });
        });

        // ----- History -----
        ui.collapsing("History", |ui| {
            let h = &mut cfg.history;
            let mut max = h.max_items as i32;
            Row { icon: None, title: "Clips kept (favorites not counted)" }.show(ui, |ui| *c |= ui.add(Stepper { value: &mut max, range: 10..=5000 }).changed());
            h.max_items = max as usize;
            let mut days = h.max_age_days as f32;
            Row { icon: None, title: "Forget after (days, 0 = never)" }.show(ui, |ui| *c |= ui.add(DragValue::new(&mut days).range(0.0..=3650.0).speed(0.5).suffix(" d")).changed());
            h.max_age_days = days.round() as u32;
            toggle_row(ui, "Save images", &mut h.save_images, c);
            let mut mb = (h.max_image_bytes / (1024 * 1024)) as f32;
            Row { icon: None, title: "Largest image" }.show(ui, |ui| *c |= ui.add(DragValue::new(&mut mb).range(1.0..=200.0).suffix(" MB")).changed());
            h.max_image_bytes = (mb.round() as usize).max(1) * 1024 * 1024;
            let mut kb = (h.max_text_bytes / 1024) as f32;
            Row { icon: None, title: "Longest text" }.show(ui, |ui| *c |= ui.add(DragValue::new(&mut kb).range(1.0..=65536.0).speed(16.0).suffix(" KB")).changed());
            h.max_text_bytes = (kb.round() as usize).max(1) * 1024;
            toggle_row(ui, "Pasting an old clip moves it to the top", &mut h.move_to_top_on_paste, c);
            toggle_row(ui, "Ignore whitespace-only text", &mut h.ignore_blank, c);
            ui.space(4.0);
            if ui.add(Button::new("Clear history…").icon(Icon::Trash).tinted(Color::RED)).clicked() {
                st.confirm_clear = true;
            }
        });

        // ----- Privacy -----
        ui.collapsing("Privacy and secrets", |ui| {
            let p = &mut cfg.privacy;
            ui.caption("Four layers keep secrets out: password manager flags, ignored apps, patterns, and the pause button.");
            toggle_row(ui, "Skip clips flagged by password managers", &mut p.respect_password_hints, c);
            ui.strong("Ignored apps");
            ui.caption("One per line. Matches the window class or app id, ignoring case.");
            list_editor(ui, &mut st.ignored, &mut p.ignored_apps, "keepassxc", c);
            toggle_row(ui, "Skip text that looks like keys and tokens", &mut p.filter_patterns, c);
            toggle_row(ui, "Skip single random-looking tokens", &mut p.entropy_check, c);
            ui.collapsing("Patterns", |ui| {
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
                ui.space(4.0);
                ui.horizontal(|ui| {
                    ui.add(TextEdit::new(&mut st.new_pattern.0).hint("Name").width(110.0));
                    ui.add(TextEdit::new(&mut st.new_pattern.1).hint("Regex").width(170.0));
                });
                let valid = rules::validate(&st.new_pattern.1);
                if let Err(e) = &valid
                    && !st.new_pattern.1.is_empty()
                {
                    ui.caption(&format!("Invalid: {}", e.lines().last().unwrap_or(e)));
                }
                ui.horizontal(|ui| {
                    let ok = valid.is_ok() && !st.new_pattern.0.trim().is_empty() && !st.new_pattern.1.is_empty();
                    ui.add_enabled(ok, |ui| {
                        if ui.add(Button::new("Add pattern").icon(Icon::Plus)).clicked() {
                            p.patterns.push(SecretPattern { name: st.new_pattern.0.trim().into(), pattern: std::mem::take(&mut st.new_pattern.1), enabled: true });
                            st.new_pattern.0.clear();
                            *c = true;
                        }
                    });
                    if ui.add(Button::new("Restore defaults").plain()).clicked() {
                        p.patterns = default_patterns();
                        *c = true;
                    }
                });
                ui.space(4.0);
                ui.add(TextEdit::new(&mut st.pattern_test).hint("Test: paste something here").width(ui.available_width()));
                if !st.pattern_test.is_empty() {
                    let verdict = SecretFilter::new(&p.patterns, p.entropy_check).check(&st.pattern_test);
                    ui.caption(&match verdict {
                        Some(why) => format!("Would be skipped: {why}"),
                        None => "Would be saved.".into(),
                    });
                }
            });
        });

        // ----- Paste -----
        ui.collapsing("Pasting", |ui| {
            let p = &mut cfg.paste;
            toggle_row(ui, "Paste right away (off: only copy)", &mut p.auto_paste, c);
            let keys = [PasteKey::CtrlV, PasteKey::CtrlShiftV, PasteKey::ShiftInsert];
            let mut k = keys.iter().position(|x| *x == p.key).unwrap_or(0);
            Row { icon: None, title: "Paste key" }.show(ui, |ui| {
                if ui.add(Segmented::new(&mut k, &["Ctrl+V", "Ctrl+Shift+V", "Shift+Ins"]).fit()).changed() {
                    p.key = keys[k];
                    *c = true;
                }
            });
            let mut delay = p.delay_ms as f32;
            Row { icon: None, title: "Wait before pasting" }.show(ui, |ui| *c |= ui.add(DragValue::new(&mut delay).range(0.0..=2000.0).speed(5.0).suffix(" ms")).changed());
            p.delay_ms = delay.round() as u64;
            toggle_row(ui, "Also set the primary selection", &mut p.set_primary, c);
            ui.strong("Terminals (get Ctrl+Shift+V)");
            list_editor(ui, &mut st.terminals, &mut p.terminal_apps, "konsole", c);
            if !status.paste_ready {
                ui.caption("Pasting is off: klippd cannot open /dev/uinput. Run the installer's permission step (see Setup).");
            }
        });

        // ----- Formats -----
        ui.collapsing("Paste formats", |ui| {
            ui.caption("Shift+Enter lists these. Starred ones come first, in the order starred. Hidden ones are left out.");
            for b in BUILTINS {
                ui.scope_id(Id::new(("fmt-set", b.id)), |ui| {
                    ui.horizontal(|ui| {
                        let mut vis = cfg.formats.is_visible(b.id, b.default_visible);
                        if ui.add(Toggle::new(&mut vis).scale(0.8)).changed() {
                            cfg.formats.set_visible(b.id, vis);
                            *c = true;
                        }
                        ui.label(b.name);
                        ui.horizontal_right(|ui| {
                            let fav = cfg.formats.is_favorite(b.id);
                            let mut btn = Button::icon_only(Icon::Star).plain().small();
                            if fav {
                                btn = btn.selected(true);
                            }
                            if ui.add(btn).tip(ui, "Pin to top").clicked() {
                                cfg.formats.toggle_favorite(b.id);
                                *c = true;
                            }
                        });
                    });
                });
            }
        });

        // ----- Rules -----
        ui.collapsing("Own rules (regex)", |ui| {
            ui.caption("A rule replaces every match of its pattern; $1 or ${name} insert capture groups. It shows up among the formats. Each run stops after 250 ms.");
            ui.add(TextEdit::new(&mut st.rule_test).hint("Test text").width(ui.available_width()));
            let mut remove = None;
            for (i, r) in cfg.rules.iter_mut().enumerate() {
                ui.scope_id(Id::new(("rule", i)), |ui| {
                    ui.card(|ui| {
                        ui.horizontal(|ui| {
                            *c |= ui.add(Toggle::new(&mut r.enabled).scale(0.8)).changed();
                            *c |= ui.add(TextEdit::new(&mut r.name).hint("Name").width(190.0)).changed();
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
                        } else if !st.rule_test.is_empty() {
                            let res = rules::apply(r, &st.rule_test, rules::DEFAULT_TIMEOUT);
                            ui.caption(&match res {
                                Ok(s) => format!("→ {}", crate::style::clamp_text(&s, 2, 60)),
                                Err(e) => format!("→ {e}"),
                            });
                        }
                    });
                });
            }
            if let Some(i) = remove {
                cfg.rules.remove(i);
                *c = true;
            }
            if ui.add(Button::new("Add rule").icon(Icon::Plus)).clicked() {
                cfg.rules.push(Rule { name: format!("Rule {}", cfg.rules.len() + 1), pattern: String::new(), replacement: String::new(), enabled: true });
                *c = true;
            }
        });

        // ----- Hotkey -----
        ui.collapsing("Shortcut", |ui| {
            let h = &mut cfg.hotkey;
            Row { icon: None, title: "Preferred" }.show(ui, |ui| *c |= ui.add(TextEdit::new(&mut h.trigger).width(130.0)).changed());
            Row { icon: None, title: "Fallback (X11)" }.show(ui, |ui| *c |= ui.add(TextEdit::new(&mut h.fallback).width(130.0)).changed());
            toggle_row(ui, "Register through the desktop portal (Wayland)", &mut h.use_portal, c);
            ui.caption(&if status.hotkey.is_empty() {
                "No shortcut is active. Bind the command `klipp toggle` to a key in the system settings, or run Setup.".to_string()
            } else {
                format!("Active: {}. On KDE it can be changed in System Settings → Keyboard → Shortcuts. Takes effect after restarting klippd.", status.hotkey)
            });
        });

        // ----- Appearance -----
        ui.collapsing("Appearance", |ui| {
            let u = &mut cfg.ui;
            let modes = [Performance::Fast, Performance::Balanced, Performance::Pretty];
            let mut mode = modes.iter().position(|m| *m == u.performance).unwrap_or(1);
            Row { icon: None, title: "Performance" }.show(ui, |ui| {
                if ui.add(Segmented::new(&mut mode, &["Fast", "Balanced", "Pretty"]).fit()).changed() {
                    u.performance = modes[mode];
                    *c = true;
                }
            });
            ui.caption(match u.performance {
                Performance::Fast => "Fast: the popup stays loaded in the background and opens in a few milliseconds. Short animations. Uses some extra memory while hidden.",
                Performance::Balanced => "Balanced: started on each use and gone afterwards. Quick animations.",
                Performance::Pretty => "Pretty: started on each use, liquid animations and a short opening animation.",
            });
            Row { icon: None, title: "Animation speed" }.show(ui, |ui| *c |= ui.add(Slider::new(&mut u.animation_speed, 0.5..=3.0).width(150.0)).changed());
            toggle_row(ui, "Prefer the integrated GPU", &mut u.low_power_gpu, c);
            let themes = [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark];
            let mut t = themes.iter().position(|x| *x == u.theme).unwrap_or(0);
            Row { icon: None, title: "Theme" }.show(ui, |ui| {
                if ui.add(Segmented::new(&mut t, &["System", "Light", "Dark"]).fit()).changed() {
                    u.theme = themes[t];
                    *c = true;
                }
            });
            Row { icon: None, title: "Accent" }.show(ui, |ui| {
                for (name, col) in ACCENTS {
                    let r = ui.alloc_interact(vec2(20.0, 20.0), Sense::Click);
                    let selected = u.accent == *name;
                    let mut p = ui.painter();
                    p.fill(r.rect, Corner::Capsule, *col);
                    if selected {
                        p.stroke(r.rect.expand(2.5), Corner::Capsule, 2.0, *col);
                    }
                    if r.clicked() {
                        u.accent = name.to_string();
                        *c = true;
                    }
                }
            });
            Row { icon: None, title: "Text size" }.show(ui, |ui| *c |= ui.add(Slider::new(&mut u.font_size, 11.0..=20.0).step(1.0).width(150.0)).changed());
            Row { icon: None, title: "Glass tint" }.show(ui, |ui| *c |= ui.add(Slider::new(&mut u.frost, 0.0..=1.0).width(150.0)).changed());
            toggle_row(ui, "Increased contrast", &mut u.high_contrast, c);
            toggle_row(ui, "Glass window with rounded corners", &mut u.window_glass, c);
            ui.add_enabled(u.window_glass, |ui| {
                Row { icon: None, title: "Corner radius" }.show(ui, |ui| *c |= ui.add(Slider::new(&mut u.corner_radius, 0.0..=32.0).step(1.0).width(150.0)).changed());
                Row { icon: None, title: "Window opacity" }.show(ui, |ui| *c |= ui.add(Slider::new(&mut u.window_opacity, 0.3..=1.0).width(150.0)).changed());
            });
            ui.caption("On KDE Plasma the desktop behind the window is blurred. Drag the window by the handle at the top or by the bottom line.");
            Row { icon: None, title: "Width" }.show(ui, |ui| *c |= ui.add(DragValue::new(&mut u.width).range(320.0..=1200.0).speed(2.0).suffix(" pt")).changed());
            Row { icon: None, title: "Height" }.show(ui, |ui| *c |= ui.add(DragValue::new(&mut u.height).range(360.0..=1400.0).speed(2.0).suffix(" pt")).changed());
            toggle_row(ui, "Open at the mouse pointer", &mut u.follow_mouse, c);
            toggle_row(ui, "Close when focus moves away", &mut u.close_on_blur, c);
            toggle_row(ui, "Show the app a clip came from", &mut u.show_source_app, c);
            toggle_row(ui, "Show how long ago", &mut u.show_times, c);
            ui.caption("Size and placement apply the next time the popup opens.");
        });

        // ----- About -----
        ui.collapsing("About and setup", |ui| {
            ui.label(&format!("klipp {}  ·  daemon {}", env!("CARGO_PKG_VERSION"), if status.version.is_empty() { "not running" } else { &status.version }));
            ui.caption(&format!("Clipboard: {} · {} clips · paste {}", status.backend, status.items, if status.paste_ready { "ready" } else { "copy only" }));
            for p in &status.problems {
                ui.caption(&format!("⚠ {p}"));
            }
            ui.caption(&format!("History: {}", klipp_core::paths::data_dir().display()));
            if ui.add(Button::new("Run the setup guide again").icon(Icon::Sliders)).clicked() {
                out.onboarding = true;
            }
        });
        ui.space(30.0);
    });

    let mut open = st.confirm_clear;
    let picked = alert(ui.ctx, Id::new("confirm-clear"), &mut open, "Clear the history?", "Favorites are kept. This cannot be undone.", &["Cancel", "Clear"]);
    st.confirm_clear = open;
    if picked == Some(1) {
        out.clear_history = true;
    }
    out
}
