//! The scan loop on the page (wasm32 only; docs/PLAN.md 2.3, 2.4): the
//! stream from a tap, one cropped frame at a time to the reader, every read
//! through the two-read rule, and the camera off on accept, when the page is
//! hidden or left, and when the screen goes.
//!
//! Each start of the camera is an epoch: whatever an older epoch had under
//! way (a permission prompt, a bitmap, a decode) is dropped when it comes
//! back, and a stream that arrives too late is stopped at once.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use leptos::html::{Div, Video};
use leptos::prelude::*;
use leptos::task::spawn_local;
use pms_core::Symbology;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DomRect, Event, EventTarget, HtmlVideoElement, ImageBitmap, ImageBitmapOptions, MediaStream,
    MediaStreamTrack, VisibilityState,
};

use super::accept::{Step, TwoReads};
use super::detector::NativeDetector;
use super::frames::{FrameLoop, InFlight, Rect, Ticket, guide_crop};
use super::stream::{self, CameraError, Platform};
use super::worker::{Reply, WorkerEvent, WorkerHost};
use super::{DECODER_FAILED, DecoderKind, HINT, Hooks, Phase, ScanUi, Zoom};

/// Without a read this long, the hint shows.
const HINT_AFTER: Duration = Duration::from_secs(4);
/// Without a read this long, typed entry takes the focus.
const FOCUS_AFTER: Duration = Duration::from_secs(10);
/// `HTMLMediaElement.HAVE_CURRENT_DATA`: the video has a frame to show.
const HAVE_CURRENT_DATA: u16 = 2;

/// The reader frames go to.
enum Decoder {
    /// The native detector is being looked for (the screen just opened).
    Choosing,
    Native(Rc<NativeDetector>),
    /// No frame goes to the worker before its `ready`.
    Worker {
        host: WorkerHost,
        ready: bool,
    },
    /// The worker died twice, or couldn't start.
    Broken,
}

/// An event listener, removed when dropped.
struct Listener {
    target: EventTarget,
    name: &'static str,
    callback: Closure<dyn FnMut(Event)>,
}

impl Listener {
    fn new(
        target: EventTarget,
        name: &'static str,
        on: impl FnMut(Event) + 'static,
    ) -> Option<Self> {
        let callback = Closure::<dyn FnMut(Event)>::new(on);
        target
            .add_event_listener_with_callback(name, callback.as_ref().unchecked_ref())
            .ok()?;
        Some(Self {
            target,
            name,
            callback,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self
            .target
            .remove_event_listener_with_callback(self.name, self.callback.as_ref().unchecked_ref());
    }
}

enum Idle {
    Hint,
    Focus,
}

struct Inner {
    /// The screen is gone: nothing more happens.
    disposed: bool,
    /// Bumped on every start and stop.
    epoch: u32,
    stream: Option<MediaStream>,
    track: Option<MediaStreamTrack>,
    frames: Option<FrameLoop>,
    capabilities_read: bool,
    decoder: Decoder,
    in_flight: InFlight,
    rule: TwoReads,
    timers: Vec<TimeoutHandle>,
    listeners: Vec<Listener>,
    /// Worker deaths since the reader was last chosen.
    deaths: u32,
}

/// The scan screen's camera on the page. Callbacks hold it weakly; the
/// screen's [`super::Camera`] holds the one strong reference.
pub struct Scanner {
    this: Weak<Scanner>,
    ui: ScanUi,
    video: NodeRef<Video>,
    guide: NodeRef<Div>,
    hooks: Hooks,
    platform: Platform,
    inner: RefCell<Inner>,
}

/// Sets `signal` only when the value changes.
fn put<T: PartialEq + Send + Sync + 'static>(signal: RwSignal<T>, value: T) {
    if signal.try_with_untracked(|now| *now != value) == Some(true) {
        signal.set(value);
    }
}

fn warn(context: &str, err: &JsValue) {
    web_sys::console::warn_2(&JsValue::from_str(context), err);
}

fn rect(rect: &DomRect) -> Rect {
    Rect {
        x: rect.x(),
        y: rect.y(),
        width: rect.width(),
        height: rect.height(),
    }
}

impl Scanner {
    /// The scanner for a scan screen that is opening: it listens for the
    /// page being hidden or left, and picks the reader (starting the worker
    /// unless the native detector reads all four formats).
    pub fn new(
        ui: ScanUi,
        video: NodeRef<Video>,
        guide: NodeRef<Div>,
        hooks: Hooks,
    ) -> Rc<Scanner> {
        let scanner = Rc::new_cyclic(|this| Scanner {
            this: this.clone(),
            ui,
            video,
            guide,
            hooks,
            platform: stream::platform(),
            inner: RefCell::new(Inner {
                disposed: false,
                epoch: 0,
                stream: None,
                track: None,
                frames: None,
                capabilities_read: false,
                decoder: Decoder::Choosing,
                in_flight: InFlight::default(),
                rule: TwoReads::new(),
                timers: Vec::new(),
                listeners: Vec::new(),
                deaths: 0,
            }),
        });
        scanner.listen();
        let this = Rc::downgrade(&scanner);
        spawn_local(async move {
            let native = NativeDetector::probe().await;
            if let Some(scanner) = this.upgrade() {
                scanner.chosen(native);
            }
        });
        scanner
    }

