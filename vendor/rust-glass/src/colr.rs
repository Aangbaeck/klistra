//! COLRv1 color glyphs, drawn on the CPU with tiny-skia. (klistra fork)
//!
//! swash draws bitmap (CBDT, sbix) and COLRv0 emoji, but not COLRv1, the
//! vector format with gradients that Fedora ships Noto Color Emoji in. skrifa
//! walks a glyph's paint graph and calls the [`ColorPainter`] below for each
//! step: transforms, clips to glyph outlines or boxes, fills with solid colors
//! or gradients, and layers merged with a blend mode. The result is a straight
//! (not premultiplied) RGBA image placed like a swash image, so it goes into
//! the same atlas as every other glyph and is drawn once per size.

use skrifa::color::{Brush, ColorGlyphFormat, ColorPainter, ColorStop, CompositeMode, Extend, Transform as FontTransform};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::types::BoundingBox;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia as sk;

/// A rendered color glyph. `left` and `top` place it like a swash image: the
/// image's top left corner is `left` pixels right of the pen and `top` pixels
/// above the baseline.
pub struct ColorImage {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub rgba: Vec<u8>,
}

/// Largest side of a color glyph image, in pixels.
const MAX_SIDE: f32 = 512.0;

/// Whether the font has COLRv1 glyphs at all.
pub fn has_colr_v1(data: &[u8], index: u32) -> bool {
    FontRef::from_index(data, index).ok().and_then(|f| f.colr().ok()).is_some_and(|c| c.version() >= 1)
}

/// Draws COLRv1 glyph `glyph` at `px` pixels per em. None when the glyph has
/// no COLRv1 paint (so swash can try) or nothing to show.
pub fn render(data: &[u8], index: u32, glyph: u16, px: f32) -> Option<ColorImage> {
    let font = FontRef::from_index(data, index).ok()?;
    let gid = GlyphId::new(glyph as u32);
    let cg = font.color_glyphs().get_with_format(gid, ColorGlyphFormat::ColrV1)?;
    let upem = f32::from(font.head().ok()?.units_per_em());
    let scale = px / upem;
    let loc = LocationRef::default();
    // The glyph's clip box, or the em square on the advance as a fallback.
    let bb = cg.bounding_box(loc, Size::unscaled()).unwrap_or_else(|| {
        let advance = font.glyph_metrics(Size::unscaled(), loc).advance_width(gid).unwrap_or(upem);
        BoundingBox { x_min: 0.0, y_min: -0.25 * upem, x_max: advance, y_max: 0.95 * upem }
    });
    let left = (bb.x_min * scale).floor();
    let right = (bb.x_max * scale).ceil();
    let top = (bb.y_max * scale).ceil();
    let bottom = (bb.y_min * scale).floor();
    let (w, h) = (right - left, top - bottom);
    if w < 1.0 || h < 1.0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let (w, h) = (w as u32, h as u32);
    let palette: Vec<sk::Color> = font
        .color_palettes()
        .get(0)
        .map(|p| p.colors().iter().map(|c| sk::Color::from_rgba8(c.red, c.green, c.blue, c.alpha)).collect())
        .unwrap_or_default();
    // Font units (y up) to image pixels (y down).
    let base = sk::Transform::from_row(scale, 0.0, 0.0, -scale, -left, top);
    let mut p = Painter {
        font: &font,
        palette,
        size: (w, h),
        transforms: vec![base],
        clips: vec![None],
        layers: vec![(sk::Pixmap::new(w, h)?, CompositeMode::SrcOver)],
    };
    cg.paint(loc, &mut p).ok()?;
    let (pixmap, _) = p.layers.pop()?;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    let mut any = false;
    for px in pixmap.pixels() {
        let c = px.demultiply();
        any |= c.alpha() > 0;
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    any.then_some(ColorImage { width: w, height: h, left: left as i32, top: top as i32, rgba })
}

struct Painter<'a> {
    font: &'a FontRef<'a>,
    palette: Vec<sk::Color>,
    size: (u32, u32),
    transforms: Vec<sk::Transform>,
    /// None: no clip yet.
    clips: Vec<Option<sk::Mask>>,
    layers: Vec<(sk::Pixmap, CompositeMode)>,
}

