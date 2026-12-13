//! Motion: the soft, interruptible feedback behind every control.
//!
//! GPUI's `.hover()` / `.active()` styles switch instantly. A [`Veil`] replaces them: an
//! absolutely positioned layer, placed as the first child of a control so it paints under the
//! label, that fades a hover surface in and out, darkens briefly on press, and crossfades the
//! control's selected fill when selection moves. Every fade retargets from wherever it is, so
//! sweeping the pointer across a row of buttons never snaps.
//!
//! Timings are short and asymmetric, like AppKit: things respond quickly and settle slowly.
//! Reduced Motion (System Settings → Accessibility → Display) makes every change immediate.

use super::style;
use super::{STACK, ca};
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

// Asymmetric, like a real key: it goes down at once and comes back up with a soft landing.
const HOVER_IN: Duration = Duration::from_millis(120);
const HOVER_OUT: Duration = Duration::from_millis(220);
const PRESS_IN: Duration = Duration::from_millis(60);
const PRESS_OUT: Duration = Duration::from_millis(240);
const SELECT: Duration = Duration::from_millis(180);

/// Ink veil strength: hover, then the extra added while pressed.
const INK_HOVER: f32 = 0.085;
const INK_PRESS: f32 = 0.06;

/// What hovering a control reveals.
#[derive(Clone, Copy)]
pub enum Hover {
    /// Nothing; only press and selection feedback.
    None,
    /// A faint wash of ink: list rows, ghost icon buttons, raised controls.
    Ink,
    /// The raised neutral surface (gradient, lip highlight, hairline, shadow).
    Raise,
    /// The control's border (this colour and width) lights up: cards, thumbnails, swatches.
    /// Place this veil last, so it paints over images, and give it the inner radius.
    Ring(Hsla, f32),
    /// A wash of this colour: filled buttons, which lean toward their label colour.
    Wash(Hsla),
}

/// Ease-out with a long, quiet tail.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// One scalar fading toward a target, retargetable mid-flight.
#[derive(Clone, Copy)]
struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    dur: Duration,
}

impl Tween {
    fn at(v: f32, now: Instant) -> Self {
        Self {
            from: v,
            to: v,
            start: now,
            dur: Duration::ZERO,
        }
    }

    fn value(&self, now: Instant) -> f32 {
        if self.dur.is_zero() {
            return self.to;
        }
        let t = (now - self.start).as_secs_f32() / self.dur.as_secs_f32();
        if t >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * ease_out(t.max(0.0))
        }
    }

    fn running(&self, now: Instant) -> bool {
        !self.dur.is_zero() && now - self.start < self.dur
    }

    fn retarget(&mut self, to: f32, dur: Duration, now: Instant) {
        if self.to == to {
            return;
        }
        *self = Self {
            from: self.value(now),
            to,
            start: now,
            dur,
        };
    }
}

struct VeilState {
    hover: Tween,
    press: Tween,
    /// Selected fill now, the one fading out, and the crossfade between them.
    sel: Option<u32>,
    sel_prev: Option<u32>,
    sel_t: Tween,
    pressed: Rc<Cell<bool>>,
    hovered: Rc<Cell<bool>>,
}

/// Animated hover / press / selection layer. Put it first in the control's children, give it the
/// control's corner radius, and drop the control's own `.hover()`, `.active()` and selected
/// fill. The control needs an `.id()` so the veil's state is its own.
pub struct Veil {
    radius: Pixels,
    corners: Option<Corners<Pixels>>,
    hover: Hover,
    selected: Option<u32>,
    disabled: bool,
}

pub fn veil(radius: f32, hover: Hover) -> Veil {
    Veil {
        radius: px(radius),
        corners: None,
        hover,
        selected: None,
        disabled: false,
    }
}

impl Veil {
    /// While `on`, show the raised fill of base colour `base` (as `Elevation::raised_on`).
    /// Turning on, off, or switching base crossfades.
    pub fn selected(mut self, on: bool, base: u32) -> Self {
        if on {
            self.selected = Some(base);
        }
        self
    }

    /// Per-corner radii, for a control that is one end of a split button.
    pub fn corners(mut self, tl: f32, tr: f32, br: f32, bl: f32) -> Self {
        self.corners = Some(Corners {
            top_left: px(tl),
            top_right: px(tr),
            bottom_right: px(br),
            bottom_left: px(bl),
        });
        self
    }

