//! Draws the caption line for a moment of the output timeline.

use super::gfx::*;
use crate::captions::{Active, CaptionFont, CaptionStyle, Growth, Line, Reveal};
use crate::project::Rgb;
use std::sync::{Arc, Mutex};
use tiny_skia::*;

/// The face for a caption font, falling back to the regular face.
pub fn face(fonts: &Fonts, f: CaptionFont) -> Option<&fontdue::Font> {
    let pick = match f {
        CaptionFont::Simple => fonts.regular.as_ref(),
        CaptionFont::Bold => fonts.bold.as_ref(),
        CaptionFont::Mono => fonts.mono.as_ref(),
        CaptionFont::Serif => fonts.serif.as_ref(),
        CaptionFont::Hand => fonts.hand.as_ref(),
    };
    pick.or_else(|| fonts.regular.as_ref())
}

/// What a line shows at `t`: which words, and which one is being spoken.
struct Shown {
    /// Indices into the line's words.
    words: std::ops::Range<usize>,
    active: Option<usize>,
}

fn shown(style: &CaptionStyle, line: &Line, t: f64) -> Shown {
    let started = line.words.iter().filter(|w| w.start <= t).count();
    // The word being spoken: the last one that has started, while the line is up.
    let active = started.checked_sub(1);
    let words = match style.reveal {
        Reveal::Line => 0..line.words.len(),
        Reveal::Word => 0..started.max(1),
        Reveal::Single => {
            let i = active.unwrap_or(0);
            i..i + 1
        }
    };
    Shown { words, active }
}

/// Captions change on word boundaries. Keep the last text and shadow separate
/// so painting over a new video frame preserves the usual blend order.
#[derive(Default)]
pub(super) struct Cache(Mutex<Option<Arc<Layer>>>);

struct Layer {
    size: (u32, u32),
    style: CaptionStyle,
    line: Line,
    active: Option<usize>,
    bounds: R,
    origin: (i32, i32),
    shadow: Option<(Pixmap, i32)>,
    text: Pixmap,
}