impl Painter<'_> {
    fn transform(&self) -> sk::Transform {
        *self.transforms.last().unwrap()
    }

    fn clip(&self) -> Option<&sk::Mask> {
        self.clips.last().and_then(|c| c.as_ref())
    }

    /// Clips further drawing to `path` (in font units) within the current clip.
    fn push_clip_path(&mut self, path: Option<sk::Path>) {
        let (w, h) = self.size;
        let ts = self.transform();
        let mask = path.and_then(|p| p.transform(ts)).and_then(|path| match self.clip() {
            Some(cur) => {
                let mut m = cur.clone();
                m.intersect_path(&path, sk::FillRule::Winding, true, sk::Transform::identity());
                Some(m)
            }
            None => {
                let mut m = sk::Mask::new(w, h)?;
                m.fill_path(&path, sk::FillRule::Winding, true, sk::Transform::identity());
                Some(m)
            }
        });
        // An empty or broken path clips everything away.
        self.clips.push(Some(mask.unwrap_or_else(|| sk::Mask::new(w, h).unwrap())));
    }

    fn color(&self, palette_index: u16, alpha: f32) -> sk::Color {
        // 0xFFFF is the text color; emoji do not use it, so plain black.
        let mut c = self.palette.get(palette_index as usize).copied().unwrap_or(sk::Color::BLACK);
        c.apply_opacity(alpha);
        c
    }

    fn stops(&self, stops: &[ColorStop]) -> Vec<(f32, sk::Color)> {
        let mut v: Vec<(f32, sk::Color)> = stops.iter().map(|s| (s.offset, self.color(s.palette_index, s.alpha))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    fn fill_with(&mut self, shader: sk::Shader) {
        let (w, h) = self.size;
        let paint = sk::Paint { shader, anti_alias: false, ..Default::default() };
        let rect = sk::Rect::from_xywh(0.0, 0.0, w as f32, h as f32).unwrap();
        let clip = self.clips.last().cloned().flatten();
        let target = &mut self.layers.last_mut().unwrap().0;
        target.fill_rect(rect, &paint, sk::Transform::identity(), clip.as_ref());
    }

    /// A sweep gradient, which tiny-skia lacks: the color for each pixel from
    /// its angle around `c` in font space.
    fn fill_sweep(&mut self, c: (f32, f32), start: f32, end: f32, stops: &[(f32, sk::Color)], extend: Extend) {
        let (w, h) = self.size;
        let Some(inv) = self.transform().invert() else { return };
        let Some(mut tmp) = sk::Pixmap::new(w, h) else { return };
        let span = end - start;
        if span.abs() < 1e-6 || stops.is_empty() {
            return;
        }
        let data = tmp.pixels_mut();
        for y in 0..h {
            for x in 0..w {
                let mut p = sk::Point::from_xy(x as f32 + 0.5, y as f32 + 0.5);
                inv.map_point(&mut p);
                let mut a = (p.y - c.1).atan2(p.x - c.0).to_degrees();
                if a < 0.0 {
                    a += 360.0;
                }
                let t = extend_t((a - start) / span, extend);
                data[(y * w + x) as usize] = lookup(stops, t).premultiply().to_color_u8();
            }
        }
        let clip = self.clips.last().cloned().flatten();
        let target = &mut self.layers.last_mut().unwrap().0;
        target.draw_pixmap(0, 0, tmp.as_ref(), &sk::PixmapPaint::default(), sk::Transform::identity(), clip.as_ref());
    }
}

/// `t` after the gradient's extend mode, in 0..=1.
fn extend_t(t: f32, extend: Extend) -> f32 {
    match extend {
        Extend::Repeat => t - t.floor(),
        Extend::Reflect => {
            let m = t.rem_euclid(2.0);
            if m > 1.0 { 2.0 - m } else { m }
        }
        _ => t.clamp(0.0, 1.0),
    }
}

/// The color at `t` between sorted stops, interpolated in straight RGBA.
fn lookup(stops: &[(f32, sk::Color)], t: f32) -> sk::Color {
    let first = stops[0];
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
            let mix = |a: f32, b: f32| a + (b - a) * f;
            return sk::Color::from_rgba(mix(c0.red(), c1.red()), mix(c0.green(), c1.green()), mix(c0.blue(), c1.blue()), mix(c0.alpha(), c1.alpha())).unwrap_or(c1);
        }
    }
    stops[stops.len() - 1].1
}