    /// No hover or press response, e.g. while the control's popover is open.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl IntoElement for Veil {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// Absolutely positioned over the whole parent, out of its flex flow.
fn cover() -> Style {
    Style {
        position: Position::Absolute,
        inset: Edges::all(px(0.).into()),
        size: size(relative(1.).into(), relative(1.).into()),
        ..Default::default()
    }
}

/// Radii no larger than half the shorter side, so `R_CONTROL` paints a capsule (the quad shader
/// does not clamp them itself).
pub(super) fn capsule(b: Bounds<Pixels>, r: Corners<Pixels>) -> Corners<Pixels> {
    let m = b.size.width.min(b.size.height) / 2.;
    Corners {
        top_left: r.top_left.min(m),
        top_right: r.top_right.min(m),
        bottom_right: r.bottom_right.min(m),
        bottom_left: r.bottom_left.min(m),
    }
}

/// Paint a lit key of `base` at opacity `k`, held down by `down` (0..1): a top-lit gradient, a
/// rim, a lip of light along the top and a short shadow. Pressing sinks it: the shadow and the
/// lip fade and the face dims a touch.
fn paint_raised(
    window: &mut Window,
    b: Bounds<Pixels>,
    r: Corners<Pixels>,
    base: u32,
    k: f32,
    down: f32,
) {
    if k <= 0.001 {
        return;
    }
    let r = capsule(b, r);
    let face = super::theme::map(base);
    let toward = if super::theme::is_light() {
        0x000000
    } else {
        0xffffff
    };
    let face = style::mix(face, toward, 0.05 * down);
    let up = k * (1. - 0.7 * down);
    let mut drops = style::lift();
    for s in &mut drops {
        s.color.a *= up;
    }
    window.paint_drop_shadows(b, r, &drops);
    let lit = |hex: u32| super::raw(hex).opacity(k);
    window.paint_quad(
        fill(
            b,
            linear_gradient(
                180.,
                linear_color_stop(lit(style::mix(face, 0xffffff, 0.12 * (1. - down))), 0.),
                linear_color_stop(lit(style::mix(face, 0x000000, 0.06)), 1.),
            ),
        )
        .corner_radii(r),
    );
    let rim = style::rim(base);
    window.paint_quad(quad(
        b,
        r,
        transparent_black(),
        px(1.),
        rim.opacity(rim.a * k),
        BorderStyle::Solid,
    ));
    window.paint_inset_shadows(b, r, &style::sheen(up));
}

impl Element for Veil {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("veil".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(cover(), None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let now = Instant::now();
        let instant = cx.reduce_motion();
        let hovered = !self.disabled && hitbox.is_hovered(window);
        let selected = self.selected;
        let disabled = self.disabled;

        let (h, p, sel, sel_prev, st, pressed, last_hover, running) =
            window.with_element_state(id, |state: Option<VeilState>, _| {
                let mut s = state.unwrap_or_else(|| VeilState {
                    hover: Tween::at(if hovered { 1. } else { 0. }, now),
                    press: Tween::at(0., now),
                    sel: selected,
                    sel_prev: None,
                    sel_t: Tween::at(1., now),
                    pressed: Rc::new(Cell::new(false)),
                    hovered: Rc::new(Cell::new(hovered)),
                });
                if disabled {
                    s.pressed.set(false);
                }
                s.hovered.set(hovered);
                let down = s.pressed.get();
                let pick = |inn, out, on: bool| {
                    if instant {
                        Duration::ZERO
                    } else if on {
                        inn
                    } else {
                        out
                    }
                };
                s.hover.retarget(
                    if hovered { 1. } else { 0. },
                    pick(HOVER_IN, HOVER_OUT, hovered),
                    now,
                );
                s.press.retarget(
                    if down { 1. } else { 0. },
                    pick(PRESS_IN, PRESS_OUT, down),
                    now,
                );
                if s.sel != selected {
                    s.sel_prev = s.sel;
                    s.sel = selected;
                    s.sel_t = Tween::at(0., now);
                    s.sel_t
                        .retarget(1., if instant { Duration::ZERO } else { SELECT }, now);
                }
                let running = s.hover.running(now) || s.press.running(now) || s.sel_t.running(now);
                let out = (
                    s.hover.value(now),
                    s.press.value(now),
                    s.sel,
                    s.sel_prev,
                    s.sel_t.value(now),
                    s.pressed.clone(),
                    s.hovered.clone(),
                    running,
                );
                (out, s)
            });

        if running {
            window.request_animation_frame();
        }

        // Pointer listeners only flag what changed; the next paint retargets the fades.
        let view = window.current_view();
        if !disabled {
            let hb = hitbox.clone();
            let down = pressed.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Left
                    && hb.is_hovered(window)
                {
                    down.set(true);
                    cx.notify(view);
                }
            });
            let down = pressed.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && down.replace(false) {
                    cx.notify(view);
                }
            });
        }
        let hb = hitbox.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hb.is_hovered(window) != last_hover.get() {
                cx.notify(view);
            }
        });

        let r = capsule(bounds, self.corners.unwrap_or(Corners::all(self.radius)));
        if let Some(base) = sel_prev {
            paint_raised(window, bounds, r, base, 1. - st, p);
        }
        if let Some(base) = sel {
            paint_raised(window, bounds, r, base, st, p);
        }
        // Hover yields to the selected fill as it arrives.
        let hk = if sel.is_some() { h * (1. - st) } else { h };
        match self.hover {
            Hover::None => {}
            // A key rises out of the surface under the pointer and goes down when pressed.
            Hover::Raise => paint_raised(window, bounds, r, STACK, hk.max(p), p),
            Hover::Ink => {}
            // Drawn over the control's own border, just outside the veil's (padding) box.
            Hover::Ring(col, w) => window.paint_quad(quad(
                bounds.dilate(px(w)),
                capsule(bounds.dilate(px(w)), Corners::all(self.radius + px(w))),
                transparent_black(),
                px(w),
                col.opacity(h),
                BorderStyle::Solid,
            )),
            Hover::Wash(col) => {
                window.paint_quad(fill(bounds, col.opacity(h * 0.10)).corner_radii(r))
            }
        }
        // Press: filled buttons lean further toward their label colour; the rest deepen the ink.
        let ink = match self.hover {
            Hover::Ink => INK_HOVER * h + INK_PRESS * p,
            Hover::Wash(col) => {
                if p > 0.001 {
                    window.paint_quad(fill(bounds, col.opacity(p * 0.12)).corner_radii(r));
                }
                0.
            }
            _ => INK_PRESS * p,
        };
        if ink > 0.001 {
            // Translucent white in dark mode, translucent black in light (see `theme::map_rgba`).
            let mut col = ca(0xffffff80);
            col.a = ink;
            window.paint_quad(fill(bounds, col).corner_radii(r));
        }
    }
}

