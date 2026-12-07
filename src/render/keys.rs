//! Draws the keys pressed at a moment of the output timeline as caps on the canvas.

use super::gfx::*;
use crate::keys::{self, Finish, KeyStyle, Motion, Shown, Tone};
use crate::project::{Project, Rgb};
use tiny_skia::*;

/// Seconds the keys take to come in and to go.
const ENTER: f64 = 0.22;
const EXIT: f64 = 0.18;
/// Seconds a released cap takes to spring back up.
const RELEASE: f64 = 0.09;

/// Draw the keys showing at output time `t`, if any.
pub fn draw(canvas: &mut Pixmap, fonts: &Fonts, p: &Project, t: f64) {
    if !p.keys.visible || p.keys.presses.is_empty() {
        return;
    }
    let list = keys::shown(p);
    let Some(s) = keys::shown_at(&list, t) else {
        return;
    };
    draw_shown(canvas, fonts, &p.keys.style, s, t);
}

/// Draw one group of caps as it looks at `t`. Also used by the Keys panel's preset tiles.
pub fn draw_shown(canvas: &mut Pixmap, fonts: &Fonts, style: &KeyStyle, s: &Shown, t: f64) {
    let Some(font) = fonts.regular.as_ref() else {
        return;
    };
    let (cw, ch) = (canvas.width() as f32, canvas.height() as f32);
    let k = cw.min(ch) / 1080.0;
    let size = style.size * k;
    let cap_h = size * 1.9;
    let gap = size * 0.3;
    let pad = size * 0.55;

    // Words ("esc", "space") are set smaller and lower-case, as on a Mac keyboard.
    let glyph_px = |label: &str| {
        if label.chars().count() > 1 && label.chars().all(|c| c.is_ascii_lowercase()) {
            size * 0.72
        } else {
            size
        }
    };
    let widths: Vec<f32> = s
        .caps
        .iter()
        .map(|l| (run_width(fonts, font, l, glyph_px(l)) + pad * 2.0).max(cap_h))
        .collect();
    let row_w = widths.iter().sum::<f32>() + gap * (widths.len().saturating_sub(1)) as f32;

    // Everything is drawn on a layer around the row, then placed with the motion's transform.
    let margin = (cap_h * 0.6).ceil();
    let (lw, lh) = ((row_w + margin * 2.0).ceil(), (cap_h + margin * 2.0).ceil());
    let Some(mut layer) = Pixmap::new(lw as u32, lh as u32) else {
        return;
    };
    let (cx, cy) = (style.position.0 * cw, style.position.1 * ch);
    // Keep the row on the canvas wherever the position puts it.
    let cx = cx.clamp(row_w / 2.0, (cw - row_w / 2.0).max(row_w / 2.0));
    let cy = cy.clamp(cap_h / 2.0, (ch - cap_h / 2.0).max(cap_h / 2.0));
    let origin = (cx - lw / 2.0, cy - lh / 2.0);

    let mut rects = vec![];
    let mut x = margin;
    for w in &widths {
        rects.push(R::new(x, margin, *w, cap_h));
        x += w + gap;
    }
    let radius = cap_h * 0.24;
    let pressed = if t < s.held {
        1.0
    } else {
        1.0 - ease_out(((t - s.held) / RELEASE) as f32)
    };

    let colors = Colors::of(style.tone);
    if style.finish != Finish::Outline {
        shadow(&mut layer, &rects, radius, cap_h, style.tone);
    }
    if style.finish == Finish::Glass {
        frost(&mut layer, canvas, origin, &rects, radius, size);
    }
    for (r, label) in rects.iter().zip(&s.caps) {
        let face = match style.finish {
            Finish::Keycap => keycap(&mut layer, *r, radius, pressed, &colors, k),
            Finish::Glass => glass(&mut layer, *r, radius, &colors, k),
            Finish::Flat => {
                fill_rounded(
                    &mut layer,
                    *r,
                    radius,
                    &paint_color(color(colors.low, 1.0)),
                    None,
                );
                *r
            }
            Finish::Outline => outline(&mut layer, *r, radius, &colors, k),
        };
        let text = match style.finish {
            Finish::Glass | Finish::Outline => colors.on_clear,
            _ => colors.text,
        };
        label_centered(&mut layer, fonts, font, label, face, glyph_px(label), text);
    }

    // Motion: how far in (or out) the group is, as scale, lift and opacity.
    let natural_end = s.held + style.linger as f64;
    let in_t = ((t - s.enter) / ENTER).clamp(0.0, 1.0) as f32;
    // A group cut short by the next press is replaced at once; only one that runs its course
    // plays its exit.
    let out_t = if s.end >= natural_end - 1e-6 {
        ((s.end - t) / EXIT).clamp(0.0, 1.0) as f32
    } else {
        1.0
    };
    let (scale, lift, alpha) = match style.motion {
        Motion::Pop => (
            0.6 + 0.4 * ease_out_back(in_t) - 0.08 * (1.0 - out_t),
            0.0,
            ease_out(in_t) * ease_out(out_t),
        ),
        Motion::Rise => (
            1.0,
            cap_h * 0.7 * (1.0 - ease_out(in_t)) + cap_h * 0.25 * (1.0 - out_t),
            ease_out(in_t) * ease_out(out_t),
        ),
        Motion::Fade => (1.0, 0.0, ease_out(in_t) * out_t),
    };
    if alpha <= 0.0 {
        return;
    }
    let tf = Transform::from_translate(cx, cy + lift)
        .pre_scale(scale, scale)
        .pre_translate(-lw / 2.0, -lh / 2.0);
    canvas.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &PixmapPaint {
            opacity: alpha,
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        },
        tf,
        None,
    );
}

