//! The browser's own barcode reader (docs/PLAN.md 2.3): where
//! `BarcodeDetector` exists and its `getSupportedFormats()` lists all four
//! retail formats (Android with Play services, mostly), the scan uses it
//! instead of the worker. Its reads go through the same normaliser and the
//! same two-read rule.
//!
//! web-sys binds `BarcodeDetector` only under `web_sys_unstable_apis`, so the
//! binding is written here.

use std::str::FromStr;

use pms_core::Symbology;

/// The formats the detector must read for the app to use it, as
/// BarcodeDetector names them: EAN-13, EAN-8, UPC-A and UPC-E.
pub const FORMATS: [&str; 4] = ["ean_13", "ean_8", "upc_a", "upc_e"];

/// Whether a detector supporting `supported` reads all four retail formats.
pub fn reads_all_four(supported: &[String]) -> bool {
    FORMATS
        .iter()
        .all(|format| supported.iter().any(|have| have == format))
}

/// The first retail code among the detector's results, as
/// `(rawValue, format)` pairs.
pub fn first_retail(found: &[(String, String)]) -> Option<(String, Symbology)> {
    found.iter().find_map(|(raw, format)| {
        Symbology::from_str(format)
            .ok()
            .map(|symbology| (raw.clone(), symbology))
    })
}

#[cfg(target_arch = "wasm32")]
pub use browser::NativeDetector;

#[cfg(target_arch = "wasm32")]
mod browser {
    use js_sys::{Array, Object, Promise, Reflect};
    use pms_core::Symbology;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::ImageBitmap;

    use super::{FORMATS, first_retail, reads_all_four};

    #[wasm_bindgen]
    extern "C" {
        type BarcodeDetector;

        #[wasm_bindgen(constructor, catch)]
        fn new(options: &JsValue) -> Result<BarcodeDetector, JsValue>;

        #[wasm_bindgen(static_method_of = BarcodeDetector, js_name = getSupportedFormats, catch)]
        fn get_supported_formats() -> Result<Promise, JsValue>;

        #[wasm_bindgen(method, catch)]
        fn detect(this: &BarcodeDetector, source: &ImageBitmap) -> Result<Promise, JsValue>;
    }

    /// The browser's detector, set to the four retail formats.
    pub struct NativeDetector(BarcodeDetector);

    impl NativeDetector {
        /// The detector, if this browser has one that reads all four
        /// formats; otherwise `None`, and the worker decodes.
        pub async fn probe() -> Option<NativeDetector> {
            let exists = Reflect::get(&js_sys::global(), &JsValue::from_str("BarcodeDetector"))
                .is_ok_and(|class| class.is_function());
            if !exists {
                return None;
            }
            let supported = JsFuture::from(BarcodeDetector::get_supported_formats().ok()?)
                .await
                .ok()?;
            let supported: Vec<String> = Array::from(&supported)
                .iter()
                .filter_map(|format| format.as_string())
                .collect();
            if !reads_all_four(&supported) {
                return None;
            }
            let options = Object::new();
            let formats: Array = FORMATS.iter().map(|f| JsValue::from_str(f)).collect();
            Reflect::set(&options, &JsValue::from_str("formats"), &formats).ok()?;
            BarcodeDetector::new(&options).ok().map(NativeDetector)
        }

        /// The first retail code in `bitmap`, or `None`.
        ///
        /// # Errors
        /// When the detector fails; the scan then falls back to the worker.
        pub async fn detect(
            &self,
            bitmap: &ImageBitmap,
        ) -> Result<Option<(String, Symbology)>, JsValue> {
            let found = JsFuture::from(self.0.detect(bitmap)?).await?;
            let found: Vec<(String, String)> = Array::from(&found)
                .iter()
                .filter_map(|code| {
                    let field = |key: &str| {
                        Reflect::get(&code, &JsValue::from_str(key))
                            .ok()
                            .and_then(|value| value.as_string())
                    };
                    Some((field("rawValue")?, field("format")?))
                })
                .collect();
            Ok(first_retail(&found))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_formats_are_the_symbologies() {
        let names: Vec<&str> = [
            Symbology::Ean13,
            Symbology::Ean8,
            Symbology::UpcA,
            Symbology::UpcE,
        ]
        .map(Symbology::as_str)
        .to_vec();
        assert_eq!(names, FORMATS);
    }

    #[test]
    fn all_four_formats_or_the_worker() {
        assert!(reads_all_four(&strings(&[
            "aztec", "code_128", "ean_13", "ean_8", "qr_code", "upc_a", "upc_e"
        ])));
        // A detector without UPC-A (Apple's Vision reports UPC-A as EAN-13)
        // would read UPC-A codes with the wrong format: the worker decodes.
        assert!(!reads_all_four(&strings(&[
            "code_128", "ean_13", "ean_8", "qr_code", "upc_e"
        ])));
        for missing in FORMATS {
            let rest: Vec<&str> = FORMATS.into_iter().filter(|f| *f != missing).collect();
            assert!(!reads_all_four(&strings(&rest)), "{missing}");
        }
        assert!(!reads_all_four(&[]));
        assert!(!reads_all_four(&strings(&[
            "EAN_13", "ean_8", "upc_a", "upc_e"
        ])));
    }

    #[test]
    fn the_first_retail_code_wins() {
        let found = vec![
            ("https://example.com".to_owned(), "qr_code".to_owned()),
            ("036000291452".to_owned(), "upc_a".to_owned()),
            ("4006381333931".to_owned(), "ean_13".to_owned()),
        ];
        assert_eq!(
            first_retail(&found),
            Some(("036000291452".to_owned(), Symbology::UpcA))
        );
        assert_eq!(first_retail(&found[..1]), None);
        assert_eq!(first_retail(&[]), None);
    }
}