// ------------------------------------------------------------------ reveal

const REVEAL: Duration = Duration::from_millis(240);

struct RevealState {
    t: Tween,
    height: Option<Pixels>,
}

enum RevealMode {
    /// Fully open and settled: the body lays out as an ordinary child.
    Open,
    /// Opening, closing, or closed: a clipped box of animated height.
    Clip,
    Closed,
}

/// Disclosure body that grows and fades in when `open` turns on, and folds away when it turns
/// off. Mounting never animates: a section that starts open is simply there.
pub struct Reveal {
    id: ElementId,
    open: bool,
    body: Option<Div>,
    child: Option<AnyElement>,
    mode: RevealMode,
}

pub fn reveal(id: impl Into<ElementId>, open: bool, body: impl IntoElement) -> Reveal {
    Reveal {
        id: id.into(),
        open,
        body: Some(div().w_full().child(body)),
        child: None,
        mode: RevealMode::Closed,
    }
}

impl IntoElement for Reveal {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Reveal {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let now = Instant::now();
        let open = self.open;
        let dur = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            REVEAL
        };
        let (p, running, height) = match id {
            Some(id) => window.with_element_state(id, |s: Option<RevealState>, _| {
                let mut s = s.unwrap_or(RevealState {
                    t: Tween::at(if open { 1. } else { 0. }, now),
                    height: None,
                });
                s.t.retarget(if open { 1. } else { 0. }, dur, now);
                ((s.t.value(now), s.t.running(now), s.height), s)
            }),
            None => (if open { 1. } else { 0. }, false, None),
        };
        if running {
            window.request_animation_frame();
        }
        let mut body = self.body.take().unwrap_or_else(div);
        if p >= 1. && !running {
            self.mode = RevealMode::Open;
            let mut child = body.into_any_element();
            let layout = child.request_layout(window, cx);
            self.child = Some(child);
            return (layout, ());
        }
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if p <= 0. && !running {
            self.mode = RevealMode::Closed;
            style.size.height = px(0.).into();
            return (window.request_layout(style, None, cx), ());
        }
        self.mode = RevealMode::Clip;
        // Content fades over the first part of opening and the last part of closing.
        body.style().opacity = Some(ease_out((p * 1.6).min(1.)));
        self.child = Some(body.into_any_element());
        style.size.height = (height.unwrap_or(px(0.)) * ease_out(p)).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let measured = match self.mode {
            RevealMode::Open => {
                child.prepaint(window, cx);
                bounds.size.height
            }
            RevealMode::Clip => {
                let m = child.layout_as_root(
                    size(
                        AvailableSpace::Definite(bounds.size.width),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    child.prepaint_at(bounds.origin, window, cx);
                });
                m.height
            }
            RevealMode::Closed => return,
        };
        if let Some(id) = id {
            let changed = window.with_element_state(id, |s: Option<RevealState>, _| {
                let mut s = s.unwrap_or(RevealState {
                    t: Tween::at(1., Instant::now()),
                    height: None,
                });
                let changed = s.height != Some(measured);
                s.height = Some(measured);
                (changed, s)
            });
            if changed && matches!(self.mode, RevealMode::Clip) {
                window.request_animation_frame();
            }
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        match self.mode {
            RevealMode::Open => child.paint(window, cx),
            RevealMode::Clip => window.with_content_mask(Some(ContentMask { bounds }), |window| {
                child.paint(window, cx)
            }),
            RevealMode::Closed => {}
        }
    }
}

