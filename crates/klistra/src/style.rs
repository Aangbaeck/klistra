//! Look of the popup: theme from the settings, the backdrop the glass
//! bends, and small drawing helpers shared by the plugins.

use klistra_core::config::{Config, ThemeMode};
use rust_glass::prelude::*;

use crate::i18n::{tr, trf};

/// The favorite star: yellow, whatever the accent.
pub const STAR: Color = Color::hex(0xF5B800);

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
    // The chosen font, switched only when the setting changes.
    let font_id = Id::new("klistra-applied-font");
    let applied: Option<String> = ctx.try_get::<Option<String>>(font_id).flatten();
    if applied.as_deref() != Some(cfg.ui.font.as_str()) {
        ctx.text.set_sans(&cfg.ui.font);
        ctx.set(font_id, Some(cfg.ui.font.clone()));
    }
    let t = &mut ctx.theme;
    t.dark = dark;
    t.accent = accent(&cfg.ui.accent);
    t.frost = cfg.ui.frost.clamp(0.0, 1.0);
    // In a translucent window the backdrop measurement sees premultiplied,
    // too dark colors; glass controls take the app's theme instead.
    t.adaptive = false;
    t.high_contrast = cfg.ui.high_contrast;
    // Quick, but with the liquid motion of the glass controls.
    let (reduce, speed) = (false, 1.9);
    t.reduce_transparency = false;
    t.reduce_motion = reduce;
    t.motion_speed = speed * cfg.ui.animation_speed.clamp(0.25, 4.0);
    t.body = cfg.ui.font_size.clamp(11.0, 20.0);
    t.caption = (t.body - 2.0).max(10.0);
    let f = cfg.ui.density.factor();
    t.spacing = (6.0 * f).round().max(3.0);
    t.card_pad = vec2((18.0 * f.max(0.66)).round(), (16.0 * f).round().max(8.0));
}

pub fn is_dark(cfg: &Config) -> bool {
    match cfg.ui.theme {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::Auto => system_dark(),
    }
}

