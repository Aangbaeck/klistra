//! Look of the popup: theme from the settings, the backdrop the glass
//! bends, and small drawing helpers shared by the plugins.

use klipp_core::config::{Config, Performance, ThemeMode};
use rust_glass::prelude::*;

pub const ACCENTS: &[(&str, Color)] = &[
    ("blue", Color::BLUE),
    ("indigo", Color::INDIGO),
    ("purple", Color::PURPLE),
    ("pink", Color::PINK),
    ("red", Color::RED),
    ("orange", Color::ORANGE),
    ("yellow", Color::YELLOW),
    ("green", Color::GREEN),
    ("teal", Color::TEAL),
];

pub fn accent(name: &str) -> Color {
    if let Some(hex) = name.strip_prefix('#')
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        return Color::hex(v);
    }
    ACCENTS.iter().find(|a| a.0 == name).map_or(Color::BLUE, |a| a.1)
}

/// Dark mode of the desktop: the XDG color scheme through gsettings, KDE's
/// window color, or a GTK theme name ending in `-dark`.
pub fn system_dark() -> bool {
    if let Ok(t) = std::env::var("GTK_THEME") {
        return t.to_lowercase().contains("dark");
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let kde = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config")) + "/kdeglobals";
    if let Ok(s) = std::fs::read_to_string(kde) {
        let mut in_window = false;
        for line in s.lines() {
            if line.starts_with('[') {
                in_window = line == "[Colors:Window]";
            } else if in_window && let Some(v) = line.strip_prefix("BackgroundNormal=") {
                let rgb: Vec<f32> = v.split(',').filter_map(|c| c.trim().parse().ok()).collect();
                if rgb.len() >= 3 {
                    return (0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]) < 128.0;
                }
            }
        }
    }
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("dark"))
}

pub fn apply(ctx: &mut Context, cfg: &Config, dark: bool) {
    let t = &mut ctx.theme;
    t.dark = dark;
    t.accent = accent(&cfg.ui.accent);
    t.frost = cfg.ui.frost.clamp(0.0, 1.0);
    t.high_contrast = cfg.ui.high_contrast;
    let (reduce, speed) = match cfg.ui.performance {
        Performance::Fast => (true, 2.2),
        Performance::Balanced => (false, 1.7),
        Performance::Pretty => (false, 1.3),
    };
    t.reduce_transparency = false;
    t.reduce_motion = reduce;
    t.motion_speed = speed * cfg.ui.animation_speed.clamp(0.25, 4.0);
    t.body = cfg.ui.font_size.clamp(11.0, 20.0);
    t.caption = (t.body - 2.0).max(10.0);
    t.spacing = 6.0;
}

pub fn is_dark(cfg: &Config) -> bool {
    match cfg.ui.theme {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::Auto => system_dark(),
    }
}

/// Shape of the window body.
pub struct Body {
    pub glass: bool,
    pub radius: f32,
    pub opacity: f32,
}

impl Body {
    pub fn from(cfg: &Config) -> Body {
        let glass = cfg.ui.window_glass;
        Body { glass, radius: if glass { cfg.ui.corner_radius.clamp(0.0, 40.0) } else { 0.0 }, opacity: cfg.ui.window_opacity.clamp(0.3, 1.0) }
    }
}

/// The window's own backdrop: what the glass controls bend. With window
/// glass on, it is a translucent rounded body over the desktop (blurred by
/// KWin on Plasma), with two soft glows and a light rim; outside the corners
/// the window is fully transparent.
pub fn backdrop(ctx: &mut Context, body: &Body) {
    let dark = ctx.theme.dark;
    let accent = ctx.theme.accent;
    let s = ctx.screen;
    let a = if body.glass { body.opacity } else { 1.0 };
    ctx.clear = if body.glass { Color::TRANSPARENT } else if dark { Color::hex(0x0C0E14) } else { Color::hex(0xE4E8F1) };
    let (top, bottom) = if dark { (Color::hex(0x161A24), Color::hex(0x0C0E14)) } else { (Color::hex(0xF6F8FC), Color::hex(0xE2E7F0)) };
    let shape = if body.glass { s } else { s.expand(64.0) };
    let corner = Corner::Radius(body.radius);
    let mut p = ctx.background();
    let mask = p.add_mask(s, corner, false, rust_glass::paint::Feather::default());
    p.with_mask(if body.glass { mask } else { 0 }, |p| {
        p.gradient(shape, corner, top.alpha(a), bottom.alpha(a), vec2(0.0, 1.0));
        let glow = |c: Color, k: f32| c.alpha(k * if dark { 1.0 } else { 0.7 } * a.max(0.6));
        let w = s.width();
        p.shadow(Rect::from_center_size(vec2(s.min.x + w * 0.2, s.min.y + 120.0), vec2(w * 0.7, 160.0)), Corner::Capsule, 120.0, glow(accent, 0.45));
        p.shadow(Rect::from_center_size(vec2(s.max.x - w * 0.15, s.max.y - 140.0), vec2(w * 0.6, 160.0)), Corner::Capsule, 130.0, glow(Color::PURPLE.lerp(accent, 0.3), 0.30));
        if body.glass {
            // Light along the top edge and a thin rim, like a pane of glass.
            let sheen = Rect::from_min_size(s.min, vec2(s.width(), 90.0));
            p.gradient(sheen, corner, Color::white(if dark { 0.06 } else { 0.35 }), Color::white(0.0), vec2(0.0, 1.0));
        }
    });
    if body.glass {
        p.stroke(s.shrink(0.5), Corner::Radius((body.radius - 0.5).max(0.0)), 1.0, Color::white(if dark { 0.16 } else { 0.7 }));
    }
}