struct Colors {
    /// Cap face, top to bottom of its gradient.
    high: Rgb,
    low: Rgb,
    /// The keycap's lip, under the face.
    lip: Rgb,
    text: Rgb,
    /// Glass and outline: tint, how strong it is, and text over it.
    tint: Rgb,
    tint_a: f32,
    on_clear: Rgb,
    /// Strength of the gloss along the top of the face.
    gloss: f32,
}

impl Colors {
    fn of(tone: Tone) -> Colors {
        match tone {
            Tone::Dark => Colors {
                high: Rgb(0x3a, 0x3a, 0x40),
                low: Rgb(0x1d, 0x1d, 0x21),
                lip: Rgb(0x09, 0x09, 0x0b),
                text: Rgb(0xf5, 0xf5, 0xf7),
                tint: Rgb(0x14, 0x14, 0x18),
                tint_a: 0.42,
                on_clear: Rgb(0xff, 0xff, 0xff),
                gloss: 0.16,
            },
            Tone::Light => Colors {
                high: Rgb(0xff, 0xff, 0xff),
                low: Rgb(0xe8, 0xe8, 0xec),
                lip: Rgb(0xb4, 0xb4, 0xbd),
                text: Rgb(0x1d, 0x1d, 0x1f),
                tint: Rgb(0xff, 0xff, 0xff),
                tint_a: 0.5,
                on_clear: Rgb(0x1d, 0x1d, 0x1f),
                gloss: 0.7,
            },
            Tone::Ember => Colors {
                high: Rgb(0xff, 0xa0, 0x6e),
                low: Rgb(0xff, 0x74, 0x36),
                lip: Rgb(0xa8, 0x40, 0x14),
                text: Rgb(0xff, 0xff, 0xff),
                tint: Rgb(0xff, 0x7a, 0x3d),
                tint_a: 0.5,
                on_clear: Rgb(0xff, 0xff, 0xff),
                gloss: 0.3,
            },
        }
    }
}

/// Soft contact shadow under every cap.
fn shadow(layer: &mut Pixmap, rects: &[R], radius: f32, cap_h: f32, tone: Tone) {
    let Some(mut sh) = Pixmap::new(layer.width(), layer.height()) else {
        return;
    };
    let drop = cap_h * 0.1;
    for r in rects {
        let r = R::new(r.x + cap_h * 0.04, r.y + drop, r.w - cap_h * 0.08, r.h);
        fill_rounded(&mut sh, r, radius, &paint_color(Color::BLACK), None);
    }
    blur(&mut sh, cap_h * 0.16);
    let opacity = if tone == Tone::Light { 0.28 } else { 0.5 };
    layer.draw_pixmap(
        0,
        0,
        sh.as_ref(),
        &PixmapPaint {
            opacity,
            ..PixmapPaint::default()
        },
        Transform::identity(),
        None,
    );
}

