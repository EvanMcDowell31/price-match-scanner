//! The camera stream (docs/PLAN.md 2.4): `getUserMedia` from a tap, the
//! retry when the constraints can't be met, what the track can do (torch,
//! zoom, focus), and what each failure tells the user.
//!
//! The decisions are plain functions; on wasm32, [`open`],
//! [`capabilities`] and [`apply`] talk to the browser. web-sys gates
//! `MediaStreamTrack.getCapabilities()` behind `web_sys_unstable_apis`, so
//! it is bound here by hand.

/// The camera asked for first: the back camera, 1280 x 720 if it can.
pub const FACING: &str = "environment";
pub const IDEAL_WIDTH: u32 = 1280;
pub const IDEAL_HEIGHT: u32 = 720;

/// The zoom the camera starts at when it goes to 2 or more: 1 is the wide
/// lens on the iPhone's dual-wide and triple cameras, and a longer zoom
/// keeps the phone back, away from the slow switch to the macro lens.
pub const ZOOM_START: f64 = 1.5;

/// Why the camera didn't start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraError {
    /// The user or the browser said no (`NotAllowedError`).
    Denied,
    /// No camera (`NotFoundError`).
    NoCamera,
    /// The camera is there but couldn't start: another app may hold it
    /// (`NotReadableError`).
    Busy,
    /// This browser, or this page, can't use a camera at all.
    Unsupported,
    /// Anything else.
    Other,
}

impl CameraError {
    /// The error for a `DOMException`'s name, older spellings included.
    pub fn from_name(name: &str) -> CameraError {
        match name {
            "NotAllowedError" | "PermissionDeniedError" | "SecurityError" => Self::Denied,
            "NotFoundError" | "DevicesNotFoundError" | "OverconstrainedError" => Self::NoCamera,
            "NotReadableError" | "TrackStartError" | "AbortError" => Self::Busy,
            "TypeError" | "NotSupportedError" => Self::Unsupported,
            _ => Self::Other,
        }
    }

    /// What the scan screen says.
    pub fn message(self) -> &'static str {
        match self {
            Self::Denied => {
                "The camera is blocked for this site. On an iPhone, open Settings › Safari › Camera \
                 and choose Ask or Allow, then tap Start camera again; in other browsers, allow the \
                 camera in the site's settings. Or type the number under the barcode below."
            }
            Self::NoCamera => {
                "No camera was found. Type the number under the barcode below instead."
            }
            Self::Busy => {
                "The camera couldn't start: another app may be using it. Close that app and tap \
                 Start camera again, or type the number under the barcode below."
            }
            Self::Unsupported => {
                "This browser can't use the camera here. Type the number under the barcode below \
                 instead."
            }
            Self::Other => {
                "The camera couldn't start. Tap Start camera to try again, or type the number \
                 under the barcode below."
            }
        }
    }
}

/// The phone's system, for the focus rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
    Other,
}

impl Platform {
    /// From `navigator.userAgent` and `navigator.maxTouchPoints`. An iPad
    /// asks for desktop pages as a Mac, but a Mac has no touch screen.
    pub fn detect(user_agent: &str, max_touch_points: i32) -> Platform {
        if ["iPhone", "iPad", "iPod"]
            .iter()
            .any(|device| user_agent.contains(device))
            || (user_agent.contains("Macintosh") && max_touch_points > 1)
        {
            Self::Ios
        } else if user_agent.contains("Android") {
            Self::Android
        } else {
            Self::Other
        }
    }
}