static BLUR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set from the daemon's status: whether KWin blurs behind the window.
pub fn set_blur(on: bool) {
    BLUR.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the desktop blurs what is behind the window.
pub fn blur_available() -> bool {
    BLUR.load(std::sync::atomic::Ordering::Relaxed)
}

/// Without blur a see-through window shows sharp text from behind, so it
/// stays mostly opaque.
pub fn no_blur_floor(opacity: f32) -> f32 {
    if blur_available() { opacity } else { opacity.max(0.92) }
}

/// Shape of the window body.
pub struct Body {
    pub glass: bool,
    pub radius: f32,
    pub opacity: f32,
    pub look: String,
}

impl Body {
    pub fn from(cfg: &Config) -> Body {
        let glass = cfg.ui.window_glass;
        Body { glass, radius: if glass { cfg.ui.corner_radius.clamp(0.0, 40.0) } else { 0.0 }, opacity: no_blur_floor(cfg.ui.window_opacity.clamp(0.3, 1.0)), look: cfg.ui.look.clone() }
    }
}

/// The window's own backdrop: what the glass controls bend. With window
/// glass on, it is a translucent rounded body over the desktop (blurred by
/// KWin on Plasma), painted with the chosen theme and a light rim; outside the corners
/// the window is fully transparent.
pub fn backdrop(ctx: &mut Context, body: &Body) {
    let dark = ctx.theme.dark;
    let accent = ctx.theme.accent;
    let s = ctx.screen;
    let a = if body.glass { body.opacity } else { 1.0 };
    ctx.window_corner = body.radius;
    let bottom = crate::themes::get(&body.look).scene(dark).bottom;
    ctx.clear = if body.glass { Color::TRANSPARENT } else { Color::hex(bottom) };
    let shape = if body.glass { s } else { s.expand(64.0) };
    let corner = Corner::Radius(body.radius);
    let w = s.width();
    let card = crate::themes::get(&body.look).scene(dark).card;
    ctx.set(card_id(), Color::hex(card.0).alpha(card.1));
    let mut p = ctx.background();
    let mask = p.add_mask(s, corner, false, rust_glass::paint::Feather::default());
    let scene = crate::themes::get(&body.look).scene(dark);
    p.with_mask(if body.glass { mask } else { 0 }, |p| {
        if body.glass && a < 0.78 {
            // Behind the tabs and search the window is at least 78% opaque,
            // so their glass has something to bend; it fades into the body.
            let top = Color::hex(scene.band);
            let extra = 0.78 - a;
            p.gradient(Rect::from_min_size(s.min, vec2(w, 150.0)), corner, top.alpha(extra), top.alpha(0.0), vec2(0.0, 1.0));
        }
        crate::themes::paint(p, shape, corner, scene, dark, accent, a, 1.0);
        if body.glass {
            let sheen = Rect::from_min_size(s.min, vec2(w, 90.0));
            p.gradient(sheen, corner, Color::white(if dark { 0.05 } else { 0.30 }), Color::white(0.0), vec2(0.0, 1.0));
        }
    });
    if body.glass {
        p.stroke(s.shrink(0.5), Corner::Radius((body.radius - 0.5).max(0.0)), 1.0, Color::white(if dark { 0.16 } else { 0.7 }));
    }
}

/// Small capsule at the top center that shows the window can be dragged.
pub fn grabber(ui: &mut Ui, r: Rect, hovered: bool) {
    let dark = ui.ctx.theme.dark;
    let base = if dark { Color::white(0.42) } else { Color::black(0.28) };
    let c = if hovered { ui.ctx.theme.accent } else { base };
    let h = Rect::from_center_size(r.center(), vec2(if hovered { 52.0 } else { 44.0 }, 5.0));
    ui.painter().fill(h, Corner::Capsule, c);
}

/// Height of the band at the top of a borderless window that moves it.
pub const TITLE_BAND: f32 = 24.0;

/// Moving and resizing a borderless window: a press on empty background
/// moves it (the top band shows the move pointer and a handle), and with
/// `resizable` the edges and corners resize it with matching pointers.
/// Call at the start of a frame, before the widgets.
pub fn chrome(ctx: &mut Context, resizable: bool) {
    use rust_glass::context::{Cursor, HostCmd, ResizeEdge as E};
    let s = ctx.screen;
    let Some(p) = ctx.input.pointer else { return };
    if resizable {
        let (edge, corner) = (7.0, 18.0);
        let (l, r, t, b) = (p.x - s.min.x, s.max.x - p.x, p.y - s.min.y, s.max.y - p.y);
        let e = match () {
            _ if l < corner && t < corner && (l < edge || t < edge) => Some(E::NW),
            _ if r < corner && t < corner && (r < edge || t < edge) => Some(E::NE),
            _ if l < corner && b < corner && (l < edge || b < edge) => Some(E::SW),
            _ if r < corner && b < corner && (r < edge || b < edge) => Some(E::SE),
            _ if l < edge => Some(E::W),
            _ if r < edge => Some(E::E),
            _ if t < edge => Some(E::N),
            _ if b < edge => Some(E::S),
            _ => None,
        };
        if let Some(e) = e {
            ctx.cursor = Cursor::Resize(e);
            if ctx.input.pressed {
                ctx.host.push(HostCmd::DragResize(e));
            }
            return;
        }
    }
    // Only the top band moves the window; a press elsewhere on the
    // background does nothing.
    if ctx.pointer_on_background() && p.y - s.min.y < TITLE_BAND + 8.0 {
        ctx.cursor = Cursor::Move;
        if ctx.input.pressed {
            ctx.drag_window();
        }
    }
}

/// The handle at the top center, lit while the pointer is in the top band.
pub fn title_handle(ctx: &mut Context, center_x: f32) {
    let s = ctx.screen;
    let lit = ctx.input.pointer.is_some_and(|p| p.y - s.min.y < TITLE_BAND + 8.0) && ctx.pointer_on_background();
    let r = Rect::from_center_size(vec2(center_x, s.min.y + 11.0), vec2(80.0, 12.0));
    region(ctx, "title-handle", r, |ui| grabber(ui, r, lit));
}

/// Background of a list row: accent tint when selected, faint when hovered.
/// Id of the "navigating by keyboard" flag in the context's memory.
fn keyboard_id() -> Id {
    Id::new("klistra-keyboard-nav")
}

/// Marks keyboard navigation: until the mouse moves again, the row under a
/// still pointer is not treated as hovered.
pub fn set_keyboard_nav(ctx: &mut Context, on: bool) {
    ctx.set(keyboard_id(), on);
}

/// `hovered`, unless the user is moving with the keyboard and the mouse is still.
pub fn pointer_hover(ui: &mut Ui, hovered: bool) -> bool {
    hovered && !ui.ctx.get::<bool>(keyboard_id())
}

/// The theme's fill for rows, set by `backdrop` each frame.
fn card_id() -> Id {
    Id::new("klistra-card-fill")
}

pub fn row_fill(ui: &mut Ui, r: Rect, selected: bool, hovered: bool) {
    let hovered = pointer_hover(ui, hovered);
    let accent = ui.ctx.theme.accent;
    let dark = ui.ctx.theme.dark;
    let base = ui.ctx.try_get::<Color>(card_id()).unwrap_or(if dark { Color::white(0.05) } else { Color::white(0.55) });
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

/// A clip picked among several: its place in the order, on the accent color.
pub fn mark_badge(ui: &mut Ui, center: Vec2, n: usize) {
    let st = TextStyle::new(11.0).weight(Weight::Bold);
    let l = ui.layout_text(&n.to_string(), &st);
    let r = Rect::from_center_size(center, vec2(20.0, 20.0));
    let a = ui.ctx.theme.accent;
    let mut p = ui.painter();
    p.fill(r, Corner::Capsule, a);
    p.text_centered(r, &l, Color::WHITE, 1.0);
}

/// "now", "5 min", "3 h", "2 d", or a date.
pub fn ago(ms: i64) -> String {
    let s = (klistra_core::now_ms() - ms).max(0) / 1000;
    match s {
        0..=59 => tr("now").into(),
        60..=3599 => trf("{n} min", &[("n", &(s / 60).to_string())]),
        3600..=86_399 => trf("{n} h", &[("n", &(s / 3600).to_string())]),
        86_400..=604_799 => trf("{n} d", &[("n", &(s / 86_400).to_string())]),
        _ => chrono::DateTime::from_timestamp_millis(ms).map_or_else(String::new, |d| {
            use chrono::Datelike;
            let d = d.with_timezone(&chrono::Local);
            format!("{} {}", d.day(), tr(MONTHS[d.month0() as usize]))
        }),
    }
}

/// Short month names, for dates older than a week.
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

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
    let (icon, color, help) = meta(title);
    let top = ui.next_pos();
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, 40.0));
    let ib = Rect::from_center_size(vec2(r.min.x + 14.0, r.center().y), Vec2::splat(28.0));
    let l = ui.layout_text(title, &TextStyle::new(ui.ctx.theme.body));
    let c = ui.surface.text();
    let mut p = ui.painter();
    p.gradient(ib, 8.0, color.lerp(Color::WHITE, 0.14), color, vec2(0.0, 1.0));
    p.icon(ib.center(), 17.0, icon, Color::WHITE);
    p.text(vec2(r.min.x + 40.0, r.center().y - l.size.y * 0.5), &l, c);
    drop(p);
    let width = width.min(w - l.size.x - 80.0).max(80.0);
    let h = ui.ctx.theme.control_height;
    let at = Rect::from_min_size(vec2(r.max.x - width, r.center().y - h * 0.5), vec2(width, h));
    ui.in_rect(("segmented-row", title), at, f);
    info(ui, top, title, help);
}