/// The raised cap: a dark lip, the face on it (sunk while pressed), a gloss along its top and
/// a catch-light on its rim. Returns the face, where the label goes.
fn keycap(layer: &mut Pixmap, r: R, radius: f32, pressed: f32, c: &Colors, k: f32) -> R {
    let lip = r.h * 0.09;
    let sink = lip * 0.75 * pressed;
    fill_rounded(layer, r, radius, &paint_color(color(c.lip, 1.0)), None);
    let inset = r.h * 0.025;
    let face = R::new(r.x + inset, r.y + sink, r.w - inset * 2.0, r.h - lip);
    let fr = radius * 0.92;
    if let Some(path) = rounded_rect_path(face, fr) {
        if let Some(shader) = vertical(face, &[(0.0, color(c.high, 1.0)), (1.0, color(c.low, 1.0))])
        {
            fill(layer, &path, shader);
        }
        // Gloss: a sheen over the upper half, gone by the middle.
        let top = R::new(face.x, face.y, face.w, face.h * 0.55);
        if let (Some(gp), Some(shader)) = (
            rounded_rect_path(top, fr),
            vertical(
                top,
                &[
                    (0.0, color(Rgb(0xff, 0xff, 0xff), c.gloss)),
                    (1.0, color(Rgb(0xff, 0xff, 0xff), 0.0)),
                ],
            ),
        ) {
            fill(layer, &gp, shader);
        }
        // Rim light on the top edge.
        rim(layer, &path, face, c.gloss.max(0.2) * 1.4, k);
    }
    face
}

/// Tinted frost over the blurred video, with a bright rim.
fn glass(layer: &mut Pixmap, r: R, radius: f32, c: &Colors, k: f32) -> R {
    if let Some(path) = rounded_rect_path(r, radius) {
        if let Some(shader) = vertical(
            r,
            &[
                (0.0, color(c.tint, c.tint_a * 0.75)),
                (1.0, color(c.tint, c.tint_a)),
            ],
        ) {
            fill(layer, &path, shader);
        }
        rim(layer, &path, r, 0.5, k);
        stroke(layer, &path, color(Rgb(0xff, 0xff, 0xff), 0.12), k);
    }
    r
}

fn outline(layer: &mut Pixmap, r: R, radius: f32, c: &Colors, k: f32) -> R {
    if let Some(path) = rounded_rect_path(r, radius) {
        fill_rounded(layer, r, radius, &paint_color(color(c.tint, 0.08)), None);
        stroke(layer, &path, color(c.on_clear, 0.9), 2.0 * k);
    }
    r
}

/// The video under the caps, blurred, laid inside them.
fn frost(
    layer: &mut Pixmap,
    canvas: &Pixmap,
    origin: (f32, f32),
    rects: &[R],
    radius: f32,
    size: f32,
) {
    let (w, h) = (layer.width(), layer.height());
    let Some(mut back) = Pixmap::new(w, h) else {
        return;
    };
    back.draw_pixmap(
        (-origin.0).round() as i32,
        (-origin.1).round() as i32,
        canvas.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    blur(&mut back, (size * 0.45).max(2.0));
    let Some(mut mask) = Mask::new(w, h) else {
        return;
    };
    for r in rects {
        if let Some(path) = rounded_rect_path(*r, radius) {
            mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        }
    }
    layer.draw_pixmap(
        0,
        0,
        back.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        Some(&mask),
    );
}

fn vertical(r: R, stops: &[(f32, Color)]) -> Option<Shader<'static>> {
    LinearGradient::new(
        Point::from_xy(r.x, r.y),
        Point::from_xy(r.x, r.y + r.h),
        stops
            .iter()
            .map(|(p, c)| GradientStop::new(*p, *c))
            .collect(),
        SpreadMode::Pad,
        Transform::identity(),
    )
}

