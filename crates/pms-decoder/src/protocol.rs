//! The decoder worker's message protocol: the one definition both sides use.
//!
//! Both directions are plain JS objects sent with `postMessage` (structured
//! clone), never JSON strings, apart from two strings:
//!
//! - **Ready**: once `start()` has set its message handler, the worker posts
//!   the string `"ready"` ([`READY`]), once. The page sends nothing before it:
//!   a message posted to the worker earlier may be lost.
//! - **Ping**: the string `"ping"` ([`PING`]) gets `"ping"` back, with no
//!   decoding: a liveness check (the hello app's button uses it). Every other
//!   message, another string included, is read as a request.
//!
//! **Request**, page to worker, with the bitmap in the transfer list:
//!
//! ```text
//! { id: number, bitmap: ImageBitmap, tryHarder: boolean }
//! ```
//!
//! **Reply**, worker to page, exactly one per request:
//!
//! ```text
//! { id: number, text?: string, symbology?: "ean_13" | "ean_8" | "upc_a" | "upc_e", ms: number }
//! { id: number, error: string }
//! ```
//!
//! - `id` comes back as sent. A request without a numeric `id` gets an error
//!   reply with `id: NaN`.
//! - `tryHarder` may be left out (false).
//! - `text` and `symbology` are both there when a code was read and both
//!   missing when the frame had none. `text` is the digits as the decoder read
//!   them (see [`crate::Decoded`]); `pms_core::gtin::normalize(text,
//!   Some(symbology))` turns them into the GTIN-14.
//! - `ms` is the worker's own time for the frame, from receiving the message to
//!   posting the reply: drawing the bitmap, reading the pixels, luma, decoding.
//! - `error` means the frame wasn't decoded: the request was malformed, or a
//!   canvas call failed. The worker stays up.
//! - The worker closes the bitmap once it has read it, whatever the outcome.
//! - One frame is in flight at a time (docs/PLAN.md 2.3): the page sends the
//!   next request after the reply, and drops camera frames meanwhile.
//! - If the worker dies (a panic aborts its wasm; the panic hook logs it to the
//!   console), the page gets the worker's `error` event instead of a reply, and
//!   should start a new worker.
//!
//! On wasm32, [`request`] builds a request and [`Reply::from_js`] reads a
//! reply, for the page; the worker uses the other two directions.

use crate::Symbology;

/// The string the worker posts once its message handler is set.
pub const READY: &str = "ready";
/// The liveness check: this string comes back as it is.
pub const PING: &str = "ping";
/// The request's frame number, echoed in the reply.
pub const ID: &str = "id";
/// The request's `ImageBitmap`.
pub const BITMAP: &str = "bitmap";
/// The request's TryHarder flag.
pub const TRY_HARDER: &str = "tryHarder";
/// The reply's digits.
pub const TEXT: &str = "text";
/// The reply's symbology, as [`Symbology::as_str`].
pub const SYMBOLOGY: &str = "symbology";
/// The reply's time in the worker, in milliseconds.
pub const MS: &str = "ms";
/// The reply's error message.
pub const ERROR: &str = "error";

/// One reply, as Rust sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// A code was read.
    Read {
        id: f64,
        text: String,
        symbology: Symbology,
        ms: f64,
    },
    /// The frame holds no readable code.
    NoCode { id: f64, ms: f64 },
    /// The frame wasn't decoded.
    Error { id: f64, error: String },
}