/// Icon, icon color and explanation of a setting, by its English title.
/// The explanation is English; `meta` translates it.
const META: &[(&str, Icon, Color, &str)] = &[
    ("Language", Icon::Mail, Color::BLUE, "Language of klistra's own text. Automatic follows the desktop's language. Default: Automatic."),
    ("Animation speed", Icon::Play, Color::PURPLE, "How fast the popup's animations run. 1 is normal, 2 twice as fast. Default: 1."),
    ("Open at the mouse pointer", Icon::ChevronsUpDown, Color::BLUE, "Place the popup at the mouse pointer (X11, and on KDE through klistra's KWin script). Default: on."),
    ("Close instantly", Icon::Flash, Color::ORANGE, "Skip the desktop's closing animation for klistra's windows, so they are gone at once. Off: KDE animates the close as for other windows. Default: on."),
    ("Newest clip at the bottom", Icon::ChevronsUpDown, Color::TEAL, "The clipboard list runs from the bottom up, with the search field at the bottom, so the newest clip is right by it. Off: newest at the top, search at the top. Default: off."),
    ("Close when focus moves away", Icon::Close, GRAY, "Close the popup when you click another window. Default: on."),
    ("Icon in the system tray", Icon::Bell, Color::TEAL, "Show klistra in the system tray, with Open, Settings, Setup guide and Quit. Takes effect when klistrad restarts. Default: on."),
    ("Light or dark", Icon::Moon, Color::INDIGO, "Every theme has a light and a dark version. Follow the desktop's setting, or choose one. Default: Dark."),
    ("Accent", Icon::Palette, Color::PINK, "Color of selections, links and prominent buttons. Default: the theme's own accent."),
    ("Increased contrast", Icon::Sun, Color::YELLOW, "Stronger edges on glass and controls. Default: on."),
    ("Rounded, translucent window", Icon::Drop, Color::TEAL, "Rounded corners and a see-through background; on KDE Plasma the desktop behind is blurred. Off: an opaque rectangle. Default: on."),
    ("Corner radius", Icon::Window, Color::BLUE, "Roundness of the window corners in points. Default: 18."),
    ("Window opacity", Icon::Eye, Color::INDIGO, "How much of the desktop shows through the window, 0.3 (much) to 1 (none). Default: 1."),
    ("Glass tint of controls", Icon::Drop, Color::PURPLE, "0 is clear glass, 1 fully tinted, for the search field, tabs and buttons. Default: 1."),
    ("Text size", Icon::Pencil, Color::ORANGE, "Body text size in points. Default: 14."),
    ("Density", Icon::Pencil, Color::TEAL, "How much room rows and cards get around their text. Compact fits more clips; Spacious is calmer. Default: Normal."),
    ("Font", Icon::Pencil, Color::PURPLE, "The font of klistra's text. Click a font to use it; it applies at once. Default: Noto Sans, or the desktop's interface font if that is not installed."),
    ("Width", Icon::ChevronRight, Color::BLUE, "Width of the popup window in points. You can also drag the popup's edges; it remembers the size. Default: 460."),
    ("Height", Icon::ChevronDown, Color::BLUE, "Height of the popup window in points. You can also drag the popup's edges; it remembers the size. Default: 600."),
    ("Show the app a clip came from", Icon::Window, GRAY, "Show the source app (such as firefox) under each clip. Default: off."),
    ("Show how long ago", Icon::Calendar, GRAY, "Show the age of each clip (now, 5 min, 2 d). Default: off."),
    ("Show how often a clip was pasted", Icon::Copy, GRAY, "Show how many times you pasted a clip (pasted 2×). Default: off."),
    ("Clips a password manager marks as secret", Icon::Eye, Color::RED, "Password managers mark copied passwords. Such clips are secrets: in memory only, masked, for the time set under Secrets; with 0 minutes they are never even read. Off: they are saved like any other clip. Default: on."),
    ("Text that looks like a key or token", Icon::Warning, Color::RED, "Patterns for API keys, tokens, private keys and URLs with passwords, listed below. Off: copied text is not checked at all. Default: on."),
    ("Keep secrets in memory for", Icon::Eye, Color::ORANGE, "Secrets you copy stay in klistra for this long, so you can paste them again. They are kept in memory only, never written to disk, shown masked, and gone after a restart. 0: never kept. Default: 10 min."),
    ("Single random-looking words", Icon::Warning, Color::ORANGE, "One-word texts that look like generated passwords (mixed characters, high randomness) are secrets. Needs the patterns above turned on. Default: on."),
    ("Preferred", Icon::Keyboard, Color::INDIGO, "Key that opens klistra, such as SUPER+V. Applies when klistrad restarts. Default: SUPER+V."),
    ("Shortcut", Icon::Keyboard, Color::INDIGO, "Key that opens klistra, such as SUPER+V. Applies when klistrad restarts. Default: SUPER+V."),
    ("Fallback (X11)", Icon::Keyboard, GRAY, "Used on X11 when the preferred key is taken. Default: CTRL+ALT+V."),
    ("Register through the desktop portal (Wayland)", Icon::Link, Color::BLUE, "Ask the desktop for the shortcut through the XDG GlobalShortcuts portal. Default: on."),
    ("Paste right away (off: only copy)", Icon::Check, Color::GREEN, "After choosing a clip, press the paste key in the app you came from. Off: the clip is only copied. Default: on."),
    ("Paste key", Icon::Keyboard, Color::ORANGE, "The key klistra presses to paste. Terminals listed below always get Ctrl+Shift+V. Default: Ctrl+V."),
    ("Wait before pasting", Icon::Calendar, Color::PURPLE, "Pause between closing the popup and pasting, so focus is back in the app. Default: 60 ms."),
    ("Between picked clips", Icon::Layers, Color::BLUE, "Put between clips pasted together (picked with Ctrl+click or Shift+Up/Down). \\n is a new line, \\t a tab. Default: \\n."),
    ("Also set the primary selection (middle click)", Icon::Copy, GRAY, "Also put the clip where middle click pastes from. Default: off."),
    ("Clips kept (favorites not counted)", Icon::Layers, Color::BLUE, "How many clips the history keeps; the oldest are dropped. Favorites are always kept. Default: 1000."),
    ("Newest clips kept in memory", Icon::Flash, Color::ORANGE, "The newest clips are held whole in the daemon's memory; the rest are read from disk when needed. Default: 10."),
    ("Forget after (days, 0 = never)", Icon::Calendar, GRAY, "Drop clips older than this. 0 keeps them until the count limit. Default: 0."),
    ("Save images", Icon::Photo, Color::GREEN, "Keep copied images in the history. Default: on."),
    ("Largest image", Icon::Photo, Color::ORANGE, "Larger images are not saved. Default: 38 MB."),
    ("Largest image for OCR", Icon::Photo, Color::ORANGE, "Larger images are not read with OCR. Default: 40 megapixels."),
    ("Longest text", Icon::Pencil, Color::ORANGE, "Longer texts are not saved. Default: 4 MB."),
    ("Pasting an old clip moves it to the top", Icon::ChevronUp, Color::BLUE, "A clip you paste becomes the newest. Default: on."),
    ("Ignore whitespace-only text", Icon::Minus, GRAY, "Do not save clips that are only spaces and line breaks. Default: on."),
    ("Read text in copied images", Icon::Search, Color::TEAL, "Run OCR (Tesseract) on copied images so their text is searchable and can be pasted. Default: on."),
    ("Images whose text looks like a key or token", Icon::Warning, Color::RED, "If OCR finds a key or password in a screenshot, the image is removed. Default: on."),
    ("Image thumbnails", Icon::Photo, Color::GREEN, "Show small previews of image clips. Default: on."),
    ("Fuzzy search", Icon::Search, Color::PURPLE, "If nothing matches, also match letters in order with gaps (hlwd finds hello world). Default: on."),
    ("Templates in search results", Icon::Layers, Color::INDIGO, "Templates show up when you search the clipboard tab. Default: on."),
    ("Preview lines", Icon::ChevronsUpDown, GRAY, "Lines of text shown per clip. Default: 2."),
    ("Also show them in the clipboard tab", Icon::Star, Color::YELLOW, "Favorites also appear in the clipboard tab, in time order with a yellow star. Default: on."),
    ("Search prefix", Icon::Search, Color::INDIGO, "Typing this first in the clipboard tab searches only templates. Default: /."),
    ("Skin tone", Icon::User, Color::ORANGE, "Skin tone used for emoji that have one. Default: none."),
    ("Cell size", Icon::Grid, Color::BLUE, "Size of the emoji grid cells in points. Default: 50."),
    ("Show recently used first", Icon::Star, Color::YELLOW, "Recently used emoji come first. Default: on."),
    ("Recent emoji kept", Icon::Layers, GRAY, "How many recent emoji are remembered. Default: 24."),
    ("Provider", Icon::Share, Color::BLUE, "Where GIFs come from: Klipy, GIPHY or any Tenor compatible service. Default: Klipy."),
    ("API key", Icon::Eye, Color::RED, "Your key from the GIF provider. Stored in the config file."),
    ("Base URL (optional)", Icon::Link, GRAY, "Another API address, such as your own proxy that holds the key. Empty: the provider's own."),
    ("Customer id", Icon::User, GRAY, "Anonymous id some providers ask for. The lightning button makes a random one."),
    ("Content rating", Icon::Eye, Color::ORANGE, "Highest rating of GIFs shown. Default: R."),
    ("Locale", Icon::Mail, GRAY, "Language and region sent to the provider, such as en_US or sv_SE. The setup guide sets the desktop's. Default: en_US."),
    ("Paste as", Icon::Copy, Color::TEAL, "The GIF itself on the clipboard (with its link as text), or only the link, which chat apps unfurl. Default: GIF file."),
    ("Results per page", Icon::Grid, GRAY, "GIFs loaded at a time. Default: 24."),
    ("Play the selected GIF", Icon::Play, Color::GREEN, "Animate the GIF under the cursor or selection. Default: on."),
];