    /// Stops the camera when the page is hidden (`visibilitychange`) or
    /// left (`pagehide`). It starts again only from a tap.
    fn listen(&self) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let mut listeners = Vec::new();
        if let Some(document) = window.document() {
            let this = self.this.clone();
            let page = document.clone();
            listeners.extend(Listener::new(
                EventTarget::from(document),
                "visibilitychange",
                move |_| {
                    if page.visibility_state() == VisibilityState::Hidden
                        && let Some(scanner) = this.upgrade()
                    {
                        scanner.stop();
                    }
                },
            ));
        }
        let this = self.this.clone();
        listeners.extend(Listener::new(
            EventTarget::from(window),
            "pagehide",
            move |_| {
                if let Some(scanner) = this.upgrade() {
                    scanner.stop();
                }
            },
        ));
        self.inner.borrow_mut().listeners = listeners;
    }

    fn video(&self) -> Option<HtmlVideoElement> {
        self.video.try_get_untracked().flatten()
    }

    /// Whether the camera is on and the screen still here.
    fn live(&self) -> bool {
        let inner = self.inner.borrow();
        !inner.disposed && inner.stream.is_some()
    }

    /// The probe is back: the native detector, or the worker.
    fn chosen(&self, native: Option<NativeDetector>) {
        let kind = {
            let mut inner = self.inner.borrow_mut();
            if inner.disposed || !matches!(inner.decoder, Decoder::Choosing) {
                return;
            }
            match native {
                Some(detector) => {
                    inner.decoder = Decoder::Native(Rc::new(detector));
                    Some(DecoderKind::Native)
                }
                None => self.spawn_worker(&mut inner),
            }
        };
        self.decoder_is(kind);
    }

    /// Starts a decoder worker in place of whatever reader there was.
    fn spawn_worker(&self, inner: &mut Inner) -> Option<DecoderKind> {
        let this = self.this.clone();
        let spawned = WorkerHost::spawn(move |event| {
            if let Some(scanner) = this.upgrade() {
                scanner.worker_event(event);
            }
        });
        inner.in_flight.clear();
        match spawned {
            Ok(host) => {
                inner.decoder = Decoder::Worker { host, ready: false };
                Some(DecoderKind::Worker)
            }
            Err(err) => {
                warn("decoder worker: not started", &err);
                inner.decoder = Decoder::Broken;
                None
            }
        }
    }

    /// Shows the reader in use, or says there is none.
    fn decoder_is(&self, kind: Option<DecoderKind>) {
        put(self.ui.decoder, kind);
        if kind.is_none() {
            self.stop();
            self.problem(DECODER_FAILED);
        }
    }

    fn worker_event(&self, event: WorkerEvent) {
        match event {
            WorkerEvent::Ready => {
                if let Decoder::Worker { ready, .. } = &mut self.inner.borrow_mut().decoder {
                    *ready = true;
                }
            }
            WorkerEvent::Reply(reply) => {
                // Ids are the u32 frame numbers the page sent.
                let id = reply.id() as u32;
                if !self.inner.borrow_mut().in_flight.done(id) {
                    return;
                }
                let read = match reply {
                    Reply::Read {
                        text, symbology, ..
                    } => Some((text, symbology)),
                    Reply::NoCode { .. } => None,
                    Reply::Error { error, .. } => {
                        warn("decoder worker:", &JsValue::from_str(&error));
                        None
                    }
                };
                self.feed(read);
            }
            WorkerEvent::Died => self.worker_died(),
        }
    }

