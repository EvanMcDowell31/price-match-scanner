//! Frames (docs/PLAN.md 2.3, 2.4): the part of each video frame under the
//! guide box, scaled to at most [`MAX_WIDTH`] pixels wide, one frame in
//! flight at a time, and TryHarder on every other frame sent.
//!
//! [`guide_crop`] and [`InFlight`] are plain logic. On wasm32,
//! `FrameLoop` calls back once per new video frame, through
//! `requestVideoFrameCallback` where the browser has it and
//! `requestAnimationFrame` where it doesn't, or where its callbacks stop
//! coming while the video plays.

/// The widest frame sent to the decoder. An EAN-13 needs at least 190 px
/// (95 modules at 2 px); the guide box on a phone gives 400 to 1,200.
pub const MAX_WIDTH: u32 = 960;

/// A rectangle in CSS pixels, as `getBoundingClientRect` gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What to cut from a video frame, in the video's own pixels, and the size
/// to scale it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub out_width: u32,
    pub out_height: u32,
}

/// The video pixels under the guide box. The video, `video` pixels in size,
/// fills `element` as `object-fit: cover` draws it (scaled to cover, centred,
/// the overflow cut off); `guide` is in the same CSS pixels as `element`.
/// The part of the box outside the picture is left out. `None` when there is
/// nothing to cut: no video size yet, an empty element, or a box off the
/// picture.
pub fn guide_crop(video: (u32, u32), element: Rect, guide: Rect) -> Option<Crop> {
    let (vw, vh) = (f64::from(video.0), f64::from(video.1));
    if !at_least(vw, 1.0)
        || !at_least(vh, 1.0)
        || !at_least(element.width, f64::MIN_POSITIVE)
        || !at_least(element.height, f64::MIN_POSITIVE)
    {
        return None;
    }
    let scale = (element.width / vw).max(element.height / vh);
    let left = element.x + (element.width - vw * scale) / 2.0;
    let top = element.y + (element.height - vh * scale) / 2.0;
    let to_video = |css: f64, origin: f64, size: f64| ((css - origin) / scale).clamp(0.0, size);
    let x0 = to_video(guide.x, left, vw).floor();
    let x1 = to_video(guide.x + guide.width, left, vw).ceil();
    let y0 = to_video(guide.y, top, vh).floor();
    let y1 = to_video(guide.y + guide.height, top, vh).ceil();
    let (width, height) = (x1 - x0, y1 - y0);
    if !at_least(width, 1.0) || !at_least(height, 1.0) {
        return None;
    }
    // Whole pixels within a video of at most u32::MAX, so the casts hold.
    let (width, height) = (width as u32, height as u32);
    let out_width = width.min(MAX_WIDTH);
    let out_height = scaled(height, out_width, width);
    Some(Crop {
        x: i32::try_from(x0 as u32).ok()?,
        y: i32::try_from(y0 as u32).ok()?,
        width: i32::try_from(width).ok()?,
        height: i32::try_from(height).ok()?,
        out_width,
        out_height,
    })
}

/// `value >= min`, and false for NaN.
fn at_least(value: f64, min: f64) -> bool {
    value >= min
}

/// `value * num / den`, rounded, at least 1.
fn scaled(value: u32, num: u32, den: u32) -> u32 {
    let wide = (u64::from(value) * u64::from(num) + u64::from(den) / 2) / u64::from(den.max(1));
    u32::try_from(wide).unwrap_or(u32::MAX).max(1)
}

/// A frame on its way to the decoder: its number, which the reply echoes,
/// and whether to look harder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub id: u32,
    pub try_harder: bool,
}

/// One frame in flight (plan 2.3): a frame that comes while one is out is
/// dropped. Every other frame sent asks for TryHarder, from the second on,
/// as gate G1 measured it.
#[derive(Clone, Debug, Default)]
pub struct InFlight {
    out: Option<u32>,
    sent: u32,
}