fn spread(e: Extend) -> sk::SpreadMode {
    match e {
        Extend::Repeat => sk::SpreadMode::Repeat,
        Extend::Reflect => sk::SpreadMode::Reflect,
        _ => sk::SpreadMode::Pad,
    }
}

/// Stops spread over 0..=1, as tiny-skia wants them, and where the original
/// 0 and 1 fall in that range (for moving the gradient's ends to match).
fn normalized(stops: &[(f32, sk::Color)]) -> (Vec<sk::GradientStop>, f32, f32) {
    let lo = stops.first().map_or(0.0, |s| s.0).min(0.0);
    let hi = stops.last().map_or(1.0, |s| s.0).max(1.0);
    let span = (hi - lo).max(1e-6);
    let v = stops.iter().map(|(o, c)| sk::GradientStop::new((o - lo) / span, *c)).collect();
    (v, lo, hi)
}

fn blend(mode: CompositeMode) -> sk::BlendMode {
    use CompositeMode as C;
    use sk::BlendMode as B;
    match mode {
        C::Clear => B::Clear,
        C::Src => B::Source,
        C::Dest => B::Destination,
        C::DestOver => B::DestinationOver,
        C::SrcIn => B::SourceIn,
        C::DestIn => B::DestinationIn,
        C::SrcOut => B::SourceOut,
        C::DestOut => B::DestinationOut,
        C::SrcAtop => B::SourceAtop,
        C::DestAtop => B::DestinationAtop,
        C::Xor => B::Xor,
        C::Plus => B::Plus,
        C::Screen => B::Screen,
        C::Overlay => B::Overlay,
        C::Darken => B::Darken,
        C::Lighten => B::Lighten,
        C::ColorDodge => B::ColorDodge,
        C::ColorBurn => B::ColorBurn,
        C::HardLight => B::HardLight,
        C::SoftLight => B::SoftLight,
        C::Difference => B::Difference,
        C::Exclusion => B::Exclusion,
        C::Multiply => B::Multiply,
        C::HslHue => B::Hue,
        C::HslSaturation => B::Saturation,
        C::HslColor => B::Color,
        C::HslLuminosity => B::Luminosity,
        _ => B::SourceOver,
    }
}

struct PathPen(sk::PathBuilder);

