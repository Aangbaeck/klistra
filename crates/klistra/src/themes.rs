//! Themes: the scene behind the glass, in a dark and a light version, and
//! the accent that suits it. The glass controls bend whatever is painted
//! here, so a scene keeps some color behind the tabs and the search field.

use rust_glass::Painter;
use rust_glass::paint::Feather;
use rust_glass::prelude::*;

/// Color of a glow: fixed, or the accent chosen in the settings.
#[derive(Clone, Copy)]
pub enum Tint {
    Hex(u32),
    Accent,
}

/// A soft blob of light: center and size as parts of the window, blur in pt.
#[derive(Clone, Copy)]
pub struct Glow {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub soft: f32,
    pub tint: Tint,
    pub alpha: f32,
}

const fn g(x: f32, y: f32, w: f32, h: f32, soft: f32, tint: Tint, alpha: f32) -> Glow {
    Glow { x, y, w, h, soft, tint, alpha }
}
const fn hx(v: u32) -> Tint {
    Tint::Hex(v)
}
const A: Tint = Tint::Accent;

/// Small dots of light: stars, sparks or fireflies.
#[derive(Clone, Copy)]
pub struct Dots {
    pub count: u32,
    pub color: u32,
    /// Gathered at the bottom (sparks) instead of the top (stars).
    pub rising: bool,
    pub brightness: f32,
}

pub struct Scene {
    pub top: u32,
    pub bottom: u32,
    /// Behind the tabs and search when the window is very see-through.
    pub band: u32,
    pub glows: &'static [Glow],
    pub dots: Option<Dots>,
    /// Drawn over the dots: hills, a horizon.
    pub front: &'static [Glow],
    /// Fill of the rows and cards, and its opacity.
    pub card: (u32, f32),
}

pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// Accent that goes with the theme, set when it is chosen.
    pub accent: &'static str,
    pub dark: Scene,
    pub light: Scene,
}