/// Small capsule at the top center that shows the window can be dragged.
pub fn grabber(ui: &mut Ui, r: Rect, hovered: bool) {
    let c = ui.surface.tertiary().fade(if hovered { 1.0 } else { 0.55 });
    let h = Rect::from_center_size(r.center(), vec2(if hovered { 44.0 } else { 36.0 }, 5.0));
    ui.painter().fill(h, Corner::Capsule, c);
}

/// Background of a list row: accent tint when selected, faint when hovered.
pub fn row_fill(ui: &mut Ui, r: Rect, selected: bool, hovered: bool) {
    let accent = ui.ctx.theme.accent;
    let dark = ui.ctx.theme.dark;
    let base = if dark { Color::white(0.05) } else { Color::white(0.55) };
    let c = if selected {
        accent.alpha(if dark { 0.30 } else { 0.22 })
    } else if hovered {
        if dark { Color::white(0.09) } else { Color::white(0.8) }
    } else {
        base
    };
    let mut p = ui.painter();
    p.fill(r, Corner::Radius(12.0), c);
    if selected {
        p.stroke(r, Corner::Radius(12.0), 1.2, accent.alpha(0.7));
    }
}

/// Small rounded number for quick keys.
pub fn badge(ui: &mut Ui, center: Vec2, text: &str) {
    let st = TextStyle::new(11.0).weight(Weight::Semibold);
    let l = ui.layout_text(text, &st);
    let r = Rect::from_center_size(center, vec2(18.0, 18.0));
    let dark = ui.ctx.theme.dark;
    let (bg, fg) = if dark { (Color::white(0.14), Color::white(0.85)) } else { (Color::black(0.07), Color::black(0.65)) };
    let mut p = ui.painter();
    p.fill(r, Corner::Radius(5.0), bg);
    p.text_centered(r, &l, fg, 1.0);
}

/// "now", "5 min", "3 h", "2 d", or a date.
pub fn ago(ms: i64) -> String {
    let s = (klipp_core::now_ms() - ms).max(0) / 1000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min", s / 60),
        3600..=86_399 => format!("{} h", s / 3600),
        86_400..=604_799 => format!("{} d", s / 86_400),
        _ => chrono::DateTime::from_timestamp_millis(ms).map_or_else(String::new, |d| d.with_timezone(&chrono::Local).format("%-d %b").to_string()),
    }
}

/// Cuts text to `lines` lines of about `chars` characters each.
pub fn clamp_text(text: &str, lines: usize, chars: usize) -> String {
    let mut out = Vec::new();
    for line in text.trim().lines().map(str::trim_end).filter(|l| !l.trim().is_empty()) {
        if out.len() == lines {
            if let Some(last) = out.last_mut() {
                let s: &mut String = last;
                if !s.ends_with('…') {
                    s.push('…');
                }
            }
            break;
        }
        let expanded = line.replace('\t', "    ");
        let mut l: String = expanded.chars().take(chars).collect();
        if expanded.chars().count() > chars {
            l.push('…');
        }
        out.push(l);
    }
    out.join("\n")
}

/// Centered message for empty lists.
pub fn empty(ui: &mut Ui, title: &str, detail: &str) {
    ui.space(40.0);
    let w = ui.available_width();
    ui.in_rect(("empty", title), Rect::from_min_size(ui.next_pos(), vec2(w, 80.0)), |ui| {
        ui.align = Align::Center;
        ui.strong(title);
        ui.secondary(detail);
    });
}

/// A stepper with its value shown beside it. Returns a response that says
/// whether the value changed.
pub fn stepper(ui: &mut Ui, value: &mut i32, range: std::ops::RangeInclusive<i32>) -> Response {
    let st = TextStyle::new(ui.ctx.theme.body).weight(Weight::Medium);
    let l = ui.layout_text(&value.to_string(), &st);
    let r = ui.alloc(vec2(l.size.x.max(28.0), ui.ctx.theme.control_height));
    let c = ui.surface.text();
    ui.painter().text_centered(r, &l, c, 1.0);
    ui.add(Stepper { value, range })
}

/// A settings row whose control is a segmented picker: the title on the
/// left and the picker at its own width on the right. (A `Row` sizes its end
/// from the previous frame, which squeezes a picker that has no width yet.)
pub fn segmented_row(ui: &mut Ui, title: &str, width: f32, f: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, 40.0));
    let l = ui.layout_text(title, &TextStyle::new(ui.ctx.theme.body));
    let c = ui.surface.text();
    ui.painter().text(vec2(r.min.x, r.center().y - l.size.y * 0.5), &l, c);
    let width = width.min(w - l.size.x - 16.0).max(80.0);
    let h = ui.ctx.theme.control_height;
    let at = Rect::from_min_size(vec2(r.max.x - width, r.center().y - h * 0.5), vec2(width, h));
    ui.in_rect(("segmented-row", title), at, f);
}
