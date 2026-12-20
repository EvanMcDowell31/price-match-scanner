//! The decoder worker's host (docs/PLAN.md 2.3): starts
//! `decoder-worker.js` as a module worker, waits for its `"ready"`, sends it
//! one cropped frame at a time and reads its replies.
//!
//! The message protocol is defined in `pms-decoder`'s `protocol.rs`. The app
//! doesn't depend on `pms-decoder`, which would put rxing into the app's
//! wasm, so the keys and shapes are declared again here; a native test checks
//! them against that file.
//!
//! - **Ready**: the worker posts the string [`READY`] once its handler is
//!   set. Nothing is sent before it.
//! - **Request**: `{ id: number, bitmap: ImageBitmap, tryHarder: boolean }`,
//!   with the bitmap in the transfer list.
//! - **Reply**: `{ id, text?, symbology?, ms }`, with `text` and `symbology`
//!   both there for a read and both missing for none, or `{ id, error }`.
//! - If the worker dies, the page gets its `error` event instead of a reply.

use std::str::FromStr;

use pms_core::Symbology;

/// The worker's script, next to `index.html`.
pub const SCRIPT: &str = "./decoder-worker.js";
/// The string the worker posts once its message handler is set.
pub const READY: &str = "ready";
/// The liveness check: this string comes back as it is. The app doesn't
/// use it.
pub const PING: &str = "ping";
/// The request's frame number, echoed in the reply.
pub const ID: &str = "id";
/// The request's `ImageBitmap`.
pub const BITMAP: &str = "bitmap";
/// The request's TryHarder flag.
pub const TRY_HARDER: &str = "tryHarder";
/// The reply's digits.
pub const TEXT: &str = "text";
/// The reply's symbology: `ean_13`, `ean_8`, `upc_a` or `upc_e`.
pub const SYMBOLOGY: &str = "symbology";
/// The reply's time in the worker, in milliseconds.
pub const MS: &str = "ms";
/// The reply's error message.
pub const ERROR: &str = "error";

/// One reply from the worker.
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
    /// The frame wasn't decoded; the worker stays up.
    Error { id: f64, error: String },
}

/// A reply's fields as they came, each `None` when missing or of the wrong
/// type.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplyFields {
    pub id: Option<f64>,
    pub text: Option<String>,
    pub symbology: Option<String>,
    pub ms: Option<f64>,
    pub error: Option<String>,
}

impl Reply {
    /// The request's `id`.
    pub fn id(&self) -> f64 {
        match self {
            Self::Read { id, .. } | Self::NoCode { id, .. } | Self::Error { id, .. } => *id,
        }
    }

    /// Reads a reply from its fields, as `protocol.rs`'s `Reply::from_js`
    /// does.
    ///
    /// # Errors
    /// A description of what is wrong when the fields make no reply.
    pub fn from_fields(fields: ReplyFields) -> Result<Reply, String> {
        let id = fields.id.ok_or("the reply has no numeric id")?;
        if let Some(error) = fields.error {
            return Ok(Self::Error { id, error });
        }
        let ms = fields.ms.ok_or("the reply has no ms")?;
        match (fields.text, fields.symbology) {
            (None, None) => Ok(Self::NoCode { id, ms }),
            (Some(text), Some(symbology)) => {
                let symbology = Symbology::from_str(&symbology).map_err(|err| err.to_string())?;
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

#[cfg(target_arch = "wasm32")]
pub use browser::{WorkerEvent, WorkerHost};

#[cfg(target_arch = "wasm32")]
mod browser {
    use js_sys::{Array, Object, Reflect};
    use wasm_bindgen::prelude::*;
    use web_sys::{Event, ImageBitmap, MessageEvent, Worker, WorkerOptions, WorkerType};

    use super::{
        BITMAP, ERROR, ID, MS, READY, Reply, ReplyFields, SCRIPT, SYMBOLOGY, TEXT, TRY_HARDER,
    };
    use crate::camera::frames::Ticket;

    /// What the worker said.
    #[derive(Clone, Debug, PartialEq)]
    pub enum WorkerEvent {
        /// It is listening: frames may be sent.
        Ready,
        /// A reply to a frame.
        Reply(Reply),
        /// It died (its `error` event): start a new one.
        Died,
    }

    /// A running decoder worker. Dropping it terminates the worker.
    pub struct WorkerHost {
        worker: Worker,
        _on_message: Closure<dyn FnMut(MessageEvent)>,
        _on_error: Closure<dyn FnMut(Event)>,
    }

    impl WorkerHost {
        /// Starts [`SCRIPT`] as a module worker; `on_event` hears what it
        /// says.
        ///
        /// # Errors
        /// When the browser refuses to start it.
        pub fn spawn(on_event: impl Fn(WorkerEvent) + 'static) -> Result<WorkerHost, JsValue> {
            let options = WorkerOptions::new();
            options.set_type(WorkerType::Module);
            let worker = Worker::new_with_options(SCRIPT, &options)?;
            let on_event = std::rc::Rc::new(on_event);
            let heard = std::rc::Rc::clone(&on_event);
            let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                let data = event.data();
                if data.as_string().as_deref() == Some(READY) {
                    heard(WorkerEvent::Ready);
                    return;
                }
                match Reply::from_fields(fields(&data)) {
                    Ok(reply) => heard(WorkerEvent::Reply(reply)),
                    Err(err) => web_sys::console::warn_1(&JsValue::from_str(&format!(
                        "decoder worker: {err}"
                    ))),
                }
            });
            let on_error = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
                // The worker logged its own panic; this one would only say
                // it again.
                event.prevent_default();
                on_event(WorkerEvent::Died);
            });
            worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
            Ok(WorkerHost {
                worker,
                _on_message: on_message,
                _on_error: on_error,
            })
        }

        /// Sends a frame. The bitmap moves to the worker, which closes it.
        ///
        /// # Errors
        /// When the message can't be built or posted; the bitmap is then
        /// still the caller's.
        pub fn send(&self, ticket: Ticket, bitmap: &ImageBitmap) -> Result<(), JsValue> {
            let message = Object::new();
            Reflect::set(&message, &ID.into(), &f64::from(ticket.id).into())?;
            Reflect::set(&message, &BITMAP.into(), bitmap)?;
            Reflect::set(&message, &TRY_HARDER.into(), &ticket.try_harder.into())?;
            self.worker
                .post_message_with_transfer(&message, &Array::of1(bitmap))
        }
    }