// ------------------------------------------------------------------ segment pill

const SLIDE: Duration = Duration::from_millis(280);

/// Slide easing: quick to leave, long soft landing (close to an undamped-free spring).
fn ease_slide(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(4)
}

/// The selection pill of a segmented control, sliding between equal-width segments. Put it
/// first in the control's children; `pad` and `gap` are the control's padding and gap.
pub struct SegmentPill {
    /// Where the pill was made. Part of its element id, so two pills under the same parent
    /// never share animation state (they used to, and dragged each other back and forth).
    origin: &'static std::panic::Location<'static>,
    index: usize,
    track: Track,
    radius: f32,
    face: PillFace,
}

/// How the sliding selection is drawn.
#[derive(Clone, Copy)]
enum PillFace {
    /// A lifted segment: a step lighter than its trough in dark mode, white with a contact
    /// shadow in light mode.
    Raised,
    /// A translucent ink tint, for a switch that sits straight on a toolbar.
    Tint,
    /// The lit signal key: primary navigation. The label on it must use `ON_ACCENT`.
    Ink,
    /// Solid colour (the tally red, say), crossfading from the ink when it changes.
    Fill(u32),
}

impl SegmentPill {
    /// Draw the selection as a translucent tint.
    pub fn tint(mut self) -> Self {
        self.face = PillFace::Tint;
        self
    }

    /// Draw the selection as the lit signal key (labels on it use `ON_ACCENT`).
    pub fn ink(mut self) -> Self {
        self.face = PillFace::Ink;
        self
    }

    /// Draw the selection as solid `base`, e.g. the tally red while armed to record.
    pub fn fill(mut self, base: u32) -> Self {
        self.face = PillFace::Fill(base);
        self
    }
}

enum Track {
    /// `count` equal-width segments in a row, inside `pad` padding, `gap` apart.
    Row { count: usize, pad: f32, gap: f32 },
    /// A vertical list of `item`-tall rows starting `top` down, `gap` apart, inset `side`.
    Column {
        top: f32,
        item: f32,
        gap: f32,
        side: f32,
    },
}

#[track_caller]
pub fn segment_pill(index: usize, count: usize, pad: f32, gap: f32, radius: f32) -> SegmentPill {
    SegmentPill {
        origin: std::panic::Location::caller(),
        index,
        track: Track::Row {
            count: count.max(1),
            pad,
            gap,
        },
        radius,
        face: PillFace::Raised,
    }
}

/// The selection pill of a sidebar list: slides between rows of equal height.
#[track_caller]
pub fn list_pill(
    index: usize,
    top: f32,
    item: f32,
    gap: f32,
    side: f32,
    radius: f32,
) -> SegmentPill {
    SegmentPill {
        origin: std::panic::Location::caller(),
        index,
        track: Track::Column {
            top,
            item,
            gap,
            side,
        },
        radius,
        face: PillFace::Raised,
    }
}