/// A zoom range from the track's capabilities.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomRange {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl ZoomRange {
    /// A range the browser listed, if it makes sense.
    pub fn new(min: f64, max: f64, step: Option<f64>) -> Option<ZoomRange> {
        let step = step.filter(|step| *step > 0.0).unwrap_or(0.1);
        (min.is_finite() && max.is_finite() && min < max).then_some(ZoomRange { min, max, step })
    }

    /// `value` inside the range.
    pub fn clamp(self, value: f64) -> f64 {
        value.clamp(self.min, self.max)
    }

    /// Where the zoom slider starts, and whether that zoom must be set:
    /// [`ZOOM_START`] when the camera zooms to 2 or more, otherwise the
    /// zoom the camera already has (`current`, or the minimum).
    pub fn start(self, current: Option<f64>) -> (f64, bool) {
        if self.max >= 2.0 {
            (self.clamp(ZOOM_START), true)
        } else {
            (self.clamp(current.unwrap_or(self.min)), false)
        }
    }
}

/// What the track can do, from `getCapabilities()`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capabilities {
    /// `torch` is listed.
    pub torch: bool,
    /// `zoom` is listed.
    pub zoom: Option<ZoomRange>,
    /// The listed focus modes.
    pub focus_modes: Vec<String>,
}

/// The focus mode to ask for: never on iOS, where Safari's own focus is
/// best left alone; on Android `continuous`, only where it is listed.
pub fn focus_mode(platform: Platform, capabilities: &Capabilities) -> Option<&'static str> {
    (platform == Platform::Android
        && capabilities
            .focus_modes
            .iter()
            .any(|mode| mode == "continuous"))
    .then_some("continuous")
}

#[cfg(target_arch = "wasm32")]
pub use browser::{apply, capabilities, current_zoom, open, platform, stop};

#[cfg(target_arch = "wasm32")]
mod browser {
    use js_sys::{Array, Object, Reflect};
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{MediaStream, MediaStreamConstraints, MediaStreamTrack};

    use super::{
        CameraError, Capabilities, FACING, IDEAL_HEIGHT, IDEAL_WIDTH, Platform, ZoomRange,
    };

    // A track, seen as one with `getCapabilities()`; where the browser has
    // none, the call throws and the track can do nothing extra.
    #[wasm_bindgen]
    extern "C" {
        type CapableTrack;
        #[wasm_bindgen(method, js_name = getCapabilities, catch)]
        fn get_capabilities(this: &CapableTrack) -> Result<JsValue, JsValue>;
    }

    fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
        Reflect::set(target, &JsValue::from_str(key), value).map(drop)
    }

    fn get(source: &JsValue, key: &str) -> JsValue {
        Reflect::get(source, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    }

    /// `{ video: { facingMode: { ideal: "environment" }, width: { ideal:
    /// 1280 }, height: { ideal: 720 } }, audio: false }`, or without the size.
    fn constraints(with_size: bool) -> Result<MediaStreamConstraints, JsValue> {
        let ideal = |value: &JsValue| -> Result<JsValue, JsValue> {
            let range = Object::new();
            set(&range, "ideal", value)?;
            Ok(range.into())
        };
        let video = Object::new();
        set(&video, "facingMode", &ideal(&JsValue::from_str(FACING))?)?;
        if with_size {
            set(&video, "width", &ideal(&IDEAL_WIDTH.into())?)?;
            set(&video, "height", &ideal(&IDEAL_HEIGHT.into())?)?;
        }
        let constraints = MediaStreamConstraints::new();
        constraints.set_video(&video);
        constraints.set_audio_bool(false);
        Ok(constraints)
    }

    /// The error a failed call threw.
    fn error_of(thrown: &JsValue) -> CameraError {
        let name = get(thrown, "name").as_string().unwrap_or_default();
        CameraError::from_name(&name)
    }

    /// Opens the back camera. When the browser can't meet the size it
    /// (`OverconstrainedError`), asks again with the facing mode alone.
    ///
    /// # Errors
    /// What went wrong, as the user should hear it.
    pub async fn open() -> Result<MediaStream, CameraError> {
        let devices = web_sys::window()
            .and_then(|window| {
                let navigator = window.navigator();
                Reflect::has(&navigator, &JsValue::from_str("mediaDevices"))
                    .unwrap_or(false)
                    .then(|| navigator.media_devices().ok())
                    .flatten()
            })
            .ok_or(CameraError::Unsupported)?;
        let mut thrown = JsValue::UNDEFINED;
        for with_size in [true, false] {
            let request = constraints(with_size)
                .and_then(|constraints| devices.get_user_media_with_constraints(&constraints));
            let outcome = match request {
                Ok(promise) => JsFuture::from(promise).await,
                Err(err) => Err(err),
            };
            match outcome {
                Ok(stream) => return stream.dyn_into().map_err(|_| CameraError::Other),
                Err(err) => {
                    let overconstrained =
                        get(&err, "name").as_string().as_deref() == Some("OverconstrainedError");
                    thrown = err;
                    if !overconstrained {
                        break;
                    }
                }
            }
        }
        let name = get(&thrown, "name").as_string().unwrap_or_default();
        web_sys::console::warn_1(&JsValue::from_str(&format!("camera: {name}")));
        Err(error_of(&thrown))
    }

    /// Stops every track of `stream`: the camera light goes off.
    pub fn stop(stream: &MediaStream) {
        for track in stream.get_tracks().iter() {
            if let Ok(track) = track.dyn_into::<MediaStreamTrack>() {
                track.stop();
            }
        }
    }

    /// What `track` can do. Empty where the browser has no
    /// `getCapabilities()`.
    pub fn capabilities(track: &MediaStreamTrack) -> Capabilities {
        let Ok(found) = track.unchecked_ref::<CapableTrack>().get_capabilities() else {
            return Capabilities::default();
        };
        let torch = get(&found, "torch");
        // A boolean in Chrome; the spec has had a list of booleans.
        let torch = torch.as_bool().unwrap_or(false)
            || (Array::is_array(&torch)
                && Array::from(&torch)
                    .iter()
                    .any(|v| v.as_bool() == Some(true)));
        let zoom = get(&found, "zoom");
        let zoom = match (get(&zoom, "min").as_f64(), get(&zoom, "max").as_f64()) {
            (Some(min), Some(max)) => ZoomRange::new(min, max, get(&zoom, "step").as_f64()),
            _ => None,
        };
        let modes = get(&found, "focusMode");
        let focus_modes = if Array::is_array(&modes) {
            Array::from(&modes)
                .iter()
                .filter_map(|mode| mode.as_string())
                .collect()
        } else {
            Vec::new()
        };
        Capabilities {
            torch,
            zoom,
            focus_modes,
        }
    }

    /// The track's zoom now, from `getSettings()`.
    pub fn current_zoom(track: &MediaStreamTrack) -> Option<f64> {
        get(&track.get_settings(), "zoom").as_f64()
    }

    /// Sets one constraint: `applyConstraints({ advanced: [{ key: value }] })`.
    ///
    /// # Errors
    /// When the browser refuses it.
    pub async fn apply(
        track: &MediaStreamTrack,
        key: &str,
        value: &JsValue,
    ) -> Result<(), JsValue> {
        let setting = Object::new();
        set(&setting, key, value)?;
        let constraints = Object::new();
        set(&constraints, "advanced", &Array::of1(&setting))?;
        let promise = track.apply_constraints_with_constraints(constraints.unchecked_ref())?;
        JsFuture::from(promise).await.map(drop)
    }

    /// This browser's platform.
    pub fn platform() -> Platform {
        let Some(window) = web_sys::window() else {
            return Platform::Other;
        };
        let navigator = window.navigator();
        Platform::detect(
            &navigator.user_agent().unwrap_or_default(),
            navigator.max_touch_points(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_has_its_own_message() {
        let cases = [
            ("NotAllowedError", CameraError::Denied),
            ("PermissionDeniedError", CameraError::Denied),
            ("SecurityError", CameraError::Denied),
            ("NotFoundError", CameraError::NoCamera),
            ("DevicesNotFoundError", CameraError::NoCamera),
            ("OverconstrainedError", CameraError::NoCamera),
            ("NotReadableError", CameraError::Busy),
            ("TrackStartError", CameraError::Busy),
            ("AbortError", CameraError::Busy),
            ("TypeError", CameraError::Unsupported),
            ("", CameraError::Other),
            ("SomethingNew", CameraError::Other),
        ];
        for (name, error) in cases {
            assert_eq!(CameraError::from_name(name), error, "{name}");
        }
        let all = [
            CameraError::Denied,
            CameraError::NoCamera,
            CameraError::Busy,
            CameraError::Unsupported,
            CameraError::Other,
        ];
        let messages: std::collections::HashSet<&str> = all.iter().map(|e| e.message()).collect();
        assert_eq!(messages.len(), all.len());
        assert!(
            CameraError::Denied
                .message()
                .contains("Settings › Safari › Camera")
        );
        for error in all {
            assert!(
                error
                    .message()
                    .to_lowercase()
                    .contains("type the number under the barcode"),
                "{error:?} offers typed entry"
            );
        }
    }

    #[test]
    fn platforms() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 26_2 like Mac OS X) AppleWebKit/605.1.15 \
                      (KHTML, like Gecko) Version/26.2 Mobile/15E148 Safari/604.1";
        let ipad_as_mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                           (KHTML, like Gecko) Version/26.2 Safari/605.1.15";
        let android = "Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like \
                       Gecko) Chrome/143.0.0.0 Mobile Safari/537.36";
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, \
                   like Gecko) Chrome/143.0.0.0 Safari/537.36";
        assert_eq!(Platform::detect(iphone, 5), Platform::Ios);
        assert_eq!(Platform::detect(ipad_as_mac, 5), Platform::Ios);
        assert_eq!(Platform::detect(android, 5), Platform::Android);
        assert_eq!(Platform::detect(mac, 0), Platform::Other);
        assert_eq!(Platform::detect("", 0), Platform::Other);
    }

    #[test]
    fn focus_is_never_asked_for_on_ios() {
        let listed = Capabilities {
            focus_modes: vec!["manual".into(), "single-shot".into(), "continuous".into()],
            ..Capabilities::default()
        };
        assert_eq!(focus_mode(Platform::Ios, &listed), None);
        assert_eq!(focus_mode(Platform::Other, &listed), None);
        assert_eq!(focus_mode(Platform::Android, &listed), Some("continuous"));
        let unlisted = Capabilities {
            focus_modes: vec!["manual".into(), "single-shot".into()],
            ..Capabilities::default()
        };
        assert_eq!(focus_mode(Platform::Android, &unlisted), None);
        assert_eq!(
            focus_mode(Platform::Android, &Capabilities::default()),
            None
        );
    }

    #[test]
    fn zoom_starts_at_one_and_a_half_where_it_reaches_two() {
        let iphone = ZoomRange::new(1.0, 10.0, Some(0.1)).unwrap();
        assert_eq!(iphone.start(Some(1.0)), (1.5, true));
        let short = ZoomRange::new(1.0, 1.9, Some(0.1)).unwrap();
        assert_eq!(short.start(Some(1.2)), (1.2, false));
        assert_eq!(short.start(None), (1.0, false));
        // A range that starts above 1.5 starts at its minimum.
        let long = ZoomRange::new(2.0, 8.0, None).unwrap();
        assert_eq!(long.start(None), (2.0, true));
        assert_eq!(long.step, 0.1);
        assert_eq!(iphone.clamp(20.0), 10.0);
    }

    #[test]
    fn nonsense_zoom_ranges_show_no_slider() {
        assert_eq!(ZoomRange::new(1.0, 1.0, Some(0.1)), None);
        assert_eq!(ZoomRange::new(2.0, 1.0, Some(0.1)), None);
        assert_eq!(ZoomRange::new(f64::NAN, 4.0, Some(0.1)), None);
        assert_eq!(ZoomRange::new(1.0, f64::INFINITY, Some(0.1)), None);
        assert_eq!(
            ZoomRange::new(1.0, 4.0, Some(0.0)).map(|range| range.step),
            Some(0.1)
        );
    }
}
