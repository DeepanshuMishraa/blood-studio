//! Live camera bubble: a movable rounded camera preview shown while a camera is selected in the
//! capture bar, and the camera half of the recording HUD. One camera feed is shared by both so
//! the camera doesn't restart between them.

use super::*;
use crate::camera::{CameraFeed, Poll};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Bubble side in points.
pub const SIDE: f32 = 200.0;
/// Room around the bubble for its shadow.
pub const PAD: f32 = 14.0;
const FRAME_EVERY: Duration = Duration::from_millis(41);

/// The shared camera feed and where the user last left the bubble (window origin).
#[derive(Default)]
pub struct LiveCamera {
    feed: Option<Rc<CameraFeed>>,
    pub spot: Option<Point<Pixels>>,
}

impl Global for LiveCamera {}

/// Feed for `camera`, starting it (or switching cameras) if needed.
pub fn feed_for(camera: &str, cx: &mut App) -> Result<Rc<CameraFeed>, crate::media::MediaError> {
    let live = cx.default_global::<LiveCamera>();
    if let Some(f) = live.feed.as_ref().filter(|f| f.camera == camera) {
        return Ok(f.clone());
    }
    live.feed = None;
    let feed = Rc::new(CameraFeed::start(camera)?);
    cx.default_global::<LiveCamera>().feed = Some(feed.clone());
    Ok(feed)
}

/// Stop the camera once no window uses it.
pub fn release_feed(cx: &mut App) {
    cx.default_global::<LiveCamera>().feed = None;
}

/// Latest camera frame as a GPUI image, refreshed by `pump`.
#[derive(Default)]
pub struct CameraPicture {
    image: Option<Arc<RenderImage>>,
    error: Option<String>,
}

impl CameraPicture {
    /// Take the newest frame from `feed`. Returns true when something changed.
    pub fn pump(&mut self, feed: &CameraFeed, window: &mut Window) -> bool {
        match feed.poll() {
            Poll::Frame(f) => {
                let Some(buf) = image::RgbaImage::from_raw(f.side, f.side, f.bgra) else {
                    return false;
                };
                let img = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
                if let Some(old) = self.image.replace(img) {
                    window.drop_image(old).ok();
                }
                self.error = None;
                true
            }
            Poll::Waiting => false,
            Poll::Failed(m) => {
                let changed = self.error.as_deref() != Some(m.as_str());
                self.error = Some(m);
                changed
            }
        }
    }

    pub fn element(&self, radius: f32) -> AnyElement {
        let base = div()
            .size_full()
            .rounded(px(radius))
            .overflow_hidden()
            .bg(c(0x0f0f11));
        match (&self.image, &self.error) {
            (_, Some(e)) => base
                .p_3()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(T_SMALL))
                .text_color(c(MUTED))
                .child(e.clone())
                .into_any_element(),
            (Some(img), None) => base
                .child(
                    // Images ignore the parent's rounded clip; round the image itself.
                    gpui_kit::img(img.clone())
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element(),
            (None, None) => base
                .flex()
                .items_center()
                .justify_center()
                .child(icon("video", 22.0, FAINT))
                .into_any_element(),
        }
    }
}

/// Re-render `view` at camera frame rate while it is alive.
pub fn drive<V: 'static>(
    view: WeakEntity<V>,
    window: AnyWindowHandle,
    cx: &mut App,
    mut step: impl FnMut(&mut V, &mut Window, &mut Context<V>) + 'static,
) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(FRAME_EVERY).await;
            let alive = window.update(cx, |_, window, cx| {
                view.update(cx, |v, cx| step(v, window, cx)).is_ok()
            });
            if !matches!(alive, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

// ------------------------------------------------------------------ pre-recording bubble

pub struct CameraBubble {
    feed: Rc<CameraFeed>,
    picture: CameraPicture,
}

/// Default bubble origin: bottom-right of the primary display, above the capture bar's row.
fn default_spot(cx: &App) -> Option<Point<Pixels>> {
    let b = cx.primary_display()?.bounds();
    let full = SIDE + PAD * 2.0;
    Some(point(
        b.origin.x + b.size.width - px(full + 16.0),
        b.origin.y + b.size.height - px(full + 110.0),
    ))
}

/// Show (or switch) the bubble for `camera`.
pub fn show_bubble(camera: &str, cx: &mut App) -> Result<(), crate::media::MediaError> {
    let feed = feed_for(camera, cx)?;
    for w in cx.windows() {
        if let Some(h) = w.downcast::<CameraBubble>() {
            let _ = h.update(cx, |b, _, _| b.feed = feed.clone());
            return Ok(());
        }
    }
    let spot = cx
        .default_global::<LiveCamera>()
        .spot
        .or_else(|| default_spot(cx));
    let Some(origin) = spot else { return Ok(()) };
    let full = SIDE + PAD * 2.0;
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(full), px(full)),
        })),
        is_movable: true,
        focus: false,
        ..Default::default()
    };
    let opened = cx.open_window(opts, move |window, cx| {
        native::frameless(window);
        cx.new(|_| CameraBubble {
            feed: feed.clone(),
            picture: CameraPicture::default(),
        })
    });
    if let Ok(handle) = opened
        && let Ok(view) = handle.entity(cx)
    {
        drive(view.downgrade(), handle.into(), cx, |b, window, cx| {
            let origin = window.bounds().origin;
            let live = cx.default_global::<LiveCamera>();
            if live.spot != Some(origin) {
                live.spot = Some(origin);
            }
            if b.picture.pump(&b.feed, window) {
                cx.notify();
            }
        });
    }
    Ok(())
}

/// Close the bubble. `keep_feed` leaves the camera running for the recording HUD.
pub fn hide_bubble(keep_feed: bool, cx: &mut App) {
    for w in cx.windows() {
        if let Some(h) = w.downcast::<CameraBubble>() {
            let _ = h.update(cx, |_, window, cx| {
                cx.default_global::<LiveCamera>().spot = Some(window.bounds().origin);
                window.remove_window();
            });
        }
    }
    if !keep_feed {
        release_feed(cx);
    }
}

impl Render for CameraBubble {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(PAD)).child(
            div()
                .id("camera-bubble")
                .relative()
                .size_full()
                .rounded(px(32.))
                .bg(c(PANEL))
                .shadow(style::overlay())
                .cursor_grab()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, window, _| window.start_window_move()),
                )
                .child(self.picture.element(32.0))
                // Hairline drawn over the picture so the edge stays crisp on any background.
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(32.))
                        .border_1()
                        .border_color(ca(0xffffff24)),
                ),
        )
    }
}