impl Cache {
    pub(super) fn draw(
        &self,
        canvas: &mut Pixmap,
        font: &fontdue::Font,
        style: &CaptionStyle,
        line: &Line,
        t: f64,
    ) {
        let size = (canvas.width(), canvas.height());
        let show = shown(style, line, t);
        let layer = {
            let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = slot.as_ref().filter(|old| {
                old.size == size
                    && old.style == *style
                    && old.active == show.active
                    && old.line == *line
            }) {
                hit.clone()
            } else {
                let Some(layer) = render(size, font, style, line, show) else {
                    return;
                };
                let layer = Arc::new(layer);
                *slot = Some(layer.clone());
                layer
            }
        };
        if let Some(b) = style.backdrop {
            fill_rounded(
                canvas,
                layer.bounds,
                layer.bounds.h * 0.24,
                &paint_color(color(b.color, b.opacity / 100.0)),
                None,
            );
        }
        let (x, y) = layer.origin;
        if let Some((shadow, top)) = &layer.shadow {
            canvas.draw_pixmap(
                x,
                *top,
                shadow.as_ref(),
                &PixmapPaint {
                    opacity: (style.shadow / 100.0).clamp(0.0, 1.0),
                    ..PixmapPaint::default()
                },
                Transform::identity(),
                None,
            );
        }
        canvas.draw_pixmap(
            x,
            y,
            layer.text.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
}

fn render(
    size: (u32, u32),
    font: &fontdue::Font,
    style: &CaptionStyle,
    line: &Line,
    show: Shown,
) -> Option<Layer> {
    let (cw, ch) = (size.0 as f32, size.1 as f32);
    let s = cw.min(ch) / 1080.0;
    let px = (style.size * s).max(6.0);
    let texts: Vec<String> = line
        .words
        .iter()
        .map(|w| style.case.apply(&w.text))
        .collect();
    let widths: Vec<f32> = texts.iter().map(|w| text_width(font, w, px)).collect();
    let space = text_width(font, " ", px);
    let span = |r: &std::ops::Range<usize>| -> f32 {
        widths[r.clone()].iter().sum::<f32>() + space * r.len().saturating_sub(1) as f32
    };
    let full = 0..texts.len();
    let (ascent, descent) = font
        .horizontal_line_metrics(px)
        .map(|m| (m.ascent, m.descent))
        .unwrap_or((px * 0.8, -px * 0.2));

    // Horizontal placement of word 0, so the shown words land where `growth` wants them.
    let cx = style.position.0 * cw;
    let lead = span(&(0..show.words.start)) + if show.words.start > 0 { space } else { 0.0 };
    let shown_w = span(&show.words);
    let origin = match (style.reveal, style.growth) {
        (Reveal::Single, _) | (_, Growth::Centered) => cx - shown_w / 2.0 - lead,
        _ => cx - span(&full) / 2.0,
    };
    let x_of = |i: usize| origin + widths[..i].iter().sum::<f32>() + space * i as f32;

    let pad_y = px * 0.24;
    let pad_x = px * 0.42;
    let text_h = ascent - descent;
    let box_l = x_of(show.words.start) - pad_x;
    let box_w = shown_w + pad_x * 2.0;
    let box_h = text_h + pad_y * 2.0;
    // Keep the whole box on the canvas.
    let box_t = (style.position.1 * ch - box_h / 2.0).clamp(0.0, (ch - box_h).max(0.0));
    let shift = if box_l < 0.0 {
        -box_l
    } else if box_l + box_w > cw {
        cw - box_l - box_w
    } else {
        0.0
    };
    let baseline = box_t + pad_y + ascent;

    // Text goes on its own layer so a shadow can be cast from exactly what was drawn.
    let margin = (px * 0.5).ceil();
    let mut layer = Pixmap::new(
        (box_w + margin * 2.0).ceil().max(1.0) as u32,
        (box_h + margin * 2.0).ceil().max(1.0) as u32,
    )?;
    let (lx, ly) = (box_l + shift - margin, box_t - margin);
    for i in show.words.clone() {
        let x = x_of(i) + shift - lx;
        let y = baseline - ly;
        let is_active = show.active == Some(i);
        let alpha = if is_active || style.reveal == Reveal::Single {
            1.0
        } else {
            style.rest_opacity / 100.0
        };
        let mut fill = style.fill;
        match style.active {
            Active::Fill(c) if is_active => fill = c,
            Active::Marker { swatch, text } if is_active => {
                let (mx, my) = (px * 0.12, px * 0.06);
                fill_rounded(
                    &mut layer,
                    R::new(
                        x - mx,
                        y - ascent - my,
                        widths[i] + mx * 2.0,
                        text_h + my * 2.0,
                    ),
                    px * 0.14,
                    &paint_color(color(swatch, 1.0)),
                    None,
                );
                fill = text;
            }
            _ => {}
        }
        if let Some(st) = style.stroke.filter(|st| st.width > 0.0) {
            stroke_text(
                &mut layer,
                font,
                &texts[i],
                x,
                y,
                px,
                st.width * s,
                st.color,
                alpha,
            );
        }
        draw_text(&mut layer, font, &texts[i], x, y, px, fill, alpha);
    }

    let shadow = (style.shadow > 0.0).then(|| {
        let mut shadow = layer.clone();
        for px in shadow.pixels_mut() {
            *px = PremultipliedColorU8::from_rgba(0, 0, 0, px.alpha()).unwrap_or(*px);
        }
        blur(&mut shadow, (px * 0.1).max(1.0));
        (shadow, (ly + px * 0.05).round() as i32)
    });
    Some(Layer {
        size,
        style: *style,
        line: line.clone(),
        active: show.active,
        bounds: R::new(box_l + shift, box_t, box_w, box_h),
        origin: (lx.round() as i32, ly.round() as i32),
        shadow,
        text: layer,
    })
}

/// An outline: the word stamped round a circle of radius `width` in `c`.
#[allow(clippy::too_many_arguments)]
fn stroke_text(
    pm: &mut Pixmap,
    font: &fontdue::Font,
    text: &str,
    x: f32,
    y: f32,
    px: f32,
    width: f32,
    c: Rgb,
    alpha: f32,
) {
    let steps = 16;
    for k in 0..steps {
        let a = k as f32 / steps as f32 * std::f32::consts::TAU;
        draw_text(
            pm,
            font,
            text,
            x + a.cos() * width,
            y + a.sin() * width,
            px,
            c,
            alpha,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::captions::{Template, TimedWord};

    fn line() -> Line {
        let w = |text: &str, start: f64| TimedWord {
            text: text.into(),
            start,
            end: start + 0.3,
            index: 0,
        };
        Line {
            words: vec![w("a", 0.0), w("b", 0.4), w("c", 0.8)],
            start: 0.0,
            end: 1.2,
        }
    }

    #[test]
    fn reveal_picks_words_and_the_active_one() {
        let l = line();
        let mut st = Template::Clarity.style();
        st.reveal = Reveal::Line;
        let s = shown(&st, &l, 0.5);
        assert_eq!((s.words, s.active), (0..3, Some(1)));
        st.reveal = Reveal::Word;
        assert_eq!(shown(&st, &l, 0.5).words, 0..2);
        st.reveal = Reveal::Single;
        assert_eq!(shown(&st, &l, 0.9).words, 2..3);
    }

    #[test]
    fn cached_captions_follow_word_style_and_canvas_changes() {
        let fonts = Fonts::load();
        let Some(font) = fonts.regular.as_ref() else {
            return;
        };
        let cache = Cache::default();
        let mut style = Template::Clarity.style();
        for (time, width) in [(0.2, 640), (0.3, 640), (0.5, 640), (0.5, 720), (0.9, 720)] {
            if time > 0.7 {
                style.size *= 1.2;
            }
            let mut pm = Pixmap::new(width, 360).unwrap();
            pm.fill(Color::from_rgba8(120, 40, 150, 255));
            let mut reference = pm.clone();
            cache.draw(&mut pm, font, &style, &line(), time);
            Cache::default().draw(&mut reference, font, &style, &line(), time);
            assert_eq!(pm, reference);
        }
    }

    #[test]
    fn every_template_draws_something() {
        let fonts = Fonts::load();
        let Some(font) = fonts.regular.as_ref() else {
            return;
        };
        for tpl in Template::ALL {
            let mut pm = Pixmap::new(640, 360).unwrap();
            Cache::default().draw(
                &mut pm,
                face(&fonts, tpl.style().font).unwrap_or(font),
                &tpl.style(),
                &line(),
                0.5,
            );
            let lit = pm.pixels().iter().filter(|p| p.alpha() > 0).count();
            assert!(lit > 100, "{tpl:?} drew {lit} pixels");
        }
    }
}