impl IntoElement for SegmentPill {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for SegmentPill {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        let o = self.origin;
        Some(SharedString::from(format!("pill:{}:{}:{}", o.file(), o.line(), o.column())).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(cover(), None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let now = Instant::now();
        let target = self.index as f32;
        let dur = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            SLIDE
        };
        let (x, running) = window.with_element_state(id, |s: Option<Tween>, _| {
            let mut s = s.unwrap_or(Tween::at(target, now));
            s.retarget(target, dur, now);
            let (from, to) = (s.from, s.to);
            let t = if s.dur.is_zero() {
                1.
            } else {
                ((now - s.start).as_secs_f32() / s.dur.as_secs_f32()).min(1.)
            };
            ((from + (to - from) * ease_slide(t), s.running(now)), s)
        });
        if running {
            window.request_animation_frame();
        }
        let o = bounds.origin;
        let pill = match self.track {
            Track::Row { count, pad, gap } => {
                let n = count as f32;
                let w = (bounds.size.width - px(2. * pad) - px(gap * (n - 1.))) / n;
                Bounds::new(
                    point(o.x + px(pad) + (w + px(gap)) * x, o.y + px(pad)),
                    size(w, bounds.size.height - px(2. * pad)),
                )
            }
            Track::Column {
                top,
                item,
                gap,
                side,
            } => Bounds::new(
                point(o.x + px(side), o.y + px(top + (item + gap) * x)),
                size(bounds.size.width - px(2. * side), px(item)),
            ),
        };
        let r = capsule(pill, Corners::all(px(self.radius)));
        match self.face {
            PillFace::Raised => {
                let base = if super::theme::is_light() {
                    0xffffff
                } else {
                    super::STACK_HOVER
                };
                paint_raised(window, pill, r, base, 1., 0.);
            }
            // Translucent white in dark mode, translucent black in light (see `theme::map_rgba`).
            PillFace::Tint => window.paint_quad(fill(pill, ca(0xffffff1a)).corner_radii(r)),
            PillFace::Ink => paint_raised(window, pill, r, super::SIGNAL, 1., 0.),
            PillFace::Fill(base) => paint_raised(window, pill, r, base, 1., 0.),
        }
    }
}

// ------------------------------------------------------------------ glide

const GLIDE: Duration = Duration::from_millis(240);

/// Paints `child` shifted by an animated `(dx, dy)`: a toggle's thumb, a marker that moves
/// between fixed spots. Layout stays at the rest position; only the painted position glides.
pub struct Glide {
    id: ElementId,
    dx: f32,
    dy: f32,
    child: AnyElement,
}

pub fn glide(id: impl Into<ElementId>, dx: f32, dy: f32, child: impl IntoElement) -> Glide {
    Glide {
        id: id.into(),
        dx,
        dy,
        child: child.into_any_element(),
    }
}

impl IntoElement for Glide {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = Instant::now();
        let (tx, ty) = (self.dx, self.dy);
        let dur = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            GLIDE
        };
        let ((x, y), running) = match id {
            Some(id) => window.with_element_state(id, |s: Option<(Tween, Tween)>, _| {
                let (mut a, mut b) = s.unwrap_or((Tween::at(tx, now), Tween::at(ty, now)));
                a.retarget(tx, dur, now);
                b.retarget(ty, dur, now);
                (
                    (
                        (a.value(now), b.value(now)),
                        a.running(now) || b.running(now),
                    ),
                    (a, b),
                )
            }),
            None => ((tx, ty), false),
        };
        if running {
            window.request_animation_frame();
        }
        window.with_element_offset(point(px(x), px(y)), |window| {
            self.child.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

// ------------------------------------------------------------------ entrances

/// A floating layer (menu, popover) settles in: quick fade, short drop from above.
pub fn pop_in<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    el: E,
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
        |d, t| d.opacity(t).mt(px(-4. * (1. - t))),
    )
}

/// A dialog's scrim fades in while its panel rises a few points into place.
pub fn dialog_in<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    el: E,
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
        |d, t| d.opacity(t).mt(px(10. * (1. - t))),
    )
}