impl InFlight {
    /// A ticket for the next frame, or `None` while one is out.
    pub fn take(&mut self) -> Option<Ticket> {
        if self.out.is_some() {
            return None;
        }
        let ticket = Ticket {
            id: self.sent,
            try_harder: !self.sent.is_multiple_of(2),
        };
        self.out = Some(ticket.id);
        self.sent = self.sent.wrapping_add(1);
        Some(ticket)
    }

    /// The frame `id` is back. `false` if it wasn't the one out (a reply
    /// from before a restart): ignore it.
    pub fn done(&mut self, id: u32) -> bool {
        if self.out == Some(id) {
            self.out = None;
            true
        } else {
            false
        }
    }

    /// Forgets the frame out, when the decoder that had it is gone.
    pub fn clear(&mut self) {
        self.out = None;
    }

    /// Whether a frame is out.
    pub fn busy(&self) -> bool {
        self.out.is_some()
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::FrameLoop;

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};

    use js_sys::{Function, Reflect};
    use wasm_bindgen::prelude::*;
    use web_sys::HtmlVideoElement;

    /// How long a video frame callback may keep the loop waiting while the
    /// video plays before the loop moves to animation frames: a camera
    /// gives a frame every 33 to 100 ms. Headless Chromium calls
    /// `requestVideoFrameCallback` back once and then never.
    const STALL_MS: f64 = 500.0;

    /// `HTMLMediaElement.HAVE_CURRENT_DATA`.
    const HAVE_CURRENT_DATA: u16 = 2;

    // web-sys has no binding for these without `web_sys_unstable_apis`: a
    // video element, seen as one that has them.
    #[wasm_bindgen]
    extern "C" {
        type VideoFrames;
        #[wasm_bindgen(method, js_name = requestVideoFrameCallback)]
        fn request_video_frame_callback(this: &VideoFrames, callback: &Function) -> u32;
        #[wasm_bindgen(method, js_name = cancelVideoFrameCallback)]
        fn cancel_video_frame_callback(this: &VideoFrames, handle: u32);
    }

    #[derive(Clone, Copy)]
    enum Pending {
        VideoFrame(u32),
        AnimationFrame(i32),
    }

    /// Calls back once per video frame, each time [`FrameLoop::request`]
    /// asks for the next: by `requestVideoFrameCallback` where the browser
    /// has it and it keeps calling back, by `requestAnimationFrame`
    /// otherwise. Dropping it cancels the pending call.
    pub struct FrameLoop(Rc<State>);

    struct State {
        video: HtmlVideoElement,
        on_frame: RefCell<Box<dyn FnMut()>>,
        video_frames: Cell<bool>,
        pending: Cell<Option<Pending>>,
        /// The animation frame that checks a video frame callback is
        /// coming, and when that callback was asked for.
        watch: Cell<Option<i32>>,
        asked_at: Cell<f64>,
        // With requestAnimationFrame, the playback time of the last frame
        // handed out: a screen refresh with no new camera frame is skipped,
        // so no frame is decoded twice.
        last_time: Cell<f64>,
        frame: Closure<dyn FnMut()>,
        tick: Closure<dyn FnMut()>,
    }

    fn animation_frame(callback: &Closure<dyn FnMut()>) -> Option<i32> {
        web_sys::window()?
            .request_animation_frame(callback.as_ref().unchecked_ref())
            .ok()
    }

    fn cancel_animation_frame(handle: i32) {
        if let Some(window) = web_sys::window() {
            let _ = window.cancel_animation_frame(handle);
        }
    }

    impl FrameLoop {
        /// A loop over `video`'s frames that calls `on_frame` for each.
        pub fn new(video: HtmlVideoElement, on_frame: impl FnMut() + 'static) -> Self {
            let video_frames =
                Reflect::has(&video, &JsValue::from_str("requestVideoFrameCallback"))
                    .unwrap_or(false);
            Self(Rc::new_cyclic(|this: &Weak<State>| {
                let (frame, tick) = (this.clone(), this.clone());
                State {
                    video,
                    on_frame: RefCell::new(Box::new(on_frame)),
                    video_frames: Cell::new(video_frames),
                    pending: Cell::new(None),
                    watch: Cell::new(None),
                    asked_at: Cell::new(0.0),
                    last_time: Cell::new(f64::NAN),
                    frame: Closure::new(move || {
                        if let Some(state) = frame.upgrade() {
                            state.frame();
                        }
                    }),
                    tick: Closure::new(move || {
                        if let Some(state) = tick.upgrade() {
                            state.tick();
                        }
                    }),
                }
            }))
        }

