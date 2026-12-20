# Third-party software and data

## Rust crates

The direct dependencies, pinned in the root `Cargo.toml`, with the licence string each release declares in its manifest (`cargo metadata`). Transitive crates are in `Cargo.lock`.

| Name | URL | Licence | Version | Use |
| --- | --- | --- | --- | --- |
| axum | https://crates.io/crates/axum | MIT | 0.8.9 | relay HTTP server; static servers in `xtask serve` and e2e |
| base64 | https://crates.io/crates/base64 | MIT OR Apache-2.0 | 0.22.1 | e2e: bodies of intercepted requests (CDP) |
| chromiumoxide | https://crates.io/crates/chromiumoxide | MIT OR Apache-2.0 | 0.9.1 | drives headless Chromium in e2e and the decoder bench |
| console_error_panic_hook | https://crates.io/crates/console_error_panic_hook | Apache-2.0/MIT | 0.1.7 | panic messages in the browser console (app, decoder worker) |
| flate2 | https://crates.io/crates/flate2 | MIT OR Apache-2.0 | 1.1.11 | gzip sizes in `xtask dist`; gzip replies in the relay |
| futures | https://crates.io/crates/futures | MIT OR Apache-2.0 | 0.3.34 | async combinators (app, bench, e2e) |
| getrandom | https://crates.io/crates/getrandom | MIT OR Apache-2.0 | 0.4.3 | relay device tokens |
| icalendar | https://crates.io/crates/icalendar | MIT/Apache-2.0 | 0.17.17 | tests: the `.ics` output parses |
| idb | https://crates.io/crates/idb | MIT/Apache-2.0 | 0.6.5 | IndexedDB in the app |
| image | https://crates.io/crates/image | MIT OR Apache-2.0 | 0.25.10 | test frames, e2e screenshots, app icons (PNG, JPEG) |
| imageproc | https://crates.io/crates/imageproc | MIT | 0.27.0 | test-frame degradations (blur, noise, rotation, perspective) |
| jiff | https://crates.io/crates/jiff | Unlicense OR MIT | 1.1.0 | civil dates and timestamps; no time zone database |
| js-sys | https://crates.io/crates/js-sys | MIT OR Apache-2.0 | 0.3.107 | JavaScript bindings |
| leptos | https://crates.io/crates/leptos | MIT | 0.8.23 | the app's UI (client-side rendering) |
| percent-encoding | https://crates.io/crates/percent-encoding | MIT OR Apache-2.0 | 2.3.2 | URL query encoding |
| proptest | https://crates.io/crates/proptest | MIT OR Apache-2.0 | 1.12.0 | property tests |
| qrcode | https://crates.io/crates/qrcode | MIT OR Apache-2.0 | 0.15.0 | the cashier card's QR code (SVG) |
| reqwest | https://crates.io/crates/reqwest | MIT OR Apache-2.0 | 0.13.5 | outbound HTTP in the relay and `xtask lock-age` |
| rustls | https://crates.io/crates/rustls | Apache-2.0 OR ISC OR MIT | 0.23.48 | TLS for reqwest, with the aws-lc-rs provider |
| rxing | https://crates.io/crates/rxing | Apache-2.0 | 0.9.4 | EAN/UPC decoder in the worker; QR round trip in e2e |
| serde | https://crates.io/crates/serde | MIT OR Apache-2.0 | 1.0.228 | serialisation |
| serde_json | https://crates.io/crates/serde_json | MIT OR Apache-2.0 | 1.0.156 | JSON |
| sha2 | https://crates.io/crates/sha2 | MIT OR Apache-2.0 | 0.11.3 | hashed asset names, relay token hashes, vendored-file checks |
| thiserror | https://crates.io/crates/thiserror | MIT OR Apache-2.0 | 2.0.21 | error types |
| tokio | https://crates.io/crates/tokio | MIT | 1.54.1 | async runtime (relay, tools, e2e, bench); `sync` only in the app, via idb |
| toml | https://crates.io/crates/toml | MIT OR Apache-2.0 | 1.2.3 | policy importer and xtask (native only) |
| tower | https://crates.io/crates/tower | MIT | 0.5.3 | relay middleware |
| tower-http | https://crates.io/crates/tower-http | MIT | 0.7.1 | relay CORS and request tracing; static files in `xtask serve` and e2e |
| tracing | https://crates.io/crates/tracing | MIT | 0.1.44 | relay logs |
| tracing-subscriber | https://crates.io/crates/tracing-subscriber | MIT | 0.3.23 | relay log output |
| wasm-bindgen | https://crates.io/crates/wasm-bindgen | MIT OR Apache-2.0 | 0.2.130 | Rust and JavaScript bindings |
| wasm-bindgen-cli-support | https://crates.io/crates/wasm-bindgen-cli-support | MIT OR Apache-2.0 | 0.2.130 | generates the JS glue in `xtask dist` |
| wasm-bindgen-futures | https://crates.io/crates/wasm-bindgen-futures | MIT OR Apache-2.0 | 0.4.80 | JavaScript promises as futures |
| web-sys | https://crates.io/crates/web-sys | MIT OR Apache-2.0 | 0.3.107 | browser API bindings |

## Data sources

| Name | URL | Licence | Status | Use |
| --- | --- | --- | --- | --- |
| Open Food Facts, Open Products Facts, Open Beauty Facts | https://world.openfoodfacts.org | ODbL 1.0 | planned | product names, brands and sizes |
| Open Prices | https://prices.openfoodfacts.org | ODbL 1.0 | planned | crowd-sourced prices |

The keyed APIs in `docs/PLAN.md` section 5 (UPCitemdb, SearchApi, Serper, Keepa, Best Buy) are optional and used under each provider's own terms.

## Vendored files

None yet.