fn fill(layer: &mut Pixmap, path: &Path, shader: Shader) {
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    layer.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// A hairline that is bright along the top edge and fades out by the middle.
fn rim(layer: &mut Pixmap, path: &Path, r: R, strength: f32, k: f32) {
    let Some(shader) = vertical(
        r,
        &[
            (0.0, color(Rgb(0xff, 0xff, 0xff), strength.min(1.0))),
            (0.45, color(Rgb(0xff, 0xff, 0xff), 0.0)),
        ],
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    layer.stroke_path(
        path,
        &paint,
        &Stroke {
            width: (1.2 * k).max(1.0),
            ..Stroke::default()
        },
        Transform::identity(),
        None,
    );
}

fn stroke(layer: &mut Pixmap, path: &Path, c: Color, width: f32) {
    layer.stroke_path(
        path,
        &paint_color(c),
        &Stroke {
            width: width.max(1.0),
            ..Stroke::default()
        },
        Transform::identity(),
        None,
    );
}

/// The face that draws `ch`: Geist, or the first symbol face that has it.
fn face_for<'a>(fonts: &'a Fonts, main: &'a fontdue::Font, ch: char) -> &'a fontdue::Font {
    if main.lookup_glyph_index(ch) != 0 {
        return main;
    }
    fonts
        .symbols
        .iter()
        .find(|f| f.lookup_glyph_index(ch) != 0)
        .unwrap_or(main)
}

fn run_width(fonts: &Fonts, main: &fontdue::Font, text: &str, px: f32) -> f32 {
    text.chars()
        .map(|ch| face_for(fonts, main, ch).metrics(ch, px).advance_width)
        .sum()
}

/// Draw `text` centred in `r` by its actual ink, so symbols and letters sit alike.
fn label_centered(
    pm: &mut Pixmap,
    fonts: &Fonts,
    main: &fontdue::Font,
    text: &str,
    r: R,
    px: f32,
    c: Rgb,
) {
    let w = run_width(fonts, main, text, px);
    // Ink extents above and below the baseline.
    let (mut top, mut bottom) = (f32::MIN, f32::MAX);
    for ch in text.chars().filter(|c| !c.is_whitespace()) {
        let m = face_for(fonts, main, ch).metrics(ch, px);
        top = top.max((m.ymin + m.height as i32) as f32);
        bottom = bottom.min(m.ymin as f32);
    }
    if top < bottom {
        (top, bottom) = (px * 0.7, 0.0);
    }
    let base = r.cy() + (top + bottom) / 2.0;
    let mut x = r.cx() - w / 2.0;
    let mut buf = [0u8; 4];
    for ch in text.chars() {
        let f = face_for(fonts, main, ch);
        draw_text(pm, f, ch.encode_utf8(&mut buf), x, base, px, c, 1.0);
        x += f.metrics(ch, px).advance_width;
    }
}

fn ease_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

fn ease_out_back(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let c1 = 1.4;
    let c3 = c1 + 1.0;
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Preset;

    fn group() -> Shown {
        Shown {
            caps: vec!["⌘".into(), "⇧".into(), "K".into()],
            start: 0.0,
            end: 2.0,
            enter: 0.0,
            held: 0.5,
        }
    }

    #[test]
    fn every_preset_draws_caps_where_it_is_placed() {
        let fonts = Fonts::load();
        for pr in Preset::ALL {
            let mut pm = Pixmap::new(640, 360).unwrap();
            pm.fill(Color::from_rgba8(90, 120, 160, 255));
            let before = pm.clone();
            draw_shown(&mut pm, &fonts, &pr.style(), &group(), 0.6);
            let changed = |y0: u32, y1: u32| {
                (y0..y1).any(|y| (0..640).any(|x| pm.pixel(x, y) != before.pixel(x, y)))
            };
            // Bottom-centred by default: the lower part changes, the top stays.
            assert!(changed(250, 360), "{} drew nothing", pr.name());
            assert!(!changed(0, 120), "{} drew outside its place", pr.name());
        }
    }

    #[test]
    fn nothing_before_it_enters_and_after_it_leaves() {
        let fonts = Fonts::load();
        let style = Preset::Keycap.style();
        let s = Shown {
            end: 0.5 + style.linger as f64,
            ..group()
        };
        let mut pm = Pixmap::new(320, 180).unwrap();
        draw_shown(&mut pm, &fonts, &style, &s, s.end);
        assert!(pm.data().iter().all(|b| *b == 0), "gone at its end");
    }

    #[test]
    fn symbols_have_a_face() {
        let fonts = Fonts::load();
        let main = fonts.regular.as_ref().unwrap();
        for ch in ['⌘', '⇧', '⌥', '⌃', '⏎', '⌫'] {
            assert_ne!(face_for(&fonts, main, ch).lookup_glyph_index(ch), 0, "{ch}");
        }
    }
}