/// Grid items arrive in reading order: each fades and rises a little, `order` steps behind the
/// one before. Only the first few are staggered so a long list never waits on itself.
pub fn stagger_in<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    order: usize,
    el: E,
) -> AnimationElement<E> {
    const STEP: f32 = 0.035;
    let delay = STEP * order.min(8) as f32;
    let total = 0.26 + delay;
    let lead = delay / total;
    el.with_animation(
        id,
        Animation::new(Duration::from_secs_f32(total)).with_easing(move |t| {
            let t = ((t - lead) / (1. - lead)).clamp(0., 1.);
            1. - (1. - t).powi(4)
        }),
        |d, t| d.opacity(t).mt(px(8. * (1. - t))),
    )
}

// ------------------------------------------------------------------ text morph

use gpui_motion_kit::core::{Easing, Spring, Transition as Move};
use gpui_motion_kit::{TextElement, TextMatch, TextMotionState, TextPreset, TextUnit};

/// Glide for letters that survive a change: a critically damped spring, so a burst of
/// changes reverses smoothly instead of restarting.
fn letter_glide() -> Move {
    Spring::visual(Duration::from_millis(420), 0.0)
        .map(Move::Spring)
        .unwrap_or_default()
}

fn letter_fade() -> Move {
    Move::Tween(Duration::from_millis(220), Easing::EaseOut)
}

/// A label whose letters morph when its text changes (the torph effect): letters shared by
/// the old and new text slide to their new places, new ones fade in, removed ones fade out.
/// Keep one `TextMotionState` per label on the view. The first render shows the text as is.
pub fn morph_text(
    state: &TextMotionState,
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
) -> TextElement {
    state
        .element(id, text)
        .units(TextUnit::Graphemes)
        .matching(TextMatch::Content)
        .reflow(letter_glide())
        .preset(TextPreset::Fade)
        .transition(letter_glide())
        .opacity_transition(letter_fade())
        .animate_initial(false)
}

/// A numeric readout (clock, size, count): digits that change roll through their slot,
/// counted from the right, so 0:59 → 1:00 turns over like a clock face.
pub fn roll_text(
    state: &TextMotionState,
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
) -> TextElement {
    state
        .element(id, text)
        .units(TextUnit::Graphemes)
        .matching(TextMatch::Position)
        .reflow(letter_glide())
        .preset(TextPreset::SlideUp)
        .transition(letter_glide())
        .animate_initial(false)
}

/// Fade a swapped-in glyph (play ↔ pause, mic ↔ muted). Key `id` by the state it shows so
/// each swap replays.
pub fn swap_in<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    el: E,
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
        |d, t| d.opacity(t),
    )
}

// ------------------------------------------------------------------ morph box

const MORPH: Duration = Duration::from_millis(360);

struct MorphState {
    key: u64,
    width: Tween,
    /// The width the box settled at (or is heading to), measured from its content.
    natural: Option<Pixels>,
    height: Option<Pixels>,
    fade: Tween,
    /// The key changed and the new content has not been measured yet.
    remeasure: bool,
}

/// A row whose contents swap with `key` (a toolbar section per mode). On a swap the box
/// glides to the new content's width and the new content fades in; surrounding layout
/// follows the width every frame. It clips only while moving, so popovers anchored inside
/// it work once it settles. Never animates on mount.
pub struct MorphBox {
    id: ElementId,
    key: u64,
    body: Option<Div>,
    child: Option<AnyElement>,
    clip: bool,
}

pub fn morph_box(id: impl Into<ElementId>, key: u64, body: impl IntoElement) -> MorphBox {
    MorphBox {
        id: id.into(),
        key,
        body: Some(div().flex_none().child(body)),
        child: None,
        clip: false,
    }
}