pub static THEMES: &[Theme] = &[
    Theme {
        id: "aurora",
        name: "Aurora",
        about: "Northern lights over a starry sky; soft daylight pastels.",
        accent: "blue",
        dark: Scene {
            top: 0x0B1026,
            bottom: 0x05060D,
            band: 0x10142A,
            glows: &[
                g(0.25, 0.06, 0.9, 0.06, 60.0, hx(0x2EE6A6), 0.50),
                g(0.80, 0.12, 0.8, 0.06, 70.0, hx(0x7A5CFF), 0.55),
                g(0.50, 0.20, 1.0, 0.05, 60.0, A, 0.35),
                g(0.30, 0.42, 0.9, 0.08, 70.0, hx(0x2EE6A6), 0.55),
                g(0.65, 0.36, 0.8, 0.07, 80.0, hx(0x30B0C7), 0.50),
                g(0.55, 0.52, 1.1, 0.10, 90.0, hx(0x7A5CFF), 0.55),
                g(0.20, 0.60, 0.7, 0.08, 90.0, hx(0xFF2D55), 0.35),
                g(0.85, 0.58, 0.6, 0.08, 80.0, A, 0.40),
            ],
            dots: Some(Dots { count: 70, color: 0xFFFFFF, rising: false, brightness: 1.0 }),
            front: &[g(0.35, 1.26, 1.9, 0.5, 40.0, hx(0x03040A), 0.75)],
            card: (0xFFFFFF, 0.05),
        },
        light: Scene {
            top: 0xF7F4FF,
            bottom: 0xE3ECF8,
            band: 0xF2EEFF,
            glows: &[
                g(0.15, 0.06, 0.8, 0.12, 80.0, hx(0xFFB38A), 0.55),
                g(0.80, 0.10, 0.7, 0.12, 80.0, hx(0x9DB8FF), 0.55),
                g(0.15, 0.20, 0.8, 0.25, 110.0, hx(0xFFB38A), 0.45),
                g(0.85, 0.35, 0.7, 0.25, 120.0, A, 0.35),
                g(0.40, 0.80, 0.9, 0.25, 120.0, hx(0x8EE3C8), 0.40),
                g(0.90, 0.95, 0.6, 0.20, 110.0, hx(0xAF52DE), 0.25),
            ],
            dots: None,
            front: &[],
            card: (0xFFFFFF, 0.55),
        },
    },
    Theme {
        id: "fjord",
        name: "Fjord",
        about: "Cold slate water under dark mountains; frost and pale ice.",
        accent: "#6E8FBF",
        dark: Scene {
            top: 0x1C2535,
            bottom: 0x0D1119,
            band: 0x1A2231,
            glows: &[
                g(0.30, 0.07, 0.9, 0.07, 70.0, hx(0x88C0D0), 0.56),
                g(0.80, 0.14, 0.7, 0.07, 70.0, hx(0x5E81AC), 0.77),
                g(0.55, 0.30, 1.0, 0.08, 90.0, hx(0x8FBCBB), 0.42),
                g(0.25, 0.48, 0.8, 0.10, 100.0, A, 0.42),
                g(0.75, 0.62, 0.9, 0.10, 100.0, hx(0x5E81AC), 0.49),
            ],
            dots: Some(Dots { count: 28, color: 0xD8E4F0, rising: false, brightness: 0.55 }),
            front: &[
                g(0.20, 1.10, 1.1, 0.32, 30.0, hx(0x0A0E16), 0.80),
                g(0.80, 1.16, 1.3, 0.36, 30.0, hx(0x080B12), 0.85),
            ],
            card: (0xA9C1DD, 0.07),
        },
        light: Scene {
            top: 0xF1F4F8,
            bottom: 0xDCE3EC,
            band: 0xECF0F5,
            glows: &[
                g(0.20, 0.06, 0.9, 0.12, 90.0, hx(0x88C0D0), 0.70),
                g(0.85, 0.12, 0.7, 0.12, 90.0, hx(0x81A1C1), 0.70),
                g(0.50, 0.45, 1.0, 0.20, 120.0, A, 0.28),
                g(0.30, 0.85, 0.9, 0.22, 120.0, hx(0x8FBCBB), 0.49),
            ],
            dots: None,
            front: &[],
            card: (0xF4F8FC, 0.55),
        },
    },
    Theme {
        id: "ember",
        name: "Ember",
        about: "Glowing coals and rising sparks; warm sand by day.",
        accent: "#E07A4F",
        dark: Scene {
            top: 0x17110F,
            bottom: 0x0A0706,
            band: 0x1C1411,
            glows: &[
                g(0.25, 0.06, 0.9, 0.06, 70.0, hx(0xFFC46B), 0.49),
                g(0.80, 0.13, 0.7, 0.07, 70.0, hx(0xE0475B), 0.56),
                g(0.50, 0.40, 1.0, 0.10, 100.0, A, 0.28),
                g(0.30, 0.95, 1.2, 0.20, 90.0, hx(0xFF7A2F), 0.77),
                g(0.75, 1.00, 1.0, 0.18, 90.0, hx(0xE0475B), 0.63),
            ],
            dots: Some(Dots { count: 34, color: 0xFFB060, rising: true, brightness: 0.9 }),
            front: &[],
            card: (0xFFC9A0, 0.06),
        },
        light: Scene {
            top: 0xFBF6EE,
            bottom: 0xF0E3D2,
            band: 0xF8F0E4,
            glows: &[
                g(0.20, 0.06, 0.9, 0.12, 90.0, hx(0xF2CC8F), 0.80),
                g(0.85, 0.12, 0.7, 0.12, 90.0, hx(0xFFB38A), 0.77),
                g(0.70, 0.55, 0.9, 0.22, 120.0, A, 0.31),
                g(0.25, 0.90, 1.0, 0.22, 120.0, hx(0xE07A5F), 0.42),
            ],
            dots: None,
            front: &[],
            card: (0xFFF8EE, 0.55),
        },
    },
    Theme {
        id: "moss",
        name: "Moss",
        about: "A forest at night with fireflies; sage and morning light.",
        accent: "#3FA37A",
        dark: Scene {
            top: 0x0F1A15,
            bottom: 0x060C09,
            band: 0x12201A,
            glows: &[
                g(0.25, 0.07, 0.9, 0.07, 70.0, hx(0x3FA37A), 0.70),
                g(0.80, 0.13, 0.7, 0.07, 70.0, hx(0x9BC53D), 0.42),
                g(0.60, 0.40, 1.0, 0.10, 100.0, hx(0x2E8B83), 0.49),
                g(0.25, 0.70, 0.9, 0.12, 100.0, A, 0.35),
            ],
            dots: Some(Dots { count: 22, color: 0xD7F36B, rising: true, brightness: 0.8 }),
            front: &[g(0.50, 1.18, 2.0, 0.40, 40.0, hx(0x040806), 0.80)],
            card: (0xC8F0D0, 0.06),
        },
        light: Scene {
            top: 0xF4F7EF,
            bottom: 0xE1EAD9,
            band: 0xF0F4EA,
            glows: &[
                g(0.20, 0.06, 0.9, 0.12, 90.0, hx(0xD8E2A6), 0.80),
                g(0.85, 0.12, 0.7, 0.12, 90.0, hx(0xA8C69F), 0.77),
                g(0.65, 0.55, 0.9, 0.22, 120.0, A, 0.28),
                g(0.30, 0.90, 1.0, 0.22, 120.0, hx(0x7FB8A4), 0.49),
            ],
            dots: None,
            front: &[],
            card: (0xFAFCF5, 0.55),
        },
    },
    Theme {
        id: "dusk",
        name: "Dusk",
        about: "Violet twilight with a last glow on the horizon; blossom pinks.",
        accent: "#D9488B",
        dark: Scene {
            top: 0x1B1333,
            bottom: 0x0B0815,
            band: 0x1E1536,
            glows: &[
                g(0.25, 0.06, 0.9, 0.06, 70.0, hx(0x6C4AB6), 0.80),
                g(0.80, 0.12, 0.7, 0.07, 70.0, hx(0xC1467E), 0.70),
                g(0.50, 0.35, 1.0, 0.10, 100.0, A, 0.35),
                g(0.50, 1.02, 1.6, 0.16, 80.0, hx(0xFF8E72), 0.77),
                g(0.20, 0.85, 0.8, 0.12, 90.0, hx(0xC1467E), 0.56),
            ],
            dots: Some(Dots { count: 40, color: 0xFFF2F8, rising: false, brightness: 0.8 }),
            front: &[],
            card: (0xF2C6FF, 0.06),
        },
        light: Scene {
            top: 0xFFF4F7,
            bottom: 0xF3E6F2,
            band: 0xFFEFF4,
            glows: &[
                g(0.20, 0.06, 0.9, 0.12, 90.0, hx(0xFFB3C7), 0.80),
                g(0.85, 0.12, 0.7, 0.12, 90.0, hx(0xC9B6FF), 0.77),
                g(0.70, 0.55, 0.9, 0.22, 120.0, A, 0.28),
                g(0.30, 0.92, 1.0, 0.22, 120.0, hx(0xFFD6A5), 0.63),
            ],
            dots: None,
            front: &[],
            card: (0xFFF7FA, 0.55),
        },
    },
    Theme {
        id: "lagoon",
        name: "Lagoon",
        about: "Deep sea water with light from above; shallows and sand.",
        accent: "#14A8A0",
        dark: Scene {
            top: 0x07232A,
            bottom: 0x021015,
            band: 0x0A262D,
            glows: &[
                g(0.30, 0.05, 1.0, 0.07, 70.0, hx(0x7DE2D1), 0.63),
                g(0.80, 0.12, 0.7, 0.07, 70.0, hx(0x2A6FDB), 0.70),
                g(0.40, 0.32, 0.9, 0.08, 90.0, hx(0x1FB5A8), 0.56),
                g(0.70, 0.55, 0.9, 0.10, 100.0, A, 0.35),
                g(0.30, 0.80, 1.0, 0.12, 100.0, hx(0x1E4FA0), 0.49),
            ],
            dots: Some(Dots { count: 26, color: 0xBFF5EC, rising: true, brightness: 0.45 }),
            front: &[],
            card: (0xA8F0E8, 0.06),
        },
        light: Scene {
            top: 0xF0FBF9,
            bottom: 0xDCEFF2,
            band: 0xEAF8F6,
            glows: &[
                g(0.20, 0.06, 0.9, 0.12, 90.0, hx(0x7DE2D1), 0.77),
                g(0.85, 0.12, 0.7, 0.12, 90.0, hx(0x9CC9FF), 0.70),
                g(0.65, 0.55, 0.9, 0.22, 120.0, A, 0.28),
                g(0.30, 0.95, 1.1, 0.20, 110.0, hx(0xFFE3A3), 0.70),
            ],
            dots: None,
            front: &[],
            card: (0xF7FFFE, 0.55),
        },
    },
    Theme {
        id: "graphite",
        name: "Graphite",
        about: "Quiet and neutral, no scenery: charcoal, or plain paper.",
        accent: "#7C8BA1",
        dark: Scene {
            top: 0x1A1B1F,
            bottom: 0x0F1012,
            band: 0x1C1D21,
            // Quiet, but with light and shade behind the tabs and the search
            // field, so their glass has something to bend.
            glows: &[
                g(0.18, 0.06, 0.55, 0.05, 40.0, hx(0xB8C0CC), 0.42),
                g(0.62, 0.08, 0.60, 0.05, 45.0, A, 0.32),
                g(0.92, 0.05, 0.40, 0.05, 40.0, hx(0x5C6575), 0.55),
                g(0.40, 0.17, 0.90, 0.04, 50.0, hx(0x9AA3B2), 0.20),
                g(0.70, 0.60, 1.0, 0.15, 120.0, A, 0.10),
            ],
            dots: None,
            front: &[],
            card: (0xFFFFFF, 0.05),
        },
        light: Scene {
            top: 0xF8F8F6,
            bottom: 0xEBEBE8,
            band: 0xF5F5F3,
            glows: &[
                g(0.18, 0.06, 0.55, 0.06, 45.0, hx(0xA9B1BE), 0.50),
                g(0.62, 0.08, 0.60, 0.05, 45.0, A, 0.28),
                g(0.92, 0.05, 0.40, 0.05, 40.0, hx(0xFFFFFF), 0.80),
                g(0.40, 0.17, 0.90, 0.04, 50.0, hx(0xC3C9D3), 0.35),
                g(0.70, 0.60, 1.0, 0.15, 120.0, A, 0.08),
            ],
            dots: None,
            front: &[],
            card: (0xFFFFFF, 0.7),
        },
    },
];