    /// The worker died: a new one starts, silently. A second death is
    /// reported and the camera stops.
    fn worker_died(&self) {
        let kind = {
            let mut inner = self.inner.borrow_mut();
            if inner.disposed {
                return;
            }
            inner.in_flight.clear();
            inner.deaths += 1;
            if inner.deaths < 2 {
                // Replacing the host terminates the dead one.
                self.spawn_worker(&mut inner)
            } else {
                inner.decoder = Decoder::Broken;
                None
            }
        };
        self.decoder_is(kind);
    }

    /// Starts the camera, from a tap.
    pub fn start(&self) {
        let (epoch, respawned) = {
            let mut inner = self.inner.borrow_mut();
            if inner.disposed
                || inner.stream.is_some()
                || self.ui.phase.get_untracked() != Phase::Off
            {
                return;
            }
            inner.epoch = inner.epoch.wrapping_add(1);
            inner.rule = TwoReads::new();
            inner.capabilities_read = false;
            // A reader that broke gets one more chance on each tap.
            let respawned = matches!(inner.decoder, Decoder::Broken).then(|| {
                inner.deaths = 0;
                self.spawn_worker(&mut inner)
            });
            (inner.epoch, respawned)
        };
        if let Some(kind) = respawned {
            put(self.ui.decoder, kind);
            if kind.is_none() {
                self.problem(DECODER_FAILED);
                return;
            }
        }
        put(self.ui.problem, None);
        put(self.ui.hint, false);
        put(self.ui.frames, 0);
        put(self.ui.reads, 0);
        put(self.ui.phase, Phase::Starting);
        let this = self.this.clone();
        spawn_local(async move {
            let opened = stream::open().await;
            match this.upgrade() {
                Some(scanner) => scanner.opened(epoch, opened),
                None => {
                    if let Ok(stream) = &opened {
                        stream::stop(stream);
                    }
                }
            }
        });
    }

    /// getUserMedia is back.
    fn opened(&self, epoch: u32, opened: Result<MediaStream, CameraError>) {
        let current = {
            let inner = self.inner.borrow();
            !inner.disposed && inner.epoch == epoch
        };
        let stream = match opened {
            Ok(stream) if current => stream,
            // Stopped, or the screen left, while the browser asked.
            Ok(stream) => {
                stream::stop(&stream);
                return;
            }
            Err(_) if !current => return,
            Err(error) => {
                put(self.ui.phase, Phase::Off);
                self.problem(error.message());
                return;
            }
        };
        let Some(video) = self.video() else {
            stream::stop(&stream);
            put(self.ui.phase, Phase::Off);
            return;
        };
        let track = stream
            .get_video_tracks()
            .get(0)
            .dyn_into::<MediaStreamTrack>()
            .ok();
        video.set_muted(true);
        video.set_src_object(Some(&stream));
        match video.play() {
            Ok(playing) => spawn_local(async move {
                if let Err(err) = JsFuture::from(playing).await {
                    warn("camera: play", &err);
                }
            }),
            Err(err) => warn("camera: play", &err),
        }
        let this = self.this.clone();
        let frames = FrameLoop::new(video, move || {
            if let Some(scanner) = this.upgrade() {
                scanner.on_frame();
            }
        });
        frames.request();
        {
            let mut inner = self.inner.borrow_mut();
            inner.stream = Some(stream);
            inner.track = track;
            inner.frames = Some(frames);
            self.arm(&mut inner);
        }
        put(self.ui.phase, Phase::Live);
    }

    /// Says what went wrong, and hands over to typed entry.
    fn problem(&self, message: &'static str) {
        put(self.ui.problem, Some(message));
        (self.hooks.announce)(message);
        (self.hooks.focus_typed)();
    }

    /// (Re)starts the no-read timers.
    fn arm(&self, inner: &mut Inner) {
        for timer in inner.timers.drain(..) {
            timer.clear();
        }
        let epoch = inner.epoch;
        for (after, idle) in [(HINT_AFTER, Idle::Hint), (FOCUS_AFTER, Idle::Focus)] {
            let this = self.this.clone();
            let armed = set_timeout_with_handle(
                move || {
                    if let Some(scanner) = this.upgrade() {
                        scanner.idle(epoch, &idle);
                    }
                },
                after,
            );
            if let Ok(timer) = armed {
                inner.timers.push(timer);
            }
        }
    }

    fn idle(&self, epoch: u32, idle: &Idle) {
        {
            let inner = self.inner.borrow();
            if inner.disposed || inner.epoch != epoch || inner.stream.is_none() {
                return;
            }
        }
        match idle {
            Idle::Hint => {
                put(self.ui.hint, true);
                (self.hooks.announce)(HINT);
            }
            Idle::Focus => (self.hooks.focus_typed)(),
        }
    }