        /// Asks for a call at the next frame.
        pub fn request(&self) {
            self.0.request();
        }

        /// Whether the frame on show is new since the last one handed out.
        /// Always true with requestVideoFrameCallback, which calls back only
        /// for new frames.
        pub fn fresh(&self) -> bool {
            if self.0.video_frames.get() {
                return true;
            }
            let now = self.0.video.current_time();
            let fresh = now != self.0.last_time.get();
            self.0.last_time.set(now);
            fresh
        }

        /// Cancels the pending call, if any.
        pub fn cancel(&self) {
            self.0.cancel();
        }
    }

    impl Drop for FrameLoop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }

    impl State {
        fn request(&self) {
            self.cancel();
            if self.video_frames.get() {
                let callback: &Function = self.frame.as_ref().unchecked_ref();
                let handle = self
                    .video
                    .unchecked_ref::<VideoFrames>()
                    .request_video_frame_callback(callback);
                self.pending.set(Some(Pending::VideoFrame(handle)));
                self.asked_at.set(js_sys::Date::now());
                self.watch.set(animation_frame(&self.tick));
            } else {
                self.pending
                    .set(animation_frame(&self.frame).map(Pending::AnimationFrame));
            }
        }

        fn cancel(&self) {
            if let Some(watch) = self.watch.take() {
                cancel_animation_frame(watch);
            }
            match self.pending.take() {
                Some(Pending::VideoFrame(handle)) => self
                    .video
                    .unchecked_ref::<VideoFrames>()
                    .cancel_video_frame_callback(handle),
                Some(Pending::AnimationFrame(handle)) => cancel_animation_frame(handle),
                None => {}
            }
        }

        fn frame(&self) {
            if let Some(watch) = self.watch.take() {
                cancel_animation_frame(watch);
            }
            self.pending.set(None);
            // on_frame asks for the next frame, which doesn't touch it.
            if let Ok(mut on_frame) = self.on_frame.try_borrow_mut() {
                on_frame();
            }
        }

        /// The watch: while the video plays, a video frame callback that
        /// hasn't come for [`STALL_MS`] moves the loop to animation frames.
        fn tick(&self) {
            self.watch.set(None);
            let playing = !self.video.paused() && self.video.ready_state() >= HAVE_CURRENT_DATA;
            if !playing {
                self.asked_at.set(js_sys::Date::now());
            }
            if js_sys::Date::now() - self.asked_at.get() < STALL_MS {
                self.watch.set(animation_frame(&self.tick));
                return;
            }
            self.video_frames.set(false);
            self.request();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn crop(x: i32, y: i32, width: i32, height: i32, out: (u32, u32)) -> Crop {
        Crop {
            x,
            y,
            width,
            height,
            out_width: out.0,
            out_height: out.1,
        }
    }

    #[test]
    fn a_box_on_a_video_shown_at_its_own_shape() {
        // 1280 x 720 shown at 640 x 360: two video pixels per CSS pixel. The
        // page may have scrolled, so the element isn't at the origin.
        let element = rect(10.0, -50.0, 640.0, 360.0);
        let guide = rect(10.0 + 64.0, -50.0 + 90.0, 512.0, 180.0);
        assert_eq!(
            guide_crop((1280, 720), element, guide),
            Some(crop(128, 180, 1024, 360, (960, 338)))
        );
    }

    #[test]
    fn cover_cuts_the_sides_off_a_wide_video_in_a_tall_box() {
        // 1280 x 720 in a 360 x 360 box: scaled by 0.5, 640 x 360 drawn,
        // 140 CSS px cut off each side. The whole box spans video x 280 to
        // 1000.
        let element = rect(0.0, 0.0, 360.0, 360.0);
        assert_eq!(
            guide_crop((1280, 720), element, element),
            Some(crop(280, 0, 720, 720, (720, 720)))
        );
        let guide = rect(18.0, 108.0, 324.0, 144.0);
        assert_eq!(
            guide_crop((1280, 720), element, guide),
            Some(crop(316, 216, 648, 288, (648, 288)))
        );
    }

    #[test]
    fn cover_cuts_the_top_and_bottom_off_a_tall_video_in_a_wide_box() {
        // A phone held upright: 720 x 1280 in a 360 x 360 box.
        let element = rect(0.0, 0.0, 360.0, 360.0);
        let guide = rect(30.0, 108.0, 300.0, 144.0);
        assert_eq!(
            guide_crop((720, 1280), element, guide),
            Some(crop(60, 496, 600, 288, (600, 288)))
        );
    }

    #[test]
    fn a_box_past_the_picture_is_cut_to_it() {
        let element = rect(0.0, 0.0, 640.0, 360.0);
        let guide = rect(-100.0, 300.0, 1000.0, 200.0);
        assert_eq!(
            guide_crop((1280, 720), element, guide),
            Some(crop(0, 600, 1280, 120, (960, 90)))
        );
    }

    #[test]
    fn nothing_to_cut() {
        let element = rect(0.0, 0.0, 640.0, 360.0);
        let guide = rect(64.0, 90.0, 512.0, 180.0);
        // No video size yet (before loadedmetadata).
        assert_eq!(guide_crop((0, 0), element, guide), None);
        assert_eq!(guide_crop((1280, 0), element, guide), None);
        // The screen isn't laid out.
        assert_eq!(
            guide_crop((1280, 720), rect(0.0, 0.0, 0.0, 0.0), guide),
            None
        );
        assert_eq!(
            guide_crop((1280, 720), rect(0.0, 0.0, f64::NAN, 360.0), guide),
            None
        );
        // The box is off the picture, or empty.
        assert_eq!(
            guide_crop((1280, 720), element, rect(700.0, 0.0, 100.0, 100.0)),
            None
        );
        assert_eq!(
            guide_crop((1280, 720), element, rect(64.0, 90.0, 0.0, 180.0)),
            None
        );
    }

    #[test]
    fn frames_narrower_than_the_limit_keep_their_size() {
        let element = rect(0.0, 0.0, 960.0, 540.0);
        let guide = rect(80.0, 135.0, 800.0, 270.0);
        assert_eq!(
            guide_crop((960, 540), element, guide),
            Some(crop(80, 135, 800, 270, (800, 270)))
        );
        assert_eq!(scaled(1, 1, 3), 1);
        assert_eq!(scaled(338, 960, 1024), 317);
    }

    #[test]
    fn one_frame_in_flight() {
        let mut gate = InFlight::default();
        let first = gate.take().unwrap();
        assert_eq!(
            first,
            Ticket {
                id: 0,
                try_harder: false
            }
        );
        assert!(gate.busy());
        // Frames that come meanwhile are dropped.
        assert_eq!(gate.take(), None);
        assert_eq!(gate.take(), None);
        // A stale reply changes nothing.
        assert!(!gate.done(7));
        assert_eq!(gate.take(), None);
        assert!(gate.done(0));
        assert!(!gate.busy());
        assert!(!gate.done(0));
        assert_eq!(
            gate.take(),
            Some(Ticket {
                id: 1,
                try_harder: true
            })
        );
        gate.clear();
        assert_eq!(
            gate.take(),
            Some(Ticket {
                id: 2,
                try_harder: false
            })
        );
    }

    #[test]
    fn try_harder_on_alternate_frames_sent() {
        let mut gate = InFlight::default();
        let mut schedule = Vec::new();
        for _ in 0..6 {
            let ticket = gate.take().unwrap();
            // A dropped frame doesn't change the schedule.
            assert_eq!(gate.take(), None);
            schedule.push(ticket.try_harder);
            assert!(gate.done(ticket.id));
        }
        assert_eq!(schedule, [false, true, false, true, false, true]);
    }
}