impl OutlinePen for PathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to(cx0, cy0, x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

impl ColorPainter for Painter<'_> {
    fn push_transform(&mut self, t: FontTransform) {
        let t = sk::Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy);
        let cur = self.transform();
        self.transforms.push(cur.pre_concat(t));
    }

    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        let path = self.font.outline_glyphs().get(glyph_id).and_then(|g| {
            let mut pen = PathPen(sk::PathBuilder::new());
            g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).ok()?;
            pen.0.finish()
        });
        self.push_clip_path(path);
    }

    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        let path = sk::Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max).map(sk::PathBuilder::from_rect);
        self.push_clip_path(path);
    }

    fn pop_clip(&mut self) {
        if self.clips.len() > 1 {
            self.clips.pop();
        }
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let ts = self.transform();
        match brush {
            Brush::Solid { palette_index, alpha } => {
                let c = self.color(palette_index, alpha);
                self.fill_with(sk::Shader::SolidColor(c));
            }
            Brush::LinearGradient { p0, p1, color_stops, extend } => {
                let stops = self.stops(color_stops);
                if stops.is_empty() {
                    return;
                }
                let (st, lo, hi) = normalized(&stops);
                let at = |t: f32| sk::Point::from_xy(p0.x + (p1.x - p0.x) * t, p0.y + (p1.y - p0.y) * t);
                match sk::LinearGradient::new(at(lo), at(hi), st, spread(extend), ts) {
                    Some(sh) => self.fill_with(sh),
                    None => self.fill_with(sk::Shader::SolidColor(stops[stops.len() - 1].1)),
                }
            }
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                let stops = self.stops(color_stops);
                if stops.is_empty() || r1 <= 0.0 {
                    return;
                }
                // tiny-skia's radial gradient starts at a point (radius 0).
                // With r0 > 0, move the stops out so that 0 lands on r0.
                let k = (r0 / r1).clamp(0.0, 1.0);
                let moved: Vec<(f32, sk::Color)> = stops.iter().map(|(o, c)| (k + o * (1.0 - k), *c)).collect();
                let (st, lo, hi) = normalized(&moved);
                let radius = r1 * hi;
                let _ = lo;
                match sk::RadialGradient::new(sk::Point::from_xy(c0.x, c0.y), sk::Point::from_xy(c1.x, c1.y), radius, st, spread(extend), ts) {
                    Some(sh) => self.fill_with(sh),
                    None => self.fill_with(sk::Shader::SolidColor(stops[stops.len() - 1].1)),
                }
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                let stops = self.stops(color_stops);
                self.fill_sweep((c0.x, c0.y), start_angle, end_angle, &stops, extend);
            }
        }
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        let (w, h) = self.size;
        if let Some(p) = sk::Pixmap::new(w, h) {
            self.layers.push((p, mode));
        }
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let (top, mode) = self.layers.pop().unwrap();
        let paint = sk::PixmapPaint { blend_mode: blend(mode), ..Default::default() };
        self.layers.last_mut().unwrap().0.draw_pixmap(0, 0, top.as_ref(), &paint, sk::Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use skrifa::MetadataProvider;

    /// Renders a row of emoji from the font in $KLISTRA_COLR_FONT to the PNG in
    /// $KLISTRA_COLR_OUT, for comparing by eye with the bitmap font:
    /// `cargo test -p rust-glass --release colr_sheet -- --ignored`
    #[test]
    #[ignore]
    fn colr_sheet() {
        let font_path = std::env::var("KLISTRA_COLR_FONT").expect("KLISTRA_COLR_FONT");
        let out = std::env::var("KLISTRA_COLR_OUT").expect("KLISTRA_COLR_OUT");
        let data = std::fs::read(font_path).unwrap();
        assert!(super::has_colr_v1(&data, 0));
        let font = skrifa::FontRef::new(&data).unwrap();
        let emoji = "😀😂😍🥳😎🤔👍🙏❤🔥🎉⭐🌈🦄🐍🍢🍕🚀🌍🎨";
        let px = 96.0;
        let cell = 128u32;
        let n = emoji.chars().count() as u32;
        let mut sheet = tiny_skia::Pixmap::new(cell * 10, cell * n.div_ceil(10)).unwrap();
        sheet.fill(tiny_skia::Color::WHITE);
        let started = std::time::Instant::now();
        for (i, ch) in emoji.chars().enumerate() {
            let gid = font.charmap().map(ch).expect("glyph");
            let img = super::render(&data, 0, gid.to_u32() as u16, px).expect("rendered");
            let mut pm = tiny_skia::Pixmap::new(img.width, img.height).unwrap();
            for (d, s) in pm.pixels_mut().iter_mut().zip(img.rgba.chunks(4)) {
                *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
            }
            let (x, y) = ((i as u32 % 10) * cell, (i as u32 / 10) * cell);
            // Baseline at 100 px down the cell.
            sheet.draw_pixmap(x as i32 + 16 + img.left, y as i32 + 100 - img.top, pm.as_ref(), &Default::default(), tiny_skia::Transform::identity(), None);
        }
        eprintln!("{} glyphs in {:?}", n, started.elapsed());
        sheet.save_png(out).unwrap();
    }
}