    /// A new video frame.
    fn on_frame(&self) {
        let first = {
            let mut inner = self.inner.borrow_mut();
            let Some(frames) = inner.frames.as_ref() else {
                return;
            };
            frames.request();
            if !frames.fresh() {
                return;
            }
            !std::mem::replace(&mut inner.capabilities_read, true)
        };
        if first {
            self.read_capabilities();
        }
        if let Some(video) = self.video() {
            self.capture(&video);
        }
    }

    /// Cuts the guide box out of the frame and sends it to the reader,
    /// unless a frame is out or the reader isn't ready.
    fn capture(&self, video: &HtmlVideoElement) {
        if video.ready_state() < HAVE_CURRENT_DATA {
            return;
        }
        let Some(guide) = self.guide.try_get_untracked().flatten() else {
            return;
        };
        let Some(crop) = guide_crop(
            (video.video_width(), video.video_height()),
            rect(&video.get_bounding_client_rect()),
            rect(&guide.get_bounding_client_rect()),
        ) else {
            return;
        };
        let (ticket, epoch) = {
            let mut inner = self.inner.borrow_mut();
            let ready = match &inner.decoder {
                Decoder::Native(_) => true,
                Decoder::Worker { ready, .. } => *ready,
                Decoder::Choosing | Decoder::Broken => false,
            };
            if !ready {
                return;
            }
            let Some(ticket) = inner.in_flight.take() else {
                return;
            };
            (ticket, inner.epoch)
        };
        let options = ImageBitmapOptions::new();
        options.set_resize_width(crop.out_width);
        options.set_resize_height(crop.out_height);
        let cut = web_sys::window().ok_or(JsValue::UNDEFINED).and_then(|window| {
            window.create_image_bitmap_with_html_video_element_and_a_sx_and_a_sy_and_a_sw_and_a_sh_and_a_options(
                video,
                crop.x,
                crop.y,
                crop.width,
                crop.height,
                &options,
            )
        });
        let cut = match cut {
            Ok(cut) => cut,
            Err(err) => {
                self.inner.borrow_mut().in_flight.done(ticket.id);
                warn("camera: createImageBitmap", &err);
                return;
            }
        };
        let this = self.this.clone();
        spawn_local(async move {
            let bitmap = JsFuture::from(cut)
                .await
                .and_then(|bitmap| bitmap.dyn_into::<ImageBitmap>());
            match this.upgrade() {
                Some(scanner) => scanner.decode(epoch, ticket, bitmap),
                None => {
                    if let Ok(bitmap) = bitmap {
                        bitmap.close();
                    }
                }
            }
        });
    }

    /// The cut frame is ready: off to the worker or the native detector.
    fn decode(&self, epoch: u32, ticket: Ticket, bitmap: Result<ImageBitmap, JsValue>) {
        let bitmap = match bitmap {
            Ok(bitmap) => bitmap,
            Err(err) => {
                self.inner.borrow_mut().in_flight.done(ticket.id);
                warn("camera: createImageBitmap", &err);
                return;
            }
        };
        let detector = {
            let mut guard = self.inner.borrow_mut();
            let inner = &mut *guard;
            if inner.disposed || inner.epoch != epoch {
                drop(guard);
                bitmap.close();
                return;
            }
            match &inner.decoder {
                Decoder::Worker { host, ready: true } => {
                    if let Err(err) = host.send(ticket, &bitmap) {
                        inner.in_flight.done(ticket.id);
                        bitmap.close();
                        warn("decoder worker: send", &err);
                    }
                    return;
                }
                Decoder::Native(detector) => Rc::clone(detector),
                _ => {
                    inner.in_flight.done(ticket.id);
                    bitmap.close();
                    return;
                }
            }
        };
        let this = self.this.clone();
        spawn_local(async move {
            let found = detector.detect(&bitmap).await;
            bitmap.close();
            if let Some(scanner) = this.upgrade() {
                scanner.detected(epoch, ticket, found);
            }
        });
    }

    /// The native detector is back.
    fn detected(
        &self,
        epoch: u32,
        ticket: Ticket,
        found: Result<Option<(String, Symbology)>, JsValue>,
    ) {
        {
            let mut inner = self.inner.borrow_mut();
            if inner.disposed || inner.epoch != epoch || !inner.in_flight.done(ticket.id) {
                return;
            }
        }
        match found {
            Ok(read) => self.feed(read),
            Err(err) => {
                // The worker reads from now on.
                warn("BarcodeDetector failed; using the decoder worker", &err);
                let kind = self.spawn_worker(&mut self.inner.borrow_mut());
                self.decoder_is(kind);
            }
        }
    }

