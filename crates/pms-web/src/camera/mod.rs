//! The camera (T33): getUserMedia from a tap, torch and zoom from the track's
//! capabilities, the frame loop, the decoder worker host, and the native
//! BarcodeDetector where it reads all four retail formats (docs/PLAN.md 2.3,
//! 2.4).
//!
//! [`Camera`] is what the scan screen holds: [`Camera::start`] from a tap,
//! [`Camera::stop`], torch and zoom, and [`ScanUi`], the signals it shows.
//! The pieces it drives are plain, natively tested modules: [`stream`]
//! (getUserMedia and capabilities), [`frames`] (the crop and the one frame
//! in flight), [`worker`] (the worker's protocol), [`detector`] (the native
//! detector) and [`accept`] (the two-read rule). On wasm32 a scanner joins
//! them up; on other targets (the native tests) the camera does nothing.

pub mod accept;
pub mod detector;
pub mod frames;
#[cfg(target_arch = "wasm32")]
mod scanner;
pub mod stream;
pub mod worker;

use leptos::html::{Div, Video};
use leptos::prelude::*;

pub use accept::{Scanned, Step, TwoReads};
pub use stream::{CameraError, ZoomRange};

/// What the scan screen says after 4 s of camera without a read.
pub const HINT: &str = "Move the phone back a little and let the barcode fill the box.";

/// What the scan screen says when the decoder worker has died twice.
pub const DECODER_FAILED: &str = "The barcode reader stopped working. Tap Start camera to try \
                                  again, or type the number under the barcode below.";

/// Which reader decodes the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderKind {
    /// The browser's BarcodeDetector.
    Native,
    /// rxing in the decoder worker.
    Worker,
}

impl DecoderKind {
    /// The scan screen's `data-decoder`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Worker => "worker",
        }
    }
}

/// Where the camera is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Off: not started, stopped, or done.
    #[default]
    Off,
    /// Asked for; waiting for the browser (and the user, at the prompt).
    Starting,
    /// On, and frames are being read.
    Live,
}

impl Phase {
    /// The scan screen's `data-camera`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Starting => "starting",
            Self::Live => "live",
        }
    }
}

/// The zoom slider: the camera's range and where the zoom is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom {
    pub range: ZoomRange,
    pub value: f64,
}

/// What the camera shows on the scan screen. The scanner writes these;
/// the screen reads them.
#[derive(Clone, Copy, Debug)]
pub struct ScanUi {
    pub phase: RwSignal<Phase>,
    /// The reader chosen when the screen opened; `None` until then.
    pub decoder: RwSignal<Option<DecoderKind>>,
    /// Frames decoded since the camera started.
    pub frames: RwSignal<u32>,
    /// Usable reads since the camera started.
    pub reads: RwSignal<u32>,
    /// 4 s without a read: show [`HINT`].
    pub hint: RwSignal<bool>,
    /// Why the camera isn't running, when something went wrong.
    pub problem: RwSignal<Option<&'static str>>,
    /// The torch, `Some(on)` where the track has one.
    pub torch: RwSignal<Option<bool>>,
    /// The zoom, where the track has one.
    pub zoom: RwSignal<Option<Zoom>>,
}

impl ScanUi {
    fn new() -> Self {
        Self {
            phase: RwSignal::new(Phase::Off),
            decoder: RwSignal::new(None),
            frames: RwSignal::new(0),
            reads: RwSignal::new(0),
            hint: RwSignal::new(false),
            problem: RwSignal::new(None),
            torch: RwSignal::new(None),
            zoom: RwSignal::new(None),
        }
    }
}

/// What the camera tells the screen.
pub struct Hooks {
    /// A code passed the two-read rule. The camera is already off.
    pub on_accept: Box<dyn Fn(Scanned)>,
    /// The camera failed, or 10 s went by without a read: typed entry
    /// takes the focus.
    pub focus_typed: Box<dyn Fn()>,
    /// Says something through the page's live region.
    pub announce: Box<dyn Fn(&str)>,
}

/// The scan screen's camera. Made when the screen opens, which also picks
/// the reader and starts the worker; everything stops when the screen
/// goes. On other targets than wasm32 it does nothing.
#[derive(Clone, Copy)]
pub struct Camera {
    pub ui: ScanUi,
    #[cfg(target_arch = "wasm32")]
    scanner: StoredValue<std::rc::Rc<scanner::Scanner>, LocalStorage>,
}

impl Camera {
    /// The camera for the screen being built: `video` shows it, `guide` is
    /// the box frames are cut to.
    #[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
    pub fn new(video: NodeRef<Video>, guide: NodeRef<Div>, hooks: Hooks) -> Camera {
        let ui = ScanUi::new();
        #[cfg(target_arch = "wasm32")]
        {
            let scanner = StoredValue::new_local(scanner::Scanner::new(ui, video, guide, hooks));
            on_cleanup(move || {
                if let Some(scanner) = scanner.try_get_value() {
                    scanner.dispose();
                }
            });
            Camera { ui, scanner }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Camera { ui }
    }

    /// Starts the camera: only ever from a tap.
    pub fn start(&self) {
        #[cfg(target_arch = "wasm32")]
        self.with(|scanner| scanner.start());
    }

    /// Stops the camera; it starts again only from a tap.
    pub fn stop(&self) {
        #[cfg(target_arch = "wasm32")]
        self.with(|scanner| scanner.stop());
    }

    /// Turns the torch on or off.
    #[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
    pub fn set_torch(&self, on: bool) {
        #[cfg(target_arch = "wasm32")]
        self.with(|scanner| scanner.set_torch(on));
    }

    /// Zooms to `value`, within the camera's range.
    #[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
    pub fn set_zoom(&self, value: f64) {
        #[cfg(target_arch = "wasm32")]
        self.with(|scanner| scanner.set_zoom(value));
    }

    #[cfg(target_arch = "wasm32")]
    fn with(&self, act: impl FnOnce(&scanner::Scanner)) {
        // A clone of the Rc, so no borrow of the store is held while the
        // scanner works.
        if let Some(scanner) = self.scanner.try_get_value() {
            act(&scanner);
        }
    }
}

/// The status line under the camera.
pub fn status(phase: Phase, hint: bool, problem: Option<&str>) -> &str {
    if let Some(problem) = problem {
        return problem;
    }
    match phase {
        Phase::Off => "Tap Start camera, then hold the barcode inside the box.",
        Phase::Starting => "Starting the camera…",
        Phase::Live if hint => HINT,
        Phase::Live => "Hold the barcode inside the box.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line() {
        assert_eq!(
            status(Phase::Off, false, None),
            "Tap Start camera, then hold the barcode inside the box."
        );
        assert_eq!(status(Phase::Starting, false, None), "Starting the camera…");
        assert_eq!(
            status(Phase::Live, false, None),
            "Hold the barcode inside the box."
        );
        assert_eq!(status(Phase::Live, true, None), HINT);
        let denied = CameraError::Denied.message();
        assert_eq!(status(Phase::Off, false, Some(denied)), denied);
        assert_eq!(
            status(Phase::Live, true, Some(DECODER_FAILED)),
            DECODER_FAILED
        );
    }

    #[test]
    fn data_attribute_values() {
        assert_eq!(DecoderKind::Native.as_str(), "native");
        assert_eq!(DecoderKind::Worker.as_str(), "worker");
        assert_eq!(Phase::Off.as_str(), "off");
        assert_eq!(Phase::Starting.as_str(), "starting");
        assert_eq!(Phase::Live.as_str(), "live");
        assert_eq!(Phase::default(), Phase::Off);
    }
}