impl IntoElement for MorphBox {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for MorphBox {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let now = Instant::now();
        let key = self.key;
        let instant = cx.reduce_motion();
        let mut body = self.body.take().unwrap_or_else(div);
        let Some(id) = id else {
            let mut child = body.into_any_element();
            let layout = child.request_layout(window, cx);
            self.child = Some(child);
            return (layout, ());
        };
        let (moving, w, h, fade) = window.with_element_state(id, |s: Option<MorphState>, _| {
            let mut s = s.unwrap_or(MorphState {
                key,
                width: Tween::at(0., now),
                natural: None,
                height: None,
                fade: Tween::at(1., now),
                remeasure: false,
            });
            if s.key != key && !instant && s.natural.is_some() {
                s.key = key;
                s.remeasure = true;
                s.fade = Tween::at(0., now);
                s.fade.retarget(1., MORPH, now);
            }
            s.key = key;
            let moving = s.remeasure || s.width.running(now) || s.fade.running(now);
            let out = (moving, s.width.value(now), s.height, s.fade.value(now));
            (out, s)
        });
        self.clip = moving;
        if !moving {
            let mut child = body.into_any_element();
            let layout = child.request_layout(window, cx);
            self.child = Some(child);
            return (layout, ());
        }
        window.request_animation_frame();
        body.style().opacity = Some(ease_out(fade));
        self.child = Some(body.into_any_element());
        let style = Style {
            size: size(px(w).into(), h.map(Into::into).unwrap_or(Length::Auto)),
            flex_shrink: 0.,
            ..Default::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let now = Instant::now();
        if !self.clip {
            child.prepaint(window, cx);
            if let Some(id) = id {
                window.with_element_state(id, |s: Option<MorphState>, _| {
                    let mut s = s.unwrap_or(MorphState {
                        key: 0,
                        width: Tween::at(0., now),
                        natural: None,
                        height: None,
                        fade: Tween::at(1., now),
                        remeasure: false,
                    });
                    s.natural = Some(bounds.size.width);
                    s.height = Some(bounds.size.height);
                    s.width = Tween::at(bounds.size.width.into(), now);
                    ((), s)
                });
            }
            return;
        }
        let m = child.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            window,
            cx,
        );
        if let Some(id) = id {
            window.with_element_state(id, |s: Option<MorphState>, _| {
                let Some(mut s) = s else {
                    return (
                        (),
                        MorphState {
                            key: self.key,
                            width: Tween::at(m.width.into(), now),
                            natural: Some(m.width),
                            height: Some(m.height),
                            fade: Tween::at(1., now),
                            remeasure: false,
                        },
                    );
                };
                // Retarget on the swap, and again if the new content keeps changing width.
                if s.remeasure || s.natural != Some(m.width) {
                    s.width.retarget(m.width.into(), MORPH, now);
                    s.natural = Some(m.width);
                    s.remeasure = false;
                }
                s.height = Some(m.height);
                ((), s)
            });
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            child.prepaint_at(bounds.origin, window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        if self.clip {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                child.paint(window, cx)
            });
        } else {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: `gpui_kit::*` exports its own `test` attribute.
    use super::{Tween, ease_out, ease_slide};
    use std::time::{Duration, Instant};

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn tween_starts_settled_and_reaches_its_target() {
        let t0 = Instant::now();
        let mut t = Tween::at(0., t0);
        assert_eq!(t.value(t0), 0.);
        assert!(!t.running(t0));
        t.retarget(1., MS(200), t0);
        assert_eq!(t.value(t0), 0.);
        assert!(t.running(t0 + MS(100)));
        assert_eq!(t.value(t0 + MS(200)), 1.);
        assert!(!t.running(t0 + MS(250)));
    }

    #[test]
    fn retargeting_mid_flight_continues_from_the_current_value() {
        let t0 = Instant::now();
        let mut t = Tween::at(0., t0);
        t.retarget(1., MS(200), t0);
        let mid = t0 + MS(80);
        let at_mid = t.value(mid);
        t.retarget(0., MS(200), mid);
        assert!((t.value(mid) - at_mid).abs() < 1e-6, "no jump on reversal");
        assert_eq!(t.value(mid + MS(200)), 0.);
    }

    #[test]
    fn retargeting_to_the_same_target_does_not_restart() {
        let t0 = Instant::now();
        let mut t = Tween::at(0., t0);
        t.retarget(1., MS(200), t0);
        let later = t0 + MS(150);
        let before = t.value(later);
        t.retarget(1., MS(200), later);
        assert_eq!(t.value(later), before);
        assert_eq!(t.value(t0 + MS(200)), 1.);
    }

    #[test]
    fn easing_is_monotonic_and_pinned_at_the_ends() {
        for f in [ease_out, ease_slide] {
            assert_eq!(f(0.), 0.);
            assert_eq!(f(1.), 1.);
            let mut prev = 0.;
            for i in 1..=100 {
                let v = f(i as f32 / 100.);
                assert!(v >= prev);
                prev = v;
            }
        }
    }
}