    /// One decoded frame through the two-read rule.
    fn feed(&self, read: Option<(String, Symbology)>) {
        let (step, frames, reads) = {
            let mut inner = self.inner.borrow_mut();
            if inner.disposed || inner.stream.is_none() {
                return;
            }
            let step = inner.rule.frame(
                read.as_ref()
                    .map(|(text, symbology)| (text.as_str(), *symbology)),
            );
            if step == Step::Read {
                self.arm(&mut inner);
            }
            (step, inner.rule.frames(), inner.rule.reads())
        };
        put(self.ui.frames, frames);
        put(self.ui.reads, reads);
        match step {
            Step::Nothing => {}
            Step::Read => put(self.ui.hint, false),
            Step::Accepted(scanned) => {
                self.stop();
                (self.hooks.on_accept)(scanned);
            }
        }
    }

    /// Torch, zoom and focus, once the first frame is in.
    fn read_capabilities(&self) {
        let Some(track) = self.inner.borrow().track.clone() else {
            return;
        };
        let capabilities = stream::capabilities(&track);
        if capabilities.torch {
            put(self.ui.torch, Some(false));
        }
        if let Some(range) = capabilities.zoom {
            let (value, set) = range.start(stream::current_zoom(&track));
            put(self.ui.zoom, Some(Zoom { range, value }));
            if set {
                apply(track.clone(), "zoom", JsValue::from_f64(value));
            }
        }
        if let Some(mode) = stream::focus_mode(self.platform, &capabilities) {
            apply(track, "focusMode", JsValue::from_str(mode));
        }
    }

    /// Turns the torch on or off.
    pub fn set_torch(&self, on: bool) {
        let Some(track) = self.inner.borrow().track.clone() else {
            return;
        };
        let this = self.this.clone();
        spawn_local(async move {
            match stream::apply(&track, "torch", &JsValue::from_bool(on)).await {
                Ok(()) => {
                    if let Some(scanner) = this.upgrade()
                        && scanner.live()
                    {
                        put(scanner.ui.torch, Some(on));
                    }
                }
                Err(err) => warn("camera: torch", &err),
            }
        });
    }

    /// Zooms to `value`, within the range.
    pub fn set_zoom(&self, value: f64) {
        let Some(track) = self.inner.borrow().track.clone() else {
            return;
        };
        let Some(Some(zoom)) = self.ui.zoom.try_get_untracked() else {
            return;
        };
        let value = zoom.range.clamp(value);
        put(self.ui.zoom, Some(Zoom { value, ..zoom }));
        apply(track, "zoom", JsValue::from_f64(value));
    }

    /// Stops the camera: every track, the frame loop and the timers.
    pub fn stop(&self) {
        self.halt();
        if self.inner.borrow().disposed {
            return;
        }
        put(self.ui.phase, Phase::Off);
        put(self.ui.hint, false);
        put(self.ui.torch, None);
        put(self.ui.zoom, None);
    }

    fn halt(&self) {
        let (stream, frames) = {
            let mut inner = self.inner.borrow_mut();
            inner.epoch = inner.epoch.wrapping_add(1);
            inner.in_flight.clear();
            for timer in inner.timers.drain(..) {
                timer.clear();
            }
            inner.track = None;
            (inner.stream.take(), inner.frames.take())
        };
        // Dropping the loop cancels its pending frame callback.
        drop(frames);
        if let Some(stream) = stream {
            stream::stop(&stream);
            if let Some(video) = self.video() {
                video.set_src_object(None);
            }
        }
    }

    /// The screen is going: the camera stops, the worker ends, the
    /// listeners go.
    pub fn dispose(&self) {
        self.halt();
        let (decoder, listeners) = {
            let mut inner = self.inner.borrow_mut();
            inner.disposed = true;
            (
                std::mem::replace(&mut inner.decoder, Decoder::Broken),
                std::mem::take(&mut inner.listeners),
            )
        };
        drop(decoder);
        drop(listeners);
    }
}

/// Sets one constraint on `track`, in the background; a refusal is only
/// logged.
fn apply(track: MediaStreamTrack, key: &'static str, value: JsValue) {
    spawn_local(async move {
        if let Err(err) = stream::apply(&track, key, &value).await {
            warn(&format!("camera: {key}"), &err);
        }
    });
}