impl Reply {
    /// The request's `id`.
    pub fn id(&self) -> f64 {
        match self {
            Self::Read { id, .. } | Self::NoCode { id, .. } | Self::Error { id, .. } => *id,
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use js::{Request, request};

#[cfg(target_arch = "wasm32")]
mod js {
    use js_sys::{Object, Reflect};
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::ImageBitmap;

    use super::{BITMAP, ERROR, ID, MS, Reply, SYMBOLOGY, TEXT, TRY_HARDER};
    use crate::Symbology;

    /// Builds a request. Post it with the bitmap in the transfer list:
    /// `worker.post_message_with_transfer(&msg, &js_sys::Array::of1(bitmap))`.
    pub fn request(id: f64, bitmap: &ImageBitmap, try_harder: bool) -> Result<Object, JsValue> {
        let msg = Object::new();
        set(&msg, ID, &JsValue::from_f64(id))?;
        set(&msg, BITMAP, bitmap)?;
        set(&msg, TRY_HARDER, &JsValue::from_bool(try_harder))?;
        Ok(msg)
    }

    /// A request as the worker reads it.
    pub struct Request {
        pub id: f64,
        pub bitmap: ImageBitmap,
        pub try_harder: bool,
    }

    impl Request {
        /// Reads a request. A malformed one gives the error reply to send, and
        /// any bitmap it carried is closed.
        pub fn from_js(data: &JsValue) -> Result<Self, Reply> {
            let id = get(data, ID).as_f64();
            let bitmap = get(data, BITMAP).dyn_into::<ImageBitmap>().ok();
            let try_harder = match get(data, TRY_HARDER) {
                v if v.is_undefined() => Some(false),
                v => v.as_bool(),
            };
            match (id, bitmap, try_harder) {
                (Some(id), Some(bitmap), Some(try_harder)) => Ok(Self {
                    id,
                    bitmap,
                    try_harder,
                }),
                (id, bitmap, _) => {
                    let msg = if id.is_none() {
                        "the request has no numeric id"
                    } else if bitmap.is_none() {
                        "the request's bitmap is not an ImageBitmap"
                    } else {
                        "the request's tryHarder is not a boolean"
                    };
                    if let Some(b) = bitmap {
                        b.close();
                    }
                    Err(error(id.unwrap_or(f64::NAN), msg))
                }
            }
        }
    }

    impl Reply {
        /// The reply as a plain JS object.
        pub fn to_js(&self) -> Result<Object, JsValue> {
            let msg = Object::new();
            set(&msg, ID, &JsValue::from_f64(self.id()))?;
            match self {
                Self::Read {
                    text,
                    symbology,
                    ms,
                    ..
                } => {
                    set(&msg, TEXT, &JsValue::from_str(text))?;
                    set(&msg, SYMBOLOGY, &JsValue::from_str(symbology.as_str()))?;
                    set(&msg, MS, &JsValue::from_f64(*ms))?;
                }
                Self::NoCode { ms, .. } => set(&msg, MS, &JsValue::from_f64(*ms))?,
                Self::Error { error, .. } => set(&msg, ERROR, &JsValue::from_str(error))?,
            }
            Ok(msg)
        }

        /// Reads a reply on the page side.
        pub fn from_js(data: &JsValue) -> Result<Self, String> {
            let id = get(data, ID)
                .as_f64()
                .ok_or("the reply has no numeric id")?;
            if let Some(error) = get(data, ERROR).as_string() {
                return Ok(Self::Error { id, error });
            }
            let ms = get(data, MS).as_f64().ok_or("the reply has no ms")?;
            match (
                get(data, TEXT).as_string(),
                get(data, SYMBOLOGY).as_string(),
            ) {
                (None, None) => Ok(Self::NoCode { id, ms }),
                (Some(text), Some(s)) => {
                    let symbology = s.parse::<Symbology>().map_err(|e| e.to_string())?;
                    Ok(Self::Read {
                        id,
                        text,
                        symbology,
                        ms,
                    })
                }
                _ => Err("the reply has text or symbology but not both".to_owned()),
            }
        }
    }

    fn error(id: f64, msg: &str) -> Reply {
        Reply::Error {
            id,
            error: msg.to_owned(),
        }
    }

    /// `data[key]`, or `undefined` when `data` isn't an object.
    fn get(data: &JsValue, key: &str) -> JsValue {
        Reflect::get(data, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    }

    fn set(obj: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
        Reflect::set(obj, &JsValue::from_str(key), value).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_documented_keys() {
        assert_eq!(
            [
                READY, PING, ID, BITMAP, TRY_HARDER, TEXT, SYMBOLOGY, MS, ERROR
            ],
            [
                "ready",
                "ping",
                "id",
                "bitmap",
                "tryHarder",
                "text",
                "symbology",
                "ms",
                "error"
            ]
        );
    }

    #[test]
    fn every_reply_carries_its_id() {
        let replies = [
            Reply::Read {
                id: 1.0,
                text: "4006381333931".into(),
                symbology: Symbology::Ean13,
                ms: 3.5,
            },
            Reply::NoCode { id: 2.0, ms: 1.0 },
            Reply::Error {
                id: 3.0,
                error: "x".into(),
            },
        ];
        let ids: Vec<f64> = replies.iter().map(Reply::id).collect();
        assert_eq!(ids, [1.0, 2.0, 3.0]);
    }
}