    impl Drop for WorkerHost {
        fn drop(&mut self) {
            self.worker.set_onmessage(None);
            self.worker.set_onerror(None);
            self.worker.terminate();
        }
    }

    /// A reply's fields, read off the message.
    fn fields(data: &JsValue) -> ReplyFields {
        let get =
            |key: &str| Reflect::get(data, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED);
        ReplyFields {
            id: get(ID).as_f64(),
            text: get(TEXT).as_string(),
            symbology: get(SYMBOLOGY).as_string(),
            ms: get(MS).as_f64(),
            error: get(ERROR).as_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The decoder's own definition of the protocol.
    const PROTOCOL: &str = include_str!("../../../pms-decoder/src/protocol.rs");

    /// The module doc of `protocol.rs`, without its `//!` markers.
    fn protocol_doc() -> String {
        PROTOCOL
            .lines()
            .filter_map(|line| line.strip_prefix("//!"))
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_keys_are_the_decoders() {
        for (name, value) in [
            ("READY", READY),
            ("PING", PING),
            ("ID", ID),
            ("BITMAP", BITMAP),
            ("TRY_HARDER", TRY_HARDER),
            ("TEXT", TEXT),
            ("SYMBOLOGY", SYMBOLOGY),
            ("MS", MS),
            ("ERROR", ERROR),
        ] {
            let declared = format!("pub const {name}: &str = \"{value}\";");
            assert!(
                PROTOCOL.contains(&declared),
                "protocol.rs doesn't declare {declared}"
            );
        }
    }

    #[test]
    fn the_shapes_are_the_documented_ones() {
        let doc = protocol_doc();
        let formats: Vec<String> = [
            Symbology::Ean13,
            Symbology::Ean8,
            Symbology::UpcA,
            Symbology::UpcE,
        ]
        .iter()
        .map(|symbology| format!("\"{}\"", symbology.as_str()))
        .collect();
        for shape in [
            format!("{{ {ID}: number, {BITMAP}: ImageBitmap, {TRY_HARDER}: boolean }}"),
            format!(
                "{{ {ID}: number, {TEXT}?: string, {SYMBOLOGY}?: {}, {MS}: number }}",
                formats.join(" | ")
            ),
            format!("{{ {ID}: number, {ERROR}: string }}"),
            format!("posts\nthe string `\"{READY}\"`"),
            format!("**Ping**: the string `\"{PING}\"`"),
        ] {
            assert!(doc.contains(&shape), "protocol.rs's doc lacks {shape:?}");
        }
        assert!(doc.contains("The page sends nothing before it"));
        assert!(doc.contains("`tryHarder` may be left out (false)"));
    }

    fn fields(id: f64) -> ReplyFields {
        ReplyFields {
            id: Some(id),
            ..ReplyFields::default()
        }
    }

    #[test]
    fn replies_read_as_the_decoder_writes_them() {
        assert_eq!(
            Reply::from_fields(ReplyFields {
                text: Some("4006381333931".into()),
                symbology: Some("ean_13".into()),
                ms: Some(0.7),
                ..fields(3.0)
            }),
            Ok(Reply::Read {
                id: 3.0,
                text: "4006381333931".into(),
                symbology: Symbology::Ean13,
                ms: 0.7,
            })
        );
        assert_eq!(
            Reply::from_fields(ReplyFields {
                ms: Some(1.5),
                ..fields(4.0)
            }),
            Ok(Reply::NoCode { id: 4.0, ms: 1.5 })
        );
        // An error wins over anything else in the reply.
        assert_eq!(
            Reply::from_fields(ReplyFields {
                error: Some("the bitmap is empty or already closed".into()),
                ms: Some(1.0),
                ..fields(5.0)
            }),
            Ok(Reply::Error {
                id: 5.0,
                error: "the bitmap is empty or already closed".into(),
            })
        );
        assert_eq!(
            Reply::from_fields(ReplyFields {
                id: Some(f64::NAN),
                error: Some("the request has no numeric id".into()),
                ..ReplyFields::default()
            })
            .map(|reply| reply.id().is_nan()),
            Ok(true)
        );
    }

    #[test]
    fn malformed_replies_are_refused() {
        assert!(Reply::from_fields(ReplyFields::default()).is_err());
        assert!(Reply::from_fields(fields(1.0)).is_err(), "no ms");
        assert!(
            Reply::from_fields(ReplyFields {
                text: Some("4006381333931".into()),
                ms: Some(1.0),
                ..fields(1.0)
            })
            .is_err(),
            "text without symbology"
        );
        assert!(
            Reply::from_fields(ReplyFields {
                text: Some("x".into()),
                symbology: Some("qr_code".into()),
                ms: Some(1.0),
                ..fields(1.0)
            })
            .is_err(),
            "not a retail symbology"
        );
    }
}