/// Gray of settings without a color of their own.
const GRAY: Color = Color::gray(0.55);

/// Icon, icon color and explanation of a setting, by its title (English or
/// in the current language).
pub fn meta(title: &str) -> (Icon, Color, &'static str) {
    META.iter()
        .find(|e| e.0 == title || tr(e.0) == title)
        .map_or((Icon::Sliders, GRAY, ""), |&(_, icon, color, help)| (icon, color, tr(help)))
}

/// A settings row: colored icon, title, a small info mark with the
/// explanation as a tooltip, and the control at the end.
pub fn row(ui: &mut Ui, title: &str, trailing: impl FnOnce(&mut Ui)) {
    let (icon, color, help) = meta(title);
    let top = ui.next_pos();
    Row { icon: Some((icon, color)), title }.show(ui, trailing);
    info(ui, top, title, help);
}

thread_local! {
    /// Rows drawn this frame: title, top left, title width. The settings page
    /// reads them to place reset marks next to changed settings.
    static ROWS: std::cell::RefCell<Vec<(String, Vec2, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Rows drawn so far this frame.
pub fn rows_len() -> usize {
    ROWS.with(|r| r.borrow().len())
}

/// Rows drawn since the last call.
pub fn take_rows() -> Vec<(String, Vec2, f32)> {
    ROWS.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// The info mark after a row title, with `help` as its tooltip.
fn info(ui: &mut Ui, top: Vec2, title: &str, help: &str) {
    let tw = ui.layout_text(title, &TextStyle::new(ui.ctx.theme.body)).size.x;
    ROWS.with(|r| r.borrow_mut().push((title.to_string(), top, tw)));
    if help.is_empty() {
        return;
    }
    let at = Rect::from_center_size(vec2(top.x + 40.0 + tw + 14.0, top.y + 20.0), vec2(18.0, 18.0));
    let id = ui.make_id(("info", title));
    let r = ui.interact(id, at, Sense::Hover);
    let c = if r.hovered { ui.ctx.theme.accent } else { ui.surface.tertiary() };
    ui.painter().icon(at.center(), 13.0, Icon::Info, c);
    if r.hovered {
        tooltip(ui.ctx, id, at, help);
    }
}

/// Text being typed into a number field, kept while the field has focus.
#[derive(Clone, Default)]
struct NumberEdit {
    text: String,
    editing: bool,
}

/// A number you type in, with its unit after it. Values in `range` apply
/// while typing; anything else is clamped when the field loses focus.
/// Returns true when the value changed.
pub fn number(ui: &mut Ui, key: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, unit: &str) -> bool {
    let id = ui.make_id(("number", key));
    let mut st: NumberEdit = ui.ctx.get(id);
    let shown = |v: f32| if v.fract().abs() < 1e-4 { format!("{}", v.round() as i64) } else { format!("{v:.2}") };
    if !st.editing {
        st.text = shown(*value);
    }
    let before = *value;
    let r = ui.add(TextEdit::new(&mut st.text).width(92.0));
    let parsed = st.text.trim().replace(',', ".").parse::<f32>().ok();
    if r.changed()
        && let Some(n) = parsed
        && range.contains(&n)
    {
        *value = n;
    }
    if st.editing && !r.focused {
        // Leaving the field: clamp what was typed, or keep the old value.
        if let Some(n) = parsed {
            *value = n.clamp(*range.start(), *range.end());
        }
        st.text = shown(*value);
    }
    st.editing = r.focused;
    // A fixed slot for the unit, so fields line up with and without one.
    let at = ui.alloc(vec2(34.0, ui.ctx.theme.control_height));
    if !unit.is_empty() {
        let l = ui.layout_text(unit.trim(), &TextStyle::new(ui.ctx.theme.body));
        let c = ui.surface.secondary();
        ui.painter().text(vec2(at.min.x + 6.0, at.center().y - l.size.y * 0.5), &l, c);
    }
    ui.ctx.set(id, st);
    (*value - before).abs() > f32::EPSILON
}

/// Bytes as B, KB or MB.
/// The package (apt) installed the udev rule for /dev/uinput; it applies
/// after the next login, with no command to run.
pub fn packaged_udev_rule() -> bool {
    std::path::Path::new("/usr/lib/udev/rules.d/70-klistra-uinput.rules").exists()
}

pub fn bytes(n: usize) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// Zoom of an image preview: level and the image point at the view's center.
#[derive(Clone, Copy)]
struct Zoom {
    level: f32,
    center: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom { level: 1.0, center: vec2(0.5, 0.5) }
    }
}

/// The part of an image to show in `display`, zoomed with the wheel around
/// the pointer (1x to 10x). `wheel` is this frame's vertical scroll.
pub fn zoom_uv(ctx: &mut Context, key: Id, display: Rect, wheel: f32) -> Rect {
    let mut z: Zoom = ctx.get(key);
    // Zoom around the pointer when it is on the picture, else the center.
    let p = ctx.input.pointer.filter(|p| display.contains(*p)).unwrap_or(display.center());
    if wheel != 0.0 {
        let old = z.level;
        let new = (old * (wheel * 0.004).exp()).clamp(1.0, 10.0);
        // Keep the image point under the pointer where it is.
        let rel = vec2((p.x - display.min.x) / display.width(), (p.y - display.min.y) / display.height());
        let at = z.center + (rel - vec2(0.5, 0.5)) / old;
        z.center = at - (rel - vec2(0.5, 0.5)) / new;
        z.level = new;
    }
    let half = 0.5 / z.level;
    z.center = vec2(z.center.x.clamp(half, 1.0 - half), z.center.y.clamp(half, 1.0 - half));
    ctx.set(key, z);
    Rect::from_center_size(z.center, vec2(1.0 / z.level, 1.0 / z.level))
}

/// Forgets the zoom of an image preview.
pub fn zoom_reset(ctx: &mut Context, key: Id) {
    ctx.set(key, Zoom::default());
}

/// Id under which the list hands the wheel to an open image preview.
pub fn preview_wheel_id() -> Id {
    Id::new("klistra-preview-wheel")
}

/// Id under which a shortcut field records keys; set while one is recording.
fn recording_id() -> Id {
    Id::new("klistra-recording-shortcut")
}

/// True while a shortcut field waits for keys, so Escape does not close
/// the window.
pub fn recording(ctx: &mut Context) -> bool {
    ctx.try_get::<Option<Id>>(recording_id()).flatten().is_some()
}

/// A shortcut as SUPER+V: click, then press the keys. Escape cancels.
/// Returns true when a new shortcut was recorded.
pub fn shortcut_field(ui: &mut Ui, key: &str, value: &mut String, width: f32) -> bool {
    use rust_glass::input::Key;
    let id = ui.make_id(("shortcut", key));
    let active: Option<Id> = ui.ctx.try_get::<Option<Id>>(recording_id()).flatten();
    let recording = active == Some(id);
    let h = ui.ctx.theme.control_height;
    let r = ui.alloc(vec2(width, h));
    let resp = ui.interact(id, r, Sense::Click);
    let accent = ui.ctx.theme.accent;
    let dark = ui.ctx.theme.dark;
    let fill = if recording { accent.alpha(0.18) } else if resp.hovered { ui.surface.fill().alpha(1.0) } else { ui.surface.fill() };
    ui.painter().fill(r, Corner::Capsule, fill);
    if recording {
        ui.painter().stroke(r, Corner::Capsule, 1.5, accent);
    }
    let text = if recording { tr("Press the keys…").to_string() } else { value.replace('+', " + ") };
    let l = ui.layout_text(&text, &TextStyle::new(ui.ctx.theme.body).weight(if recording { Weight::Regular } else { Weight::Medium }));
    let fg = if recording { accent } else if dark { Color::white(0.92) } else { Color::black(0.85) };
    let ic = if recording { accent } else { ui.surface.secondary() };
    ui.painter().icon(vec2(r.min.x + 18.0, r.center().y), 14.0, Icon::Keyboard, ic);
    ui.painter().text(vec2(r.min.x + 34.0, r.center().y - l.size.y * 0.5), &l, fg);
    if resp.hovered && !recording {
        tooltip(ui.ctx, id, r, tr("Click, then press the keys you want"));
    }
    if resp.clicked() {
        ui.ctx.set::<Option<Id>>(recording_id(), if recording { None } else { Some(id) });
        return false;
    }
    if !recording {
        return false;
    }
    ui.ctx.request_repaint();
    let keys = std::mem::take(&mut ui.ctx.input.keys);
    for (k, m) in keys {
        if k == Key::Escape {
            ui.ctx.set::<Option<Id>>(recording_id(), None);
            return false;
        }
        let name = match k {
            Key::Char(c) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase().to_string(),
            Key::Char(c) => c.to_string(),
            Key::Space => "SPACE".into(),
            Key::Enter => "RETURN".into(),
            Key::Tab => "TAB".into(),
            _ => continue,
        };
        // A shortcut needs a modifier, or it would swallow plain typing.
        if !(m.logo || m.ctrl || m.alt) {
            continue;
        }
        let mut parts = Vec::new();
        if m.logo {
            parts.push("SUPER".to_string());
        }
        if m.ctrl {
            parts.push("CTRL".to_string());
        }
        if m.alt {
            parts.push("ALT".to_string());
        }
        if m.shift {
            parts.push("SHIFT".to_string());
        }
        parts.push(name);
        *value = parts.join("+");
        ui.ctx.set::<Option<Id>>(recording_id(), None);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Titles of settings rows in the source: `row(ui, tr("…"))`,
    /// `toggle(ui, tr("…"), …)` and `segmented_row(ui, tr("…"), …)`.
    fn row_titles(src: &str) -> Vec<&str> {
        let mut out = Vec::new();
        for call in ["style::row(ui, tr(\"", "toggle(ui, tr(\"", "segmented_row(ui, tr(\""] {
            for (i, _) in src.match_indices(call) {
                let rest = &src[i + call.len()..];
                if let Some(end) = rest.find('"') {
                    out.push(&rest[..end]);
                }
            }
        }
        out
    }

    /// Every settings row has an icon and an explanation, so a renamed row
    /// does not lose its info mark, and no entry is left for a row that is gone.
    #[test]
    fn every_row_has_meta() {
        let sources = [
            include_str!("settings.rs"),
            include_str!("onboarding.rs"),
            include_str!("plugins/history.rs"),
            include_str!("plugins/favorites.rs"),
            include_str!("plugins/templates.rs"),
            include_str!("plugins/emoji.rs"),
            include_str!("plugins/gifs.rs"),
        ];
        let titles: Vec<&str> = sources.iter().flat_map(|s| row_titles(s)).collect();
        assert!(titles.contains(&"Keep secrets in memory for"), "titles not found: {titles:?}");
        let missing: Vec<&&str> = titles.iter().filter(|t| !META.iter().any(|m| m.0 == **t)).collect();
        assert!(missing.is_empty(), "rows without an entry in META: {missing:?}");
        let all = sources.concat();
        let stale: Vec<&str> = META.iter().map(|m| m.0).filter(|t| !all.contains(&format!("tr(\"{t}\")"))).collect();
        assert!(stale.is_empty(), "META entries for rows that are gone: {stale:?}");
    }
}
