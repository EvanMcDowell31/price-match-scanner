//! The worker side of [`crate::protocol`] (wasm32 only).

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Object, Reflect};
use wasm_bindgen::prelude::{Closure, wasm_bindgen};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    DedicatedWorkerGlobalScope, ImageBitmap, MessageEvent, OffscreenCanvas,
    OffscreenCanvasRenderingContext2d, Performance,
};

use crate::protocol::{READY, Reply, Request};
use crate::{DecodeOptions, Decoded, decode_luma, rgba_to_luma};

/// The worker's entry point: `decoder-worker.js` calls it once. It installs
/// the panic hook, sets the worker's `onmessage` and posts [`READY`]; each
/// message then gets one reply (see [`crate::protocol`]).
///
/// # Errors
///
/// Outside a dedicated worker, or when posting [`READY`] fails.
#[wasm_bindgen]
pub fn start() -> Result<(), JsValue> {
    console_error_panic_hook::set_once();
    let scope: DedicatedWorkerGlobalScope = js_sys::global()
        .dyn_into()
        .map_err(|_| JsValue::from_str("pms-decoder: start() runs in a dedicated worker only"))?;
    let decoder = Rc::new(RefCell::new(Decoder::new(scope.performance())));
    let reply_to = scope.clone();
    let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let data = event.data();
        if data.is_string() {
            // A ping: the string comes back as it is.
            if let Err(e) = reply_to.post_message(&data) {
                web_sys::console::error_2(&JsValue::from_str("pms-decoder: echo failed:"), &e);
            }
            return;
        }
        // Messages arrive one at a time, so the borrow is never contended.
        let reply = match decoder.try_borrow_mut() {
            Ok(mut d) => d.handle(&data),
            Err(_) => Reply::Error {
                id: f64::NAN,
                error: "the decoder is busy".to_owned(),
            },
        };
        let sent = reply.to_js().and_then(|msg| reply_to.post_message(&msg));
        if let Err(e) = sent {
            web_sys::console::error_2(&JsValue::from_str("pms-decoder: reply failed:"), &e);
        }
    });
    scope.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    // The handler lives as long as the worker.
    onmessage.forget();
    scope.post_message(&JsValue::from_str(READY))
}

/// The canvas, kept while frames keep their size.
struct Canvas {
    width: u32,
    height: u32,
    ctx: OffscreenCanvasRenderingContext2d,
}

struct Decoder {
    performance: Option<Performance>,
    canvas: Option<Canvas>,
}

impl Decoder {
    fn new(performance: Option<Performance>) -> Self {
        Self {
            performance,
            canvas: None,
        }
    }

    fn now(&self) -> f64 {
        self.performance.as_ref().map_or(0.0, Performance::now)
    }

    fn handle(&mut self, data: &JsValue) -> Reply {
        let t0 = self.now();
        let req = match Request::from_js(data) {
            Ok(r) => r,
            Err(reply) => return reply,
        };
        let outcome = self.decode(&req.bitmap, req.try_harder);
        req.bitmap.close();
        let ms = self.now() - t0;
        match outcome {
            Ok(Some(Decoded { text, symbology })) => Reply::Read {
                id: req.id,
                text,
                symbology,
                ms,
            },
            Ok(None) => Reply::NoCode { id: req.id, ms },
            Err(e) => Reply::Error {
                id: req.id,
                error: describe(&e),
            },
        }
    }

    fn decode(
        &mut self,
        bitmap: &ImageBitmap,
        try_harder: bool,
    ) -> Result<Option<Decoded>, JsValue> {
        let (w, h) = (bitmap.width(), bitmap.height());
        if w == 0 || h == 0 {
            return Err(JsValue::from_str("the bitmap is empty or already closed"));
        }
        let ctx = self.context(w, h)?;
        ctx.draw_image_with_image_bitmap(bitmap, 0.0, 0.0)?;
        let rgba = ctx
            .get_image_data(0.0, 0.0, f64::from(w), f64::from(h))?
            .data();
        let luma = rgba_to_luma(&rgba);
        Ok(decode_luma(w, h, &luma, DecodeOptions { try_harder }))
    }

    /// The 2D context of a `w` x `h` canvas: the last one if the size is the
    /// same, otherwise a new one.
    fn context(&mut self, w: u32, h: u32) -> Result<&OffscreenCanvasRenderingContext2d, JsValue> {
        let reuse = matches!(&self.canvas, Some(c) if c.width == w && c.height == h);
        if !reuse {
            self.canvas = None;
            let canvas = OffscreenCanvas::new(w, h)?;
            // Every frame is read back, so keep the canvas in CPU memory.
            let opts = Object::new();
            Reflect::set(&opts, &"willReadFrequently".into(), &JsValue::TRUE)?;
            let ctx: OffscreenCanvasRenderingContext2d = canvas
                .get_context_with_context_options("2d", &opts)?
                .ok_or_else(|| JsValue::from_str("OffscreenCanvas has no 2d context"))?
                .dyn_into()?;
            // Replace the pixels instead of blending over the last frame, so a
            // bitmap with transparency can't leave the previous one showing.
            ctx.set_global_composite_operation("copy")?;
            self.canvas = Some(Canvas {
                width: w,
                height: h,
                ctx,
            });
        }
        self.canvas
            .as_ref()
            .map(|c| &c.ctx)
            .ok_or_else(|| JsValue::from_str("no canvas"))
    }
}

/// A thrown JS value as text: an Error's message, a string, or its debug form.
fn describe(e: &JsValue) -> String {
    if let Some(err) = e.dyn_ref::<js_sys::Error>() {
        return String::from(err.message());
    }
    e.as_string().unwrap_or_else(|| format!("{e:?}"))
}