pub fn get(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

impl Theme {
    pub fn scene(&self, dark: bool) -> &Scene {
        if dark { &self.dark } else { &self.light }
    }
}

/// Paints `scene` into `r`. `alpha` is the window opacity; `scale` shrinks
/// blur and dots for a small preview (1 in the window itself).
pub fn paint(p: &mut Painter<'_>, r: Rect, corner: Corner, scene: &Scene, dark: bool, accent: Color, alpha: f32, scale: f32) {
    let (w, h) = (r.width(), r.height());
    let at = |x: f32, y: f32| vec2(r.min.x + w * x, r.min.y + h * y);
    let tint = |t: Tint| match t {
        Tint::Hex(v) => Color::hex(v),
        Tint::Accent => accent,
    };
    // Glows keep some strength in a very see-through window.
    let k = alpha.max(if dark { 0.65 } else { 0.6 });
    p.gradient(r, corner, Color::hex(scene.top).alpha(alpha), Color::hex(scene.bottom).alpha(alpha), vec2(0.0, 1.0));
    let glow = |p: &mut Painter<'_>, gl: &Glow, k: f32| {
        let rect = Rect::from_center_size(at(gl.x, gl.y), vec2(w * gl.w, h * gl.h));
        p.shadow(rect, Corner::Capsule, gl.soft * scale, tint(gl.tint).alpha(gl.alpha * k));
    };
    for gl in scene.glows {
        glow(p, gl, k);
    }
    if let Some(d) = scene.dots {
        // A fixed pattern, so the sky does not flicker between frames.
        let mut seed = 0x9E3779B9u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 10_000) as f32 / 10_000.0
        };
        let c = Color::hex(d.color);
        for _ in 0..d.count {
            let (x, spread, size, light) = (next(), next() * next(), 0.5 + next() * 0.9, 0.25 + next() * 0.6);
            let y = if d.rising { 1.0 - spread * 0.7 } else { spread * 0.6 };
            let rad = (size * scale).max(0.45);
            p.fill(Rect::from_center_size(at(x, y), Vec2::splat(rad * 2.0)), Corner::Round(rad), c.alpha(light * d.brightness * alpha));
        }
    }
    for gl in scene.front {
        glow(p, gl, alpha);
    }
}

/// A small picture of a theme for the settings, with its own mask.
pub fn swatch(p: &mut Painter<'_>, r: Rect, theme: &Theme, dark: bool) {
    let corner = Corner::Radius(10.0);
    let accent = crate::style::accent(theme.accent);
    let mask = p.add_mask(r, corner, false, Feather::default());
    p.with_mask(mask, |p| paint(p, r, corner, theme.scene(dark), dark, accent, 1.0, r.width() / 460.0));
}
