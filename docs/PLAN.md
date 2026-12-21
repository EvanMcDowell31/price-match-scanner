# Price Match Scanner: the plan

The lead audited three plans written independently by the lead, a deep-tier planning agent and a dev-tier planning agent (2026-12-20). The deep tier's plan is the base, below, unchanged. Section A lists the lead's decisions. **Where A and the body differ, A wins.**

Research behind it: a research report, its notes and the bench, all kept outside the repo; CI never reads them. `data/research/PROVENANCE.md` names the files the policy rows came from.

## A. Audit decisions (lead, 2026-12-20)

**A1. Why this base.** All three plans chose the same architecture independently: Leptos CSR, rxing in a worker behind a gate, thin JS, an xtask build, an axum relay and chromiumoxide e2e tests. The deep plan was the only one checked against both research JSON files: all 156 competitor entries resolve, and its engine and window tables carry today's data. It also has the right staleness rule (90 days) and the right FTC wording.

**A2. Keys (1.5).** Keep the deep model: plain values in IndexedDB, shown masked, never logged or exported, attached only to that source's fixed origin. The dev plan's WebCrypto encryption is not adopted. Any same-origin script can call decrypt with the stored key, so it does nothing against the real risk, the 18 Pages sites sharing the origin. Settings says plainly what protects keys and what doesn't. **Added from the dev plan, the SENTINEL test:**
- Every request builder runs with the key `SENTINEL-KEY-123`.
- The key may appear only in requests to that provider's fixed origin, in its URL or headers, and never in a relay URL.

**A3. No retailer fetches, ever (dev 5.10).**
- The CSP's `connect-src` lists no retailer origin.
- An e2e test records every request in a full scan-to-card run. It fails on any host that is not self, a section-5 API origin or the relay.
- Check-live link templates come from formats already in the research notes and bench, or from the retailers' documented search URLs. Agents never load retailer pages from this Mac to check them.
- The owner taps each link once on a phone (owner item).

**A4. Extra e2e flows (7.3), from the dev plan:**
- **Negative scan.** A clutter frame, and a code with one wrong check digit: no accept within 6 s.
- **Typed fallback.** An ISBN shows "book, not looked up". A coupon or RCN code is refused with a message.
- **QR round trip.** A screenshot of the card's QR, decoded with rxing, equals the URL it encodes.
- **Keys.** `SENTINEL-KEY-123` typed into Settings reaches only its provider's host. It never shows in another request, the service-worker cache, the console or the DOM text, and "Forget all keys" empties the store.
- **Test clock.** `?today=YYYY-MM-DD` is honoured only in builds with the `test-clock` feature, for window tests.
- **Escaping.** A product named `<img src=x onerror=alert(1)>` renders as text.

**A5. Accessibility (7.4).** Our own CDP checks are the gate:
- every control has an accessible name (`Accessibility.getFullAXTree`);
- one h1 per screen;
- inputs at ≥ 16 px, so iOS doesn't zoom;
- tap targets ≥ 44 px;
- text contrast ≥ 4.5:1, computed from computed styles;
- safe-area padding;
- each verdict is a word plus an icon, never colour alone;
- the 360 px checks run in light and dark.

axe-core is optional. Add it only if its fetch is allowed and its release is at least 14 days old.

**A6. Gate G1 (7.2).**
- Add the dev plan's negative set to Corpus S: 500 frames with no code, plus codes with one wrong digit. Thresholds stay as in 7.2.
- Add one more threshold: median frames-to-accept ≤ 6 under the two-read rule.
- No zxing-wasm reference (lead's decision, 20 Dec 2026): G1 gates on the absolute thresholds only, and the report says so. That keeps npm and C++ out of the tests.

**A7. Errors on the browser side.** Use the dev plan's `pms_sources::SourceError`: `NotFound`, `RateLimited { retry_after }`, `Unavailable`, `AuthFailed`, `QuotaExhausted`, `BadPayload`, `Blocked` (a CORS or TypeError failure). One table test maps each upstream status or body to one class. The relay's mapping (6.2) is unchanged.

**A8. `cargo xtask third-party --check`.** Every direct dependency must have a row in THIRD_PARTY.md at its pinned version. CI runs it next to `policies --check`.

**A9. How the build is split (house Rust rules).**
- T02 declares every crate's dependencies up front, with `[workspace.lints.cargo] unused_dependencies = "allow"` until the code lands.
- T02 also generates Cargo.lock and passes the lock-age check. Later tasks never touch `Cargo.toml` or `Cargo.lock`; if one must, it asks the lead.
- Each agent works in its own git worktree, on its own crate or files, and commits on its own branch. The lead reviews, merges and pushes.
- Each worktree builds in its own target dir (`~/.cache/pms-target-<agent>`; the lead's gates use `pms-target-main`). Worktrees that share one overwrite each other's builds of the workspace crates, and cargo can then take a stale build as fresh (found 20 Dec 2026).

**A10. Licence.** No LICENSE file yet, and Cargo.toml has `publish = false` and no `license` field. Choosing one is the owner's call (for example Apache-2.0 or FSL-1.1-ALv2). No licence words appear on any public page until the owner approves them.

**A11. Not adopted.**
- The dev plan's 45/60-day staleness rules: the 90-day cap stays.
- The dev plan's shipping facts that the research doesn't state.
- The lead plan's askama-in-wasm UI: Leptos fits screens that update live.

**A12. First release.**
- Pages goes live after waves 0–3: scan, product, card, purchases and settings, in zero-key mode with BYO keys.
- The relay is built and tested but not deployed until the owner signs in to a host (T54).

---

# Universal Price Match Scanner: implementation plan (deep tier)

Written 2026-12-20 for the lead. This is a plan only: no code, repo or installs yet. Crate versions were checked on crates.io today under the two-week rule (newest non-yanked release published on or before 2026-12-06). Commands assume the skill's PATH line: `export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"`.

## 0. Main choices

- **All logic is Rust compiled to wasm32-unknown-unknown.** The UI is Leptos 0.8.23 (client-side rendering only). The decoder is rxing 0.9.4 in a Web Worker. GTIN handling, sources, the policy engine, purchase windows and .ics live in plain crates that also compile natively, for tests and the relay.
- **Build with a `cargo xtask`** that links `wasm-bindgen-cli-support =0.2.130` as a library, the same version as the `wasm-bindgen` crate. Nothing outside Cargo.lock gets installed: no trunk, wasm-pack, npm or wasm-bindgen CLI. CI runs the same command.
- **The non-Rust seam is small:** `sw.js` (about 60 lines, caching only), `boot.js` and `decoder-worker.js` (3 lines each), plus HTML, CSS, the manifest and the glue that wasm-bindgen generates.
- **Policy data.** The research JSON is copied verbatim into the repo. `data/retailers.toml` resolves competitor names to retailer ids. `data/overlay/<id>.toml` turns prose conditions into typed rules, and each rule is pinned to exact phrases of the research text. The importer writes a deterministic `policies.compiled.json`, which is embedded in the wasm.
- **Relay.** An axum binary serves Keepa, Best Buy and the UPCitemdb trial, with a bearer token per device and CORS limited to one exact origin. It is built and tested now and deployed once the owner picks a host.

## 1. Architecture

### 1.1 Repository `EvanMcDowell31/price-match-scanner` (public)

```
Cargo.toml (workspace; [workspace.dependencies] pinned with "=x.y.z"; [workspace.lints] unwrap_used/expect_used = "warn")
rust-toolchain.toml    channel "1.100.1", targets ["wasm32-unknown-unknown"], components ["clippy","rustfmt"]
.cargo/config.toml     [alias] xtask = "run -p xtask --"
clippy.toml            allow-unwrap-in-tests, allow-expect-in-tests, disallowed-methods = std::env::var (relay config only)
CLAUDE.md              repo rules: Rust only, the seam list in 1.2, gates, PATH line, one build at a time, never fetch retailer pages
THIRD_PARTY.md         direct crates (name, URL, licence, use) + data sources + test-only vendored files
crates/pms-core/       GTIN, money, model numbers, Product/Offer types          native + wasm, no I/O
crates/pms-policy/     compiled policy types, engine, windows, .ics, check-live links; feature "import" = raw schema,
                       overlay, validation (pulls toml; native only)
crates/pms-sources/    per-source request builders + response parsers + merchant-to-retailer resolution (no HTTP client)
crates/pms-decoder/    rxing wrapper: rlib (native bench) + cdylib worker entry (wasm)
crates/pms-web/        Leptos app (cdylib, wasm): screens, camera, worker host, fetch transport, IndexedDB, settings
crates/pms-relay/      axum relay (lib + bin)
crates/pms-testkit/    dev-only: EAN/UPC encoder, image degradations, Y4M writer, fixture loader
crates/pms-bench/      decoder accuracy and speed gate (bin)
crates/pms-e2e/        headless Chromium tests (chromiumoxide) + static server mounted at /price-match-scanner/
xtask/                 dist, policies, lock-age, icons, sizes
web/                   templates: index.html, boot.js, decoder-worker.js, sw.js, manifest.webmanifest, styles.css, config.toml
data/research/         the two extracted JSON arrays + PROVENANCE.md (source .md path, SHA-256, date)
data/retailers.toml, data/overlay/<id>.toml, data/policies.compiled.json (generated, committed)
fixtures/thirdparty/   bench responses; fixtures/docs/ = doc-derived samples; fixtures/gtin/
.github/workflows/ci.yml, deploy.yml
```

Dependencies point one way: `pms-core` ← `pms-policy`, `pms-sources` ← `pms-web`, `pms-relay`. The wasm crates never pull toml, tokio or reqwest. `pms-decoder` returns `(text, format)` only; normalising happens in `pms-core`.

### 1.2 The non-Rust seam (everything else is Rust)

| File | Size | Why it can't be Rust | What it does |
|---|---|---|---|
| `web/sw.js` | ~60 lines | A service worker is registered by script URL. Booting wasm inside it on every wake costs start-up time and gains nothing for caching code | precache, cleanup, cache-first for the shell, update message (2.5) |
| `web/decoder-worker.js` | 3 lines | `new Worker(url, {type:"module"})` needs a script URL | imports `pms_decoder.<hash>.js`, calls Rust `start()`; Rust sets `onmessage` |
| `web/boot.js` | 3 lines | the page needs a module entry; an external file keeps the CSP free of `'unsafe-inline'` | `init({module_or_path: "./pms_web_bg.<hash>.wasm"})` |
| `index.html`, `styles.css`, `manifest.webmanifest` | markup/data | platform formats | shell, CSP meta, styles, install data |
| wasm-bindgen glue | generated | produced by `wasm-bindgen-cli-support` | JS↔wasm bindings |
| Test only: `axe.min.js` (vendored, pinned, SHA-256 in THIRD_PARTY.md) | — | third-party test tool | accessibility audit |
| `ci.yml`, `deploy.yml`, relay `Dockerfile` | config | platform formats | CI, Pages, container |

### 1.3 Data flow, scan to cashier card

1. **Scan.** The user taps Scan, which calls getUserMedia. Each frame is cropped to the guide box and decoded by the worker (rxing) or by the native BarcodeDetector. Either path yields `(raw, format)`.
2. **Accept.** A read is accepted when two consecutive reads give the same `(gtin14, format)`. All camera tracks then stop.
3. **Normalise.** `pms_core::gtin::normalize(raw, format)` returns a `Gtin14` and a `GtinClass`. Restricted (RCN), coupon, demo, case-pack and variable-measure codes get a message and no lookup. ISBN and ISSN count as books, with check-live links only. A typed 8-digit code asks "small-package UPC-E or EAN-8?" and never guesses.
4. **Identity.** Lookups go: the IndexedDB cache; Open Food Facts (GTIN-13); on a miss, Open Products Facts and Open Beauty Facts in parallel; then whatever is configured: the relay's UPCitemdb trial, a user's own (BYO) UPCitemdb paid key, or the relay's Best Buy lookup, which carries `modelNumber`. The results merge into `Product{gtin14, name, brand, model, size, color, category, field_sources}`. The user can edit brand, model and size, since the model number is what cashiers check.
5. **Store context.** The user picks "I'm at" once and the app remembers it. There is no geolocation in v1. The channel is in-store, and the shelf price is optional.
6. **Offers.** Sources run in parallel, each within its own budget: Open Prices; SearchApi with a BYO key (google_shopping, kroger_product); Serper with a BYO key; Keepa and Best Buy through the relay; UPCitemdb offers, marked stale by `updated_t`; and prices the user types. Each becomes `Offer{competitor, seller: FirstParty|Marketplace|Unknown, price: Cents, shipping, in_stock: Yes|No|Unknown, url, observed_at, identity: ExactGtin|ExactModel|UserAsserted|Fuzzy, deal_flags, source}`.
7. **Engine.** `evaluate(...)` runs once per offer and returns a `Verdict{status, reasons, ask, saving, proof_advice}`. Offers sort as: will match (lowest ask first), then check first, then won't match.
8. **Product screen.** It leads with "Ask for $X at <store>", then lists the offers with their verdicts and reasons. Each competitor gets "Check live" buttons, which open its search page by model or by UPC in the user's browser (`target="_blank" rel="noopener noreferrer"`). There is also an "Add a price you found" form.
9. **Cashier card and purchases.** The card shows one chosen offer. "I bought it" records a Purchase, which computes the windows, the reminders and an .ics export.

### 1.4 Storage

- **Database.** IndexedDB database `pms` (schema v1), accessed through `idb` 0.6.5 behind a `Store` trait. An in-memory implementation serves the native tests. Migrations are written in Rust and keyed by schema version.
- **Stores:** `settings` (home store, member tiers, proof preference), `keys`, `products` (30 days), `offers` (TTL per source; Best Buy hard-capped at 72 h), `typed_prices`, `purchases`, and `scans` (the last 200).
- **Persistence.** The app calls `navigator.storage.persist()` after install or after the first purchase is saved. Before saving a first purchase, an iPhone user in a Safari tab sees an "Add to Home Screen" prompt, because tabs lose script-written data after 7 days without use.
- **Backup.** JSON export and import, without keys unless asked.
- **Policies** are not stored in IndexedDB. They are compiled into the wasm, so code and data always ship together.

### 1.5 How API keys are kept

- **Browser-direct BYO keys** (SearchApi, Serper, UPCitemdb paid) live in the `keys` store. They are entered on the device, shown masked (last 4 characters only), never logged and left out of exports, and Settings has a "Forget all keys" button. The transport attaches a key only when the request URL's origin equals that source's fixed origin, which a unit test pins. The CSP's `connect-src` is a second fence. Requests use `credentials:"omit"` and `referrerPolicy:"no-referrer"`.
- **Keys that may not sit in the browser** (Keepa by its terms; Best Buy and the UPCitemdb trial because CORS blocks them) live only in the relay's secrets. The device holds just a relay URL and a revocable token for that device.
- **Flag:** 18 of the owner's repos already serve Pages on `https://evanmcdowell31.github.io`. They all share one origin, so a script on any of them can read this app's IndexedDB, keys included. Section 9 has the options.

### 1.6 Offline behaviour

After the first load, the shell, both wasm files and the policies are precached. Offline, the app still scans and normalises, shows cached identities and prices with their age, takes typed products and prices, gives verdicts and the cashier card (its QR is made on the device), and records purchases, windows and .ics exports. Identity lookups for new products, Open Prices, BYO sources and the relay need the network, and so do check-live pages, which open in the user's browser. The UI then says "Offline — showing saved data from <date>". Fetches give up after 8 s (`AbortController`).

## 2. Key technical choices

### 2.1 UI in Rust: Leptos 0.8.23, client-side rendering only (`features = ["csr"]`, MSRV 1.88)

**Why Leptos:**
- Fine-grained signals with no virtual DOM.
- A real DOM, so VoiceOver, TalkBack and the iOS keyboard work.
- `view!` escapes text.
- Client-side rendering needs no server and no Leptos CLI.

**No `leptos_router`.** There are five screens, with hash routes parsed in Rust: `#/scan`, `#/p/<gtin14>`, `#/card/<offer-id>`, `#/purchases`, `#/settings`. That saves bytes, and a refresh can never hit a Pages 404. Size budget: `pms-web` wasm ≤ 700 KB gzip, enforced from task T03 on.

**Rejected:**
- Dioxus 0.7: its `dx` CLI is one more tool to pin, and the runtime is bigger.
- Yew: virtual DOM, slower release pace.
- Sycamore: smaller ecosystem.
- egui/eframe: a canvas UI has no DOM semantics, weak screen-reader and iOS text input support, and a larger wasm.
- Raw web-sys: verbose and no escaping.
- askama pages: Pages is static, and the app must work offline in a store.

### 2.2 The wasm build pipeline, and how CI runs it

`CARGO_BUILD_JOBS=4 nice -n 10 cargo xtask dist --base /price-match-scanner/` does the following:
1. `cargo build --release --locked --target wasm32-unknown-unknown -p pms-web -p pms-decoder`, in a single cargo process.
2. It checks that `wasm-bindgen` and `wasm-bindgen-cli-support` have the same version in Cargo.lock (0.2.130). If they differ, it stops with a clear message instead of failing later on a schema mismatch.
3. `wasm_bindgen_cli_support::Bindgen::new().input_path(p).web(true)?.typescript(false).generate(out)` runs for each module.
4. Files are renamed with a content hash (sha2 0.11.3). `index.html`, `manifest.webmanifest`, `boot.js`, `decoder-worker.js` and `sw.js` are rendered from `web/` with the precache list, VERSION and the relay origin. It writes `.nojekyll`, plus a `404.html` that links back to `./`.
5. It prints raw and gzip sizes and fails over budget: app wasm 700 KB gzip, decoder 450 KB gzip, both starting values. The budgets hold only for the production build; a test build (`--features`) is measured but not held to them.
6. `--wasm-opt` is optional. It uses the `wasm-opt` crate 0.133.0, which builds Binaryen with cmake (present at /opt/homebrew/bin/cmake). Use it only if the budgets fail.

**Release profile:**
- `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.
- `opt-level = "z"` workspace-wide, with `[profile.release.package.pms-decoder] opt-level = 3` because decode speed matters.
- Target features stay at Rust 1.100's defaults. Never enable relaxed-simd or memory64, since iOS 26 has neither. Add `+simd128` to the decoder only if the gate shows a gain (Safari has it since 16.4).

**Pinned tools.** The toolchain is pinned by rust-toolchain.toml. Every crate is in Cargo.lock under the two-week rule, checked by `cargo xtask lock-age`, with an allowlist file. GitHub Actions are pinned by commit SHA. The headless Chromium used in CI is pinned by version and SHA-256.

**CI** runs the same xtask: see 7.5.

**Rejected:**
- trunk: it downloads wasm-bindgen and wasm-opt binaries at build time, and it is one more binary to install.
- wasm-pack: also an installer that fetches wasm-bindgen.
- cargo-leptos: SSR tooling.
- `cargo install wasm-bindgen-cli`: it works, but its version can drift from the lock. The library route turns drift into a build error.

### 2.3 Barcode decoder: rxing 0.9.4 (pure-Rust ZXing port, Apache-2.0)

**Setup:**
- `default-features = false, features = ["oned", "decoders"]`. This drops image, rayon, the encoders and client_support. It still pulls chrono, regex and num, and their wasm cost is measured in T25.
- Hints: possible formats EAN_13, EAN_8, UPC_A and UPC_E, with TryHarder on alternate frames (tuned in the gate).

**Pipeline:**
- The main thread calls `createImageBitmap(video, crop)` and transfers the bitmap to a module worker.
- In the worker, Rust draws it on an OffscreenCanvas, reads the ImageData, converts it to luma and runs rxing.
- One frame is in flight at a time; frames that arrive meanwhile are dropped.

**Android:** if `BarcodeDetector` exists and `getSupportedFormats()` includes ean_13, ean_8, upc_a and upc_e, use it. It is bound with a hand-written `#[wasm_bindgen] extern` block, so no `web_sys_unstable_apis` cfg is needed. Otherwise rxing runs there too. Both paths feed the same normaliser, which accepts 12 or 13 digits for upc_a and 6, 7, 8, 12 or 13 for upc_e (rxing, like Java ZXing, should give 12 and 8; checked in T25).

**Why rxing:**
- It keeps the decoder in Rust with no JS glue.
- One code path covers iOS, desktop and Android without Play services.
- It comes from the same ZXing line as the research's pick.

**Proof:** gate G1 must pass before the UI depends on rxing, and G2 must pass on real phones before launch (7.2).

**Plan B, if G1 still fails after tuning:**
1. Write our own scanline EAN/UPC decoder in Rust (deep tier, about 3 days).
2. barcode-detector 3.2.6 with a self-hosted zxing-wasm 3.1.9 reader (SHA-256 98354cd6…77811f1). This adds JS glue from npm, so it needs the owner's OK.
3. A STRICH trial (€99 a month).

**Rejected:**
- zxing-wasm as the first choice: it brings a JS seam and C++.
- The zxing-cpp Rust bindings: there is no libc++ for wasm32-unknown-unknown.
- zxing-js and quagga2: JavaScript, and weaker in reports.
- Native-only: no iPhone has it.

### 2.4 Camera handling on iPhone

- **Start.** Only from a tap: `getUserMedia({video:{facingMode:{ideal:"environment"},width:{ideal:1280},height:{ideal:720}},audio:false})`. On OverconstrainedError, retry with facingMode alone. The video element is `<video playsinline muted autoplay>`.
- **Capabilities.** Read `track.getCapabilities()`:
  - The torch toggle appears only if `torch` is listed.
  - The zoom slider appears only if `zoom` is listed. If zoom.max ≥ 2, start at 1.5: zoom 1 is the wide lens on the triple and dual-wide virtual cameras, and a higher zoom keeps the phone back, away from the slow macro switch.
  - Never send `focusMode` on iOS. On Android, send `focusMode:"continuous"` only if it is listed.
- **Frames.** Use `requestVideoFrameCallback`, falling back to requestAnimationFrame. Crop to the guide box and scale it to at most 960 px wide; an EAN-13 needs at least 190 px.
- **Guidance.** After 4 s without a read: "Move the phone back a little and let the barcode fill the box." After 10 s, the typed-entry field gets focus.
- **Stopping.** Stop every track on accept, on `visibilitychange` to hidden, on `pagehide` and on leaving the screen. Restart only from a tap.
- **Errors:**
  - NotAllowedError: a message pointing to Settings › Safari › Camera, and typed entry.
  - NotFoundError and NotReadableError: their own messages.
- **Layout.** A CSS grid sized with `100dvh`. With `min-aspect-ratio: 3/4` (the iPhone Duo's outer display, or landscape), video and controls sit side by side.
- **iOS 26 and 27** take one design. Service-worker static routing is an optimisation, feature-detected in 2.5.

### 2.5 Service worker (`web/sw.js`, thin JS, templated by xtask)

- **install:** `caches.open("pms-<VERSION>")` and `addAll(PRECACHE)`. If `event.addRoutes` exists (iOS 27+ and current Chrome), add rules, inside try/catch, that send the API origins straight to the network.
- **activate:** delete the other `pms-*` caches, then `clients.claim()`.
- **fetch:** same-origin GET only.
  - Navigations get the cached `index.html`, with the network as fallback.
  - Hashed assets are served cache-first.
  - Nothing else is intercepted, including every cross-origin API call, so API responses and keys never enter SW caches.
- **message `{type:"SKIP_WAITING"}`** calls `skipWaiting()`. The Rust side shows "Update ready — Reload" and never reloads on its own, so nothing reloads mid-checkout.
- **Rejected:**
  - Workbox: npm, and bigger.
  - No service worker: no offline use.
  - Rust in the service worker: a wasm boot on every wake.

### 2.6 How the app is served under /price-match-scanner/

- **Paths:**
  - Every URL is relative (`./…`), with no `<base>`, and routing uses the hash.
  - Manifest: `id:"/price-match-scanner/"`, `start_url:"./"`, `scope:"./"`, `display:"standalone"`, with 192 and 512 px PNG icons and maskable versions.
  - The service worker is registered as `./sw.js` with scope `./`.
- **CSP.** Pages can't set headers, so the CSP is a `<meta>` tag: `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self' <API origins from section 5> <relay origin>; img-src 'self' data: blob:; style-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'`.
  - No `style="…"` attributes are allowed; Leptos `style:` goes through CSSOM, which the CSP permits.
  - v1 shows no product images, which avoids image licences and a wider CSP.
  - E2E fails on any `securitypolicyviolation` event.
- **Local checks.** The local and e2e servers mount `dist/` at `/price-match-scanner/`. A dist test rejects any absolute `src="/` or `href="/`.
- **Deploy:**
  - `actions/configure-pages`, `actions/upload-pages-artifact` (path `dist`), then `actions/deploy-pages`, with the Pages source set to "GitHub Actions".
  - Smoke test after deploy: 200 for `/`, `sw.js` and both wasm files; `content-type: application/wasm`; record `content-encoding`.

### 2.7 Pins checked today

| Use | Crate and version (published) | Licence |
|---|---|---|
| App, wasm | leptos 0.8.23 (10-31), wasm-bindgen 0.2.130 (10-30), wasm-bindgen-futures 0.4.80, web-sys 0.3.107, js-sys 0.3.107, serde 1.0.228 (1.0.229 yanked; 1.0.230 from 12-08 is too new), serde_json 1.0.156 (12-06), jiff 1.1.0 (12-02; 1.1.1 is too new) with civil dates only, qrcode 0.15.0 (SVG only), percent-encoding 2.3.2, idb 0.6.5, console_error_panic_hook 0.1.7, thiserror 2.0.21 | MIT/Apache, jiff Unlicense/MIT |
| Decoder | rxing 0.9.4 (11-08) | Apache-2.0 |
| Build | wasm-bindgen-cli-support 0.2.130, sha2 0.11.3, toml 1.2.3+spec-1.1.0, wasm-opt 0.133.0 (optional) | MIT/Apache |
| Relay | axum 0.8.9, tokio 1.54.1 (1.54.2 is too new), tower 0.5.3, tower-http 0.7.1 (`cors`), reqwest 0.13.5 (`rustls-no-provider`, `json`), rustls 0.23.48 (`aws_lc_rs` per the skill), aws-lc-rs 1.19.0, tracing 0.1.44, tracing-subscriber 0.3.23 | MIT/Apache/ISC |
| Tests | proptest 1.12.0 (`std` only), image 0.25.10, imageproc 0.27.0, chromiumoxide 0.9.1, icalendar 0.17.17 | MIT/Apache |

Transitive crates (rxing-one-d-proc-derive, chrono, regex and so on) are checked with `cargo xtask lock-age` when the lock is first generated, and young ones are pinned down with `cargo update -p … --precise`.

## 3. Data: from the research JSON to the policy table

### 3.1 Inputs

- **The two research files**, the policy notes kept outside the repo. Both were still being edited today, so line numbers will move.
  - `policies_general_electronics.md`: 20 retailer objects in its last ```json fence (lines 753–776 at 13:33). Since my first read, only Target's `excluded` and `notes` changed.
  - `policies_home_sporting_grocery.md`: 31 objects, with Fred Meyer separate from Kroger (fence lines 1347–2925, written 13:32). Its conventions (lines 1333–1345) define the nulls. For `onlineCompetitors`, [] means the retailer matches but names no sites, or doesn't match; null means unknown. A window of 0 means no adjustment; null means unknown. `checked` is 2026-12-20 on every row.
- **Extraction.** `cargo xtask policies extract <md> <name>` copies the last fence verbatim to `data/research/<name>.json` and records the .md's file name, SHA-256 and date in `PROVENANCE.md`. CI never reads the research folder.

### 3.2 Three layers

1. **Raw mirror: `pms_policy::raw::Retailer`.**
   - `deny_unknown_fields`, and duplicate keys are refused by a strict map visitor (see the skill's note on serde_json).
   - It has exactly the 21 keys in all 51 rows. Only `id`, `name`, `categories`, `checked` and `notes` are never null; every other field is null in some row (15 file-2 retailers have `matchesCompetitors: null`).
   - `holiday2026` is an object, null or free text (Home Depot's is a note), so its raw type is an untagged enum `Holiday | Note(String)`. A note is shown on the card, and any dates in it become overlay blackouts.
   - `onlineCompetitors[].domain` is null for generic entries and for named stores whose domain the researcher didn't know.
2. **Registry: `data/retailers.toml`.**
   - It holds every id that can be a store or a competitor: the 51 policy retailers plus about 55 competitor-only ids. Those are the 50 domains the lists name beyond the 51 (12 in file 1, such as Abt, Crutchfield and Grainger; 38 in file 2, from Zappos and Scheels to JOANN and Sears), 4 named stores without a domain (Eastbay, Carter's Country, Kansas Sampler, Field & Stream), and eBay for exclusions.
   - Fields: `id, name, domains[], aliases[], has_stores, wholesale_club, search.text = "https://…{q}"`, and an optional `search.upc`. `bass-pro-shops-cabelas` holds both basspro.com and cabelas.com.
3. **Overlay: `data/overlay/<id>.toml`.**
   - It holds the typed rules the engine needs where the research has prose: competitor scope, seller, stock, channel, category, membership-price rules, proof per channel, shipping, beat, blackouts, member tiers, window start, deal exclusions and the identity rule.
   - Every rule carries `pins`: exact, case-sensitive substrings that must occur in that retailer's raw row. If the research text changes, the pin fails, and a person must re-check the rule.
   - Three row-level fields come from `notes`:
     - `quote_source`, where the quote isn't from `policyUrl`. Ace Hardware's quote is an About Us sentence, shown as context and not as policy. Bass Pro's comes from a 2024 capture of a former address.
     - `status = "unconfirmed"`, where the notes doubt the policy still runs: Bass Pro ("Possibly stale") and Fred Meyer ("status in December 2026 is unconfirmed").
     - `window.kind = "sale_starts_within"` for Menards, whose 14 days run up to the start of a sale.

```toml
# data/overlay/best-buy.toml (abbreviated; every pin below occurs in today's row; one key per line)
id = "best-buy"
scope = "named"
identity = { rule = "model_required", pins = ["identical: brand, model number, color; new"] }
shipping = { rule = "excluded", pins = ["shipping and delivery charges"] }
window = { starts_from = "receipt", pins = ["counted from the day you receive the product"] }
exclude_deals = { kinds = ["clearance", "open_box", "refurbished", "coupon", "bundle"], pins = ["clearance, open-box, refurbished"] }
[[member_tiers]]
name = "My Best Buy Plus or Total"
own_window_days = 60
pins = ["60 days for My Best Buy Plus and Total members"]
[[blackouts]]
kind = "thanksgiving_thu_before_to_mon_after"
pins = ["from the Thursday before Thanksgiving through the Monday after"]
[proof.in_store]
live_page = "accepted"
printed_ad = "accepted"
screenshot = "unstated"
pins = ["show the competitor's ad or website"]
[[competitor]]
match = "amazon.com"
seller = "first_party_only"
stock = "required"
pins = ["sold by Amazon, not a Marketplace seller", "immediately available"]
[[competitor]]
match = "costco.com"
seller = "no_marketplace"
stock = "required"
membership_price = "live_in_store_only"
pins = ["not Marketplace sellers", "in store only and as a live offer, not a screenshot", "immediately available for shipping or Store Pickup"]
```

### 3.3 The compiled table

`data/policies.compiled.json` (schema 1) has sorted keys and a stable order. It is embedded in `pms-policy` with `include_str!` and parsed once (`LazyLock`). CI runs `cargo xtask policies --check`, which rebuilds the table and byte-compares it.

The core type:

```
Policy { matches_competitors: Tri, matches_own_online: Tri, in_store: Tri, online: Tri,
  competitors: Vec<CompetitorRule{ target: Named(RetailerId)|Any|AnyWithStores|Unnamed|CaseByCase|ManufacturerDirect, channels, seller, stock, categories, membership_price, proof_override }>,
  local_ads: Tri, local_ad_stores: Option<Any|Listed|Unnamed>, local_ad_miles: Option<u16>,
  local_store_rule: Option<CompetitorRule>, refuses_competitors: Vec<Channel>,
  exclude_retailers, exclude_deals, identity: ModelRequired|ModelOrUpc,
  proof: { in_store: ProofSet, online: ProofSet }, shipping, beat_bp: u16,
  own_window: { days: Option<u16>, starts_from, credit: Refund|StoreCredit }, competitor_window_days: Option<u16>,
  competitor_window_note: Option<String>,
  member_tiers, holiday: Option<Holiday>, blackouts, limits, how_to_request, policy_url: Option<Url>,
  policy_updated: Option<Date>, checked: Date, status: Confirmed|Unconfirmed, quote, quote_source: Option<Url>,
  holiday_note: Option<String>, requirements: Vec<String>, excluded: Vec<String> }
```

The verbatim requirement and exclusion lines are kept for the card.

### 3.4 Validation: the importer refuses to build when any check fails

- **Ids:** unique, matching `^[a-z0-9]+(-[a-z0-9]+)*$`.
- **Dates:** real `YYYY-MM-DD` dates. `checked` is no later than the build date. `policyUpdated` is no later than `checked`. In holiday objects, `purchaseStart ≤ purchaseEnd ≤ priceDropThrough`, and `claimBy ≥ purchaseEnd` when present.
- **URLs:** https only. A `policyUrl` host outside the retailer's domains (for example a web.archive.org copy) is allowed, but the card then labels it "archived copy".
- **Consistency:**
  - `matchesCompetitors:false` requires an empty `onlineCompetitors` and `localCompetitorAds != true`. `null` requires `onlineCompetitors: null`, which holds for all 15 such rows today.
  - `true` with an empty list and no local ads needs an overlay `scope`. Tractor Supply is the one case today ("Qualifying competitors are not named"), and it gets `unnamed`.
  - Window days must be 0–365.
  - Every retailer that matches anything needs a non-empty `quote`.
- **Resolution:** every competitor entry resolves (3.5), every pin occurs in its row, every raw retailer has an overlay, and every registry search template is https, contains `{q}` and points at one of that retailer's own domains.

### 3.5 Resolving competitor names to retailer ids

**Order:**
1. The domain, lower-cased and without `www.`, looked up in the registry.
2. The normalised name (lower case, `&`→`and`, punctuation, "inc" and ".com" removed) against `aliases`.
3. Generic entries ("none named", "Any retailer", a maker's own site…) must get a `scope` in the overlay: `any`, `any_with_stores`, `unnamed`, `case_by_case` or `manufacturer_direct`. A null domain alone doesn't make an entry generic, because step 2 runs first.

Anything else fails the build, with the list printed.

**Today's names, both files:** 156 entries, 100 distinct names.
- 88 names carry a domain (81 distinct domains) and resolve by it. This covers spellings such as "Microcenter", "Amazon.com", "Office Depot/OfficeMax" and "B&H Photo Video". It sends both "Bass Pro Shops" and "Cabela's" to `bass-pro-shops-cabelas`.
- 12 entries have no domain:
  - 5 generic in file 1, one each for B&H, JCPenney, Office Depot, Kohl's and Micro Center;
  - 5 named stores in file 2 that resolve by alias: "East Bay" and "Eastbay", "Carter's Country", "Kansas Sampler" and "Field & Stream";
  - 2 generic in file 2 that get `manufacturer_direct`: Dick's "Brands on DICK'S Shop All Brands page" and Bass Pro's "Manufacturer selling direct to consumers online".

**Merchants from APIs** go through the same resolver: Google Shopping `seller`/`source`, UPCitemdb `merchant`/`domain`, and Open Prices `osm_brand`. The seller is Marketplace only when the source says so explicitly; otherwise it is Unknown.

### 3.6 Dates

- **Today.** `today` is the device's local civil date: a JS `Date` turned into `jiff::civil::Date`. There is no tz database in the wasm, since every rule is in whole days.
- **On the card.** It shows `checked` and `policyUpdated`.
- **Staleness.** When `today - checked > 90` days, every verdict is capped at "check first", with a reason.
- **Holidays.** Holiday objects apply by purchase date, so they lapse on their own.
- **Blackouts** tied to Thanksgiving are computed (the 4th Thursday of November). For 2026 that is Thursday 26 Nov, so Best Buy's blackout runs from 19 to 30 Nov 2026 inclusive, pinned by a test.
- **Window end** = start + N days, inclusive. A test pins this convention, and the card says "by <date>".

### 3.7 How one row drives the engine

Best Buy, in store. The offer: Amazon, sold by Amazon, in stock, $179.99, typed 12 minutes ago, with the model matched exactly. Shelf price $199.99; today 2026-12-20; proof = live page.

| Step | Row/overlay data | Result |
|---|---|---|
| Matches competitors? | `matchesCompetitors: true`, `inStore: true` | continue |
| On the list? | offer domain amazon.com → `amazon` → `[[competitor]] match="amazon.com"` | ok |
| Seller | `first_party_only`; offer FirstParty | ok |
| Stock | `required`; offer Yes | ok |
| Deals and blackout | no deal flags; 12-20 is outside 11-19…11-30 | ok |
| Identity | `model_required`; ExactModel | ok + Info "colour must match too" |
| Freshness / policy age | 12 min / checked today | Info "staff will check the live price" |
| Proof | `proof.in_store.live_page = accepted` | ok |
| Price | shipping excluded, beat 0, 17999 < 19999 | ask $179.99, saving $20.00 |
| Limits | raw `limits` | Info "One price match at the time of purchase, per identical item, per customer" |

**Verdict: will match.** The card quotes `quote`, `policyUrl`, "checked 2026-12-20 · page dated 2026-10-30", and the proof line "Show the competitor's ad or website (live)".

## 4. The policy engine (`pms-policy::engine`)

**Signature:** `evaluate(policy, store_id, offer, product, Ctx{today, channel, proof: LivePage|Screenshot|PrintedAd|Photo, member_tier, shelf_price}) -> Verdict`.

**How the verdict forms.** Each rule emits reasons with a stable code and a severity of Block, Check or Info. The status is "won't match" if any reason blocks, otherwise "check first" if any asks for a check, otherwise "will match". The words used are only "Will match", "Check first" and "Won't match", always followed by "the store decides at the register". The app never says "lowest" or "guaranteed" (FTC 16 CFR 233).

### 4.1 Rules, in order

1. **Unknown policy.** `matchesCompetitors` null, and the offer is not the store's own site, gives Check `PolicyUnclear`. GameStop, which has every field null, adds "no published policy found".
2. **Own site.** If offer.competitor equals the store, use `matchesOwnOnline` and the own-site overlay (Target's live-on-phone rule, Walmart's special-event exclusions, Walgreens and Michaels). false gives Block, null gives Check.
3. **No competitor matching.** `matchesCompetitors:false` gives Block `StoreDoesNotMatchCompetitors`, with the quote, plus the suggestion `CheckOwnSite` (the store's own search link).
   - The refusal reaches only a side the row decides (`inStore` or `online` not null), or a side the overlay's `refuses_competitors` names with its pinned words (REI, Meijer and Ulta Beauty both sides, Sam's Club online, Amazon in store).
   - On a side left open it gives Check `ChannelUnconfirmed` instead (Hobby Lobby, Toys"R"Us and Wayfair in store).
4. **Channel.** Store side: `inStore`/`online`. Competitor side: the overlay channels (Staples stores and Staples.com have different lists; Kohl's stores take only printed local ads). A mismatch gives Block `ChannelNotAccepted`.
5. **Competitor scope:**
   - Named and on the list: ok.
   - A local store's ad, if `localCompetitorAds`, goes by the overlay's `local_ads.stores`:
     - `listed`: resolved like the store's online price, so a store off the list gives Block `NotOnCompetitorList` (Best Buy, BJ's, Staples).
     - `any`: a named store keeps its own rule, and any other store's ad takes the `*` entry's terms; either way Info `LocalAreaRequired`.
     - `unnamed`: a named store keeps its own rule; any other store's ad gives Info `LocalAreaRequired` plus Check `CompetitorListUnpublished` (Home Depot, O'Reilly, Advance, PetSmart).
     - No `*` entry to fall back on gives Check `LocalAdsUnclear`. With `local_ads.miles` (Bass Pro 100, Fred Meyer 20), a covered ad also gets Check `DistanceUnconfirmed`.
   - `any`: ok.
   - `any_with_stores`: ok if the registry says `has_stores && !wholesale_club`.
   - `unnamed`: Check `CompetitorListUnpublished`.
   - `case_by_case`: Check `CaseByCase`.
   - `manufacturer_direct`: an offer whose merchant name, normalised, equals the product's brand gives Check `BrandSiteUnconfirmed`, because Dick's brand list is a live page the app doesn't read. Makers named in a list (Nike at Dick's) resolve as named competitors instead.
   - In `exclude_retailers` (Home Depot: eBay, Wayfair, Costco, Sam's Club) or off the list: Block `NotOnCompetitorList`.
6. **Seller.** Under `first_party_only` or `no_marketplace`, a Marketplace seller gives Block, and an Unknown seller gives Check `SellerUnconfirmed`. Menards, at Home Depot, is under `no_marketplace`. Its entry doesn't say "sold and fulfilled by", but the row's exclusion of "third-party marketplace sellers on the named sites" covers it.
7. **Stock.** When stock is `required`: No gives Block `OutOfStock`; Unknown gives Check.
8. **Category** (BJ's: TVs only). Another category gives Block `CategoryNotCovered`; an unknown category gives Check.
9. **Membership price.** The rule is set per competitor: Best Buy accepts club prices only live in store, never as a screenshot; JCPenney excludes club and loyalty prices.
10. **Deal exclusions.** Clearance, open-box, refurbished, coupon, bundle, rebate, limited-time event or special order, set on the offer, gives Block. A flag that is unknown never blocks.
11. **Blackouts.** An offer dated inside one gives Block `HolidayBlackout`. Today's blackouts are Best Buy's Thanksgiving week and Home Depot's 2026 Black Friday sale (5–30 Nov), which comes from its `holiday2026` note.
12. **Identity:**
    - ModelDiffers: Block `DifferentModel`, with a caveat about retailer-exclusive "derivative" models.
    - ExactGtin with no model under `model_required`: Check `ModelNumberUnconfirmed`. Under `model_or_upc` (Micro Center): ok.
    - Fuzzy: Check `IdentityUnconfirmed`.
    - UserAsserted: Info "make sure the model number matches".
13. **Freshness.** Up to 6 h old: Info. Older: Check `PriceNotCurrent`. Open Prices observations always get Check `ProofNeeded`, because a crowd price is not an ad or a site staff can verify.
14. **Proof.** The user's proof form (default: live page) is checked against the channel's `ProofSet` and any competitor override (Home Depot accepts screenshots for Amazon).
    - Refused: Block `ScreenshotRefused` or `ProofFormatRefused`.
    - Another form required (Kohl's wants a printed ad): Block `ProofFormatRequired`.
    - Not stated: Check `ProofFormatUnstated`.
15. **Price:**
    - With shipping `included` (Lowe's), add the competitor's shipping; if it is unknown, Check.
    - Ask = price − ⌊(price·beat_bp + 5000)/10000⌋, which rounds the discount half-up to the cent.
    - Shelf known and ask ≥ shelf: Block `NotLower`.
    - Shelf unknown: Info "check it's lower than the shelf price".
16. **Policy age.** More than 90 days since `checked`, or an overlay `status = "unconfirmed"` (Bass Pro, Fred Meyer), caps the status at Check (`PolicyMayBeOutdated`).
17. **Info lines:** `limits`, quantity rules and `howToRequest`.

### 4.2 Price-adjustment windows (`pms-policy::windows`)

- **Own price drop.**
  - Start: the purchase date, or the received date when `starts_from = receipt|delivery` (Best Buy, B&H).
  - Days: the member tier's days if the user has that tier, else `ownPriceDropWindowDays`.
  - 0 means no window; null means "not stated".
  - Menards (`sale_starts_within`): a sale must start within 14 days after the purchase. The reminder falls on the last such day. The payout is a Merchandise Credit Check, which can't be used on menards.com.
- **Holiday.** If the purchase date falls inside `[purchaseStart, purchaseEnd]`, the holiday close is `claimBy`, or `priceDropThrough` when that is missing. The window closes on the later of the holiday close and the standard close. With `claimBy` null, add "no claim deadline published; claim by <priceDropThrough> to be safe".
- **Competitor drop after purchase:** `competitorPriceDropWindowDays` (Home Depot 30; Staples, JCPenney, Office Depot and Dick's 14). Best Buy's 0 carries a note about its FAQ conflict.
- **Reminders and .ics.** Each window gets an all-day VEVENT on its close date, with `VALARM TRIGGER:-PT39H` (09:00 two days before).
  - Hand-written, about 120 lines: CRLF line ends, 75-octet folding, escaping of `\ ; , newline`, `UID:<purchase>-<kind>@price-match-scanner`, a UTC `DTSTAMP`, and `DTSTART;VALUE=DATE` with DTEND on the next day.
  - The description carries the quote and URL.
  - Download through a Blob and `<a download>`.

### 4.3 Test cases that pin the rules (`crates/pms-policy/tests/it/engine.rs`, with today's compiled table; the file-2 rows were checked against its JSON today)

| Test | Setup | Expect |
|---|---|---|
| `bestbuy_amazon_first_party_in_stock` | worked example 3.7 | Will, ask 17999 |
| `bestbuy_amazon_marketplace` | seller Marketplace | Won't `MarketplaceSeller` |
| `bestbuy_amazon_seller_unknown` / `_stock_unknown` | Unknown | Check `SellerUnconfirmed` / `StockUnconfirmed` |
| `bestbuy_amazon_out_of_stock` | in_stock No | Won't `OutOfStock` |
| `bestbuy_newegg_not_listed` | newegg.com | Won't `NotOnCompetitorList` |
| `bestbuy_costco_member_price_screenshot` / `_live` | membership flag | Won't / Will + proof note |
| `bestbuy_blackout_2026` | offer on 11-19, 11-30 / 11-18, 12-01 | Won't `HolidayBlackout` / Will |
| `bestbuy_gtin_only_model_unknown` vs `microcenter_gtin_only` | ExactGtin, no model | Check `ModelNumberUnconfirmed` vs Will |
| `bestbuy_derivative_model` | product UN65DU7200, offer UN65DU720D | Won't `DifferentModel` + caveat |
| `target_vs_amazon` | Target store | Won't `StoreDoesNotMatchCompetitors` + CheckOwnSite(target) |
| `target_vs_target_com_live` / `_screenshot` | own site lower | Will / Won't `ScreenshotRefused` |
| `walmart_vs_walmart_com_rollback` / `_marketplace` | deal flag / seller | Won't (special event) / Won't |
| `kohls_store_vs_amazon_online` / `_local_printed_ad` / `_ad_screenshot` | channel, proof | Won't `ChannelNotAccepted` / Will / Won't `ProofFormatRequired` |
| `bjs_tv_amazon` / `bjs_blender` / `bjs_category_unknown` | category | Will / Won't / Check |
| `officedepot_any_competitor` | unnamed list | Check `CompetitorListUnpublished` |
| `jcpenney_any_retailer` / `_amazon_marketplace` | scope any | Will / Won't |
| `staples_store_vs_grainger` / `staples_store_complete_screenshot` | .com-only competitor; store proof | Won't `ChannelNotAccepted` / Will |
| `bh_case_by_case`, `macys_unknown`, `gamestop_no_policy` | null fields | Check |
| `homedepot_amazon_screenshot` | first party, screenshot | Will + Info "must ship to your area" |
| `homedepot_walmart_screenshot` / `_costco` / `_menards_seller_unknown` | | Check `ProofFormatUnstated` / Won't `NotOnCompetitorList` / Check `SellerUnconfirmed` |
| `homedepot_black_friday_2026` | dated 11-20 / 12-01 | Won't `HolidayBlackout` / Will |
| `dicks_screenshot` / `dicks_live_url_amazon_first_party` | proof | Won't `ScreenshotRefused` / Will |
| `dicks_nike_com` / `dicks_brand_site_yeti` | named maker / merchant "YETI" equals product brand | Will / Check `BrandSiteUnconfirmed` |
| `academy_beat_5pct` | Amazon first party; 10000 → 9500; 1999 → 1899 | Will with beat Info |
| `lowes_amazon_first_party_shipping_unknown` | shipping included | Check |
| `tractorsupply_any_offer` | empty list, scope `unnamed` | Check `CompetitorListUnpublished` |
| `fredmeyer_amazon` / `basspro_walmart` | status unconfirmed | Check `PolicyMayBeOutdated` |
| `walgreens_vs_amazon` / `_vs_walgreens_com_regular` | matchesCompetitors null / own site | Check `PolicyUnclear` / Will |
| `stale_offer_3_days`, `policy_checked_120_days_ago`, `not_lower_than_shelf` | | Check / Check / Won't `NotLower` |
| `win_bestbuy_holiday_2026_11_15` | received 11-15 | closes 2027-01-15 (holiday) |
| `win_bestbuy_2026_10_29` / `2027_01_05` | outside holiday | 2026-11-13 / 2027-01-20 |
| `win_bestbuy_plus_2026_12_28` | member tier | 2027-02-26 (60 days beats the holiday) |
| `win_target_2026_11_01` / `2026_12_24` / `2026_12_25` | holiday 11-01…12-24, claimBy null | 2026-12-24 + "no claim deadline" / 2027-01-07 / 2027-01-08 |
| `win_homedepot_2026_12_01` | own 30, competitor 30 | 2026-12-31 for both |
| `win_menards_2026_12_01` | `sale_starts_within` 14 | last sale start 2026-12-15 + credit-check note |
| `ics_golden`, `ics_folding_75`, `ics_escaping`, `ics_parses` (icalendar dev-dep) | | byte-equal / parses |

There are also proptest laws: the verdict is the same for any order of reasons, and lowering the offer price never turns Will into Won't.

## 5. Sources for v1

| Source | Mode | Request (GTIN spelling) | Fields used | Limit we enforce | Cache | Attribution |
|---|---|---|---|---|---|---|
| Open Food Facts v2 | browser, no key | `GET https://world.openfoodfacts.org/api/v2/product/{gtin13}.json?fields=code,product_name,brands,quantity,categories_tags,countries_tags,last_modified_t` | name, brand, size, category; `status` 0 means not found | ≤10/min per host (their limit is 15) | 30 d | "Product data © Open Food Facts contributors, ODbL" + link |
| Open Products Facts, Open Beauty Facts | browser, no key | same path on `world.openproductsfacts.org` / `world.openbeautyfacts.org`, run in parallel after an OFF miss | same | same | 30 d | same, per database |
| Open Prices | browser, no key | `GET https://prices.openfoodfacts.org/api/v1/prices?product_code={gtin13}&location__osm_address_country_code=US&order_by=-created&size=20`, sorted by `date` on the device (never the 12-digit form, which returns 0) | price, currency (USD only), date, discount, `location.osm_*` | ≤10/min | 6 h | "Prices: Open Prices (Open Food Facts), ODbL" |
| UPCitemdb trial | **relay** (CORS-blocked) | `GET https://api.upcitemdb.com/prod/trial/lookup?upc={gtin12 or gtin13}` | title, brand, model (ignored when it equals the UPC), offers (merchant, domain, price, `updated_t`) | 100/day per relay IP; the relay stops at 90 | 24 h | "UPCitemdb" |
| UPCitemdb paid | browser, BYO key | `/prod/v1/lookup?upc=…`, headers `user_key`, `key_type: 3scale` | same | DEV plan: 15 lookups per 30 s | 24 h | same |
| SearchApi.io | browser, BYO key | `GET https://www.searchapi.io/api/v1/search?engine=google_shopping&q={brand model, else gtin12}&gl=us&api_key=…`; `engine=kroger_product&product_id={gtin14 minus check digit}` | title, price text, seller, link; Kroger: price, original_price, availability, store_id | at most 2 calls per scan (a setting) | 6 h | "via SearchApi (Google Shopping)" |
| Serper | browser, BYO key | `POST https://google.serper.dev/shopping`, `X-API-KEY`, `{"q":…,"gl":"us"}` | title, price, source, link | 1 call per scan | 6 h | "via Serper" |
| Keepa | **relay** (key stays on the server) | `GET https://api.keepa.com/product?key=…&domain=1&code={gtin12 or gtin13}` | the AMAZON series is a first-party price (−1 = none); NEW is the marketplace low (confirm both in Keepa's docs in T20) | 20 tokens/min (Starter) | 1 h at the relay | "Data by Keepa" (welcome, not required) |
| Best Buy Products API | **relay** (CORS-blocked) | `GET https://api.bestbuy.com/v1/products(upc in(…12,…13))?format=json&show=sku,name,upc,modelNumber,manufacturer,regularPrice,salePrice,onSale,priceUpdateDate,onlineAvailability,inStoreAvailability,url,categoryPath.name&apiKey=…` | identity including `modelNumber`, and the category path (without its "Best Buy" root) for the engine's category rule; Best Buy's own price, as a competitor or for its own-site check | 5/s, 50k/day | 6 h; **72 h hard cap** at relay and device | "Product data and prices from Best Buy", shown conspicuously |
| Typed prices | on device | form: competitor, price, URL, seller, stock, proof form | — | — | kept | — |
| Check live | opens the user's browser | registry templates, e.g. `https://www.amazon.com/s?k={q}` with q = brand + model, or the UPC | — | — | — | plain-text names, no logos |

**Money.** `Cents(i64)` is parsed from the price text or from serde_json's decimal text, never through f64 arithmetic. More than 2 decimals rounds half-up and adds an Info line.

**Card QR URLs.** A QR URL must be on the competitor's own domain, with tracking parameters (`utm_*`, `tag`, `affid` and similar) stripped. Otherwise the QR falls back to the check-live search URL, so UPCitemdb redirect links and Google URLs never appear.

**Zero-key mode** is the default. It gives the Open Food Facts family, Open Prices, typed prices, check-live links, policies, the card and purchases, and Settings lists which sources are on.

**Never built:** the Kroger API, the Walmart affiliate API, the Amazon Creators API, Instacart, Flipp, Google Shopping direct, eBay Browse, or any fetch of a retailer page, from the app or from tests.

## 6. The relay (`pms-relay`)

### 6.1 Endpoints and access

**Endpoints** (all JSON, `v1`):
- `GET /v1/health`: version and configured sources.
- `GET /v1/upcitemdb/lookup?gtin=<14>`
- `GET /v1/keepa/product?gtin=<14>`
- `GET /v1/bestbuy/product?gtin=<14>`

The GTIN is validated with `pms_core::gtin`. Replies use the shared `pms_sources` types: `{source, fetched_at, cache:"hit"|"miss", found, product?, offers[], attribution}`. Outbound hosts are allowlisted in code (api.keepa.com, api.bestbuy.com, api.upcitemdb.com), with a test.

**Auth.** `Authorization: Bearer <token>`, one token per device.
- `RELAY_TOKEN_SHA256` holds hex SHA-256 hashes, compared in constant time.
- `pms-relay mint-token --label owner-phone` prints a token once, plus the hash line for the host's secrets.
- Revoking a token means removing its hash.

**CORS.**
- The allowlist holds exactly `https://evanmcdowell31.github.io`, plus `http://127.0.0.1:<port>` for tests only.
- Preflight allows `authorization`, `Access-Control-Max-Age: 600`, and `Vary: Origin`.
- Any other Origin gets 403 `origin_not_allowed`.
- CORS can't tell the owner's 18 Pages sites apart, so the token is the real gate.

**Limits.**
- Each token gets 30 requests per 10 minutes and 300 per day.
- Upstream budgets: UPCitemdb trial 90/day (reset from `X-RateLimit-Reset`), Keepa 20 tokens/min, Best Buy 5/s.

**Cache.** An in-memory TTL map (capped at 10k entries) holds normalised output only. TTLs: Keepa 1 h, Best Buy 6 h (a `const` test keeps it ≤ 72 h), UPCitemdb 24 h; negative results 1 h. It is best-effort on hosts that scale to zero.

**Config** is read once at startup into a typed struct: `BIND_ADDR`, `RELAY_ALLOWED_ORIGINS`, `RELAY_TOKEN_SHA256`, `KEEPA_KEY`, `BESTBUY_KEY`, `UPCITEMDB_MODE=trial`. Clippy's `disallowed-methods` bans `std::env::var` anywhere else.

**Logs.** tracing with an INFO floor; tokens and keys are never logged, which a test checks.

### 6.2 How upstream failures are classified

| Upstream outcome | Relay reply | `code` |
|---|---|---|
| 2xx, parsed | 200 | — |
| 2xx "nothing found" (Best Buy total 0, UPCitemdb `items:[]`, Keepa no product) | 200 `found:false` | — |
| 429 | 503 + `Retry-After` (the upstream's, else 60) | `upstream_rate_limited` |
| Our own upstream budget used up | 503 + `Retry-After` until the reset | `upstream_quota` |
| 401/403 (our key) | 502, logged at error | `upstream_auth` |
| 5xx, 8 s timeout, connect or TLS error | 503 | `upstream_unavailable` |
| Body that doesn't decode | 502 | `upstream_bad_response` |
| Other 4xx | 502 | `upstream_rejected` |

Caller errors get JSON bodies: 400 `bad_gtin`, 401 `unauthorized`, 403 `origin_not_allowed`, 429 `rate_limited` with `Retry-After`, and JSON 404/405 through `method_not_allowed_fallback`. There are `thiserror` enums per layer, with no `unwrap` on request paths.

### 6.3 Tests and build

- **Tests:**
  - `oneshot` router tests for auth, CORS, validation and the error mapping.
  - Fake upstreams: small axum routers on `127.0.0.1:0` that serve the fixtures and inject 429, 500, garbage and stalls.
  - `#[tokio::test(start_paused = true)]` for TTLs, rate windows and the daily reset.
- **Build:** `rustls::crypto::aws_lc_rs::default_provider().install_default()` runs before any Client is built. The multi-stage `Dockerfile` pins its base images by digest and installs cmake for aws-lc-rs.

### 6.4 Deploy options for the owner

The owner picks one and signs in; the lead does the rest. Prices are not researched, so check them at decision time.
1. Fly.io: the Dockerfile as is, `fly secrets set`, and machines that stop when idle.
2. Render or Railway: the Dockerfile, with secrets set in their dashboard.
3. Cloudflare Workers: free tier. It needs a workers-rs adapter around the transport-agnostic core (deep tier, about 1 day), with the Cache API in place of the map.
4. Vercel Functions (Rust runtime): check support at decision time.
5. A small VPS: a static binary under systemd, with Caddy for TLS.

After deploy, the lead mints device tokens and sets the relay origin in `web/config.toml`, which goes into the CSP. Then the lead rebuilds and redeploys Pages.

## 7. Testing

### 7.1 Unit tests (native `cargo test`, one binary per crate under `tests/it/`)

- **One exception to one binary per crate.** pms-relay's `tests/logs.rs` runs in a process of its own: its log capture is the global subscriber, which must go in before any other test registers a callsite.
- **GTIN.**
  - Port all 68 checks of `gtin_check.py`: the GS1 7.9.1 example, real codes, the 4 UPC-E figures, the rejection list, the key table and the per-service spellings.
  - Also the exhaustive 1,000,000 six-digit UPC-E strings (90,000 non-canonical), the 200,000-code GTIN-12 round trip and the 580,000 EAN-8/UPC-E overlap count.
  - proptest laws: normalise is idempotent; any single-digit error is rejected; GTIN-12 → UPC-E → GTIN-12 round-trips.
  - One-off acceptance check: a differential run against `python3 -I gtin_check.py` on 100k random `(raw, format)` pairs, from a script kept outside the repo, with zero differences.
- **Money:** parsing ("$1,299.99", "1299.9", "1,299"), boundaries, basis-point rounding.
- **Model numbers:** normalisation (case, spaces, `-`, `/`); Exact versus DiffersBySuffix versus Different.
- **Engine and windows:** the table in 4.3.
- **Parsers against fixtures:**
  - From the bench, copied into `fixtures/thirdparty/`:
    - Open Food Facts v2/v3, found and not found (009800895007, 071662000240, 195950543698, 673419404235);
    - Open Products Facts 404s;
    - Open Prices, found (20 prices) and empty;
    - the six UPCitemdb files, trimmed to the parsed fields, with affiliate links replaced by example.com.
  - Doc-derived samples in `fixtures/docs/`, each with source URL and date, for SearchApi, Serper, Keepa and Best Buy. They are replaced by recorded real responses once keys exist.
  - Request-builder tests pin each source's GTIN spelling and URL.
- **Policy data.** `cargo xtask policies --check` plus importer tests: a tampered pin fails; an unknown competitor fails; a duplicate key fails; a bad date fails; a non-https template fails.

### 7.2 Decoder accuracy and speed check (`pms-bench`)

**Corpus S, synthetic and seeded:**
- 125 GTINs per format (EAN-13, EAN-8, UPC-A, UPC-E) = 500 codes.
- `pms-testkit` encodes them from GS1 tables, independently of rxing.
- Each is rendered clean (2–4 px per module) and with 8 degradations: blur σ 1.0 and 1.8, noise σ 12, 35% contrast, rotation ±8°, 15% perspective, a glare blob, 1.6 px per module, and JPEG quality 40.
- Each of the 4,500 frames is 960×360.

**Corpus R (optional):** public real-photo sets, such as the WWU Muenster Barcode Database and the ArTe-Lab 1D Medium Barcode set, if their licences allow (check at build time).

**Reference:** none (A6). G1 gates on the absolute thresholds below.

**Gate G1** must pass before T33 wires the decoder in. These are starting thresholds; the lead may tune them.

| Metric | Threshold |
|---|---|
| Clean set | 100% read, 0 misreads |
| Degraded set | read rate ≥ 90% and ≥ 0.95 × the reference's |
| Misreads (a wrong GTIN with a valid check digit) | ≤ 1 in 1,000 frames, and 0 after the two-identical-reads rule simulated over frame pairs |
| Speed, wasm in headless Chromium on this Mac | median ≤ 30 ms, p95 ≤ 80 ms per frame; native release numbers recorded too |
| Output | `bench/decoder-report-<date>.json` + `.md`, committed |

**Gate G2** is the owner, on real phones, before launch:
- Devices: iPhone Pro on 27.3, an iPhone on 26.x, the iPhone Duo outer display if available, and an Android phone with Play services.
- 20 products, among them a small UPC-E can, glossy curved packaging, a dim aisle and a shelf label.
- Pass: median time from tap to accept ≤ 2 s, 90th percentile ≤ 5 s, and zero wrong accepts.

### 7.3 End to end in headless Chromium (`pms-e2e`, chromiumoxide 0.9.1)

- **Browser.** `PMS_CHROME` defaults to `~/Library/Caches/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-mac-arm64/chrome-headless-shell` (Chrome for Testing 159.0.8154.6). The headless shell can't open a window.
- **Flags:** `--use-fake-ui-for-media-stream`, `--use-fake-device-for-media-stream`, `--use-file-for-fake-video-capture=<file>.y4m`.
- **Fake camera.** `pms-testkit` writes each Y4M itself (`C420jpeg`, 1280×720, 30 fps, about 60 frames): a barcode on a grey background with slight drift and noise. ffmpeg isn't needed. There is one file per format, so one browser per format test.
- **Server and network.** A static server mounts `dist/` at `/price-match-scanner/`. External API calls are answered from fixtures through CDP `Fetch.requestPaused`, so tests are hermetic and never reach a real API or retailer.
- **Waiting.** Waits are promises built on MutationObserver and evaluated with `awaitPromise`, never sleeps.
- **Flows:**
  1. Scan → GTIN shown, the reads counter ≥ 2, and the track `readyState=="ended"`.
  2. Typed entry with the camera permission denied.
  3. Product → Open Food Facts identity → typed Amazon offer → verdict chip.
  4. Card: QR SVG present, quote and date shown.
  5. "I bought it" → the window list → .ics content read from the Blob URL.
  6. Offline (`Network.emulateNetworkConditions`) → reload → the app works from the service worker.
  7. Update: a second dist build makes "Update ready" appear.
  8. The native-detector choice logic, with an injected `BarcodeDetector` stub with and without `upc_a`.
  9. Zero CSP violations.

### 7.4 Phone widths and accessibility

- **Viewports** (`Emulation.setDeviceMetricsOverride`, mobile, DPR 3): 320×568, 375×667, 390×844, 430×932, a wide-short one standing in for the iPhone Duo's outer display (600×520 until real figures exist), and landscape 844×390.
- **Assertions:**
  - no horizontal scroll;
  - the primary action is visible without scrolling on the Scan, Product and Card screens;
  - tap targets ≥ 44×44 px;
  - the card's model number at ≥ 28 px;
  - text zoomed to 200% still works;
  - `prefers-reduced-motion` is honoured.
- **axe-core** runs on every screen (vendored and pinned, injected via CDP). There must be no serious or critical violations.
- **Semantics:** verdicts are shown as text, not colour alone; scan results go out through `aria-live="polite"`; focus moves on each screen change.
- Screenshots are saved as CI artifacts for review.

### 7.5 CI (`.github/workflows/ci.yml`, ubuntu-24.04, actions pinned by SHA)

Steps:
1. `rustup toolchain install 1.100.1 --profile minimal -c clippy,rustfmt -t wasm32-unknown-unknown`, then `actions/cache` keyed on Cargo.lock.
2. `cargo fmt --all --check`
3. `cargo clippy --workspace --all-targets --locked -- -D warnings`, then `cargo clippy --locked --target wasm32-unknown-unknown -p pms-web -p pms-decoder -- -D warnings`.
4. `cargo test --workspace --locked --exclude pms-e2e`. `pms-web` also compiles natively, with browser-only code behind `cfg(target_arch = "wasm32")`, so its pure parts are tested here.
5. `cargo xtask policies --check`; `cargo xtask lock-age`, only when Cargo.lock changed.
6. `cargo xtask dist --base /price-match-scanner/`, which also checks the budgets and absolute paths.
7. e2e: download the Chrome for Testing headless shell for linux64 at a pinned version and SHA-256 (159.0.8154.6 if published, otherwise the nearest; check at build time). Then `PMS_CHROME=… cargo test -p pms-e2e --locked -- --test-threads=1`. Screenshots and reports are uploaded when it fails.
8. Decoder gate G1, synthetic part (`cargo run -p pms-bench --release -- gate`): on main, and on PRs that touch `pms-decoder`.

`deploy.yml` runs on push to main after CI passes. It needs `permissions: pages: write, id-token: write`, uses concurrency group `pages`, builds dist, deploys and runs the smoke test from 2.6. The relay workflow builds and tests only; it never deploys.

**On this Mac:** each agent builds in its own target dir (A9), one cargo process at a time. Builds run as `CARGO_BUILD_JOBS=4 nice -n 10`. While iterating, run single modules (`cargo test -p pms-core gtin::`). Only the lead runs e2e, one browser at a time.

## 8. Build order

Tiers: scout = mechanical, dev = one well-scoped file or crate, deep = cross-crate or design. "∥" means the task can be coded alongside others in its wave. Builds still queue one at a time.

| ID | Tier | Task | Inputs | Output | Acceptance |
|---|---|---|---|---|---|
| **Wave 0, serial** | | | | | |
| T01 | lead | Create the repo with the owner's gh login (`gh repo create EvanMcDowell31/price-match-scanner --public`), push over SSH, then `gh api -X POST repos/EvanMcDowell31/price-match-scanner/pages -f build_type=workflow` | — | repo, Pages on | `gh api …/pages` shows `build_type: workflow` |
| T02 | deep | Workspace skeleton: pins from 2.7, lints, toolchain, CLAUDE.md, THIRD_PARTY.md stub, empty crates for both targets, a hello Leptos app | this plan | compiling workspace | gates green; `cargo build --target wasm32-unknown-unknown -p pms-web` |
| T03 | deep | `xtask dist` (2.2) and templates in `web/` | T02 | `dist/` | loads at `/price-match-scanner/`; sizes printed; version check fires when tampered |
| T04 | deep | e2e harness (7.3): launcher, static server, CDP helpers, fixture interception | T03 | `pms-e2e` | hello smoke test passes headless |
| T05 | dev | `xtask lock-age` + allowlist | Cargo.lock | report + `--precise` lines | flags a crate published under 14 days ago, in a test with a canned API reply |
| T06 | dev | ci.yml + deploy.yml (7.5) | T03–T05 | green CI, live Pages | URL serves hello; wasm `content-type` correct |
| **Wave 1, all ∥** | | | | | |
| T10 | dev | `pms-core::gtin` + vectors + proptest | gtin_check.py + output | module + tests | 68 + exhaustive tests pass; differential run has 0 differences |
| T11 | dev | `pms-core::money` | — | `Cents` | boundary tests |
| T12 | dev | `pms-core::model` | research §4 | normaliser and comparer | derivative cases |
| T13 | deep | raw schema, strict parser, overlay format, validation, resolver, compiler, `xtask policies` | both JSONs | importer + compiled table | 3.4 checks; `--check` byte-stable |
| T14 | scout→dev | `retailers.toml`: scout lists names and domains from both JSONs; dev adds aliases and search templates | JSON | registry | resolver resolves all 156 entries (3.5); template tests |
| T15a–d | dev ×4 | overlays. File 1: (a) Target, Walmart, Best Buy, Amazon, Costco, Sam's, BJ's, Kohl's, Macy's, Nordstrom; (b) the other 10. File 2: (c) home, sporting and pets, 13 rows from Home Depot to Chewy; (d) grocery, pharmacy, beauty, crafts, baby and toys, auto, 18 rows | research prose + JSON | `data/overlay/*.toml` | all pins found; importer passes |
| T16 | scout | copy bench fixtures into `fixtures/thirdparty/` with a README (provenance, ODbL) | bench folder | fixtures | files byte-equal to the bench, except the UPCitemdb trims done in T18 |
| T17 | dev | parsers and requests: Open Food Facts family, Open Prices | fixtures | `pms-sources` modules | fixture tests; GTIN-13 spelling pinned |
| T18 | dev | UPCitemdb parser + trims + merchant resolver | fixtures, T14 | module | six fixtures parse; model equal to UPC is ignored |
| T19 | dev | SearchApi + Serper (doc samples saved first) | docs | module | sample tests; key-origin binding test |
| T20 | dev | Keepa + Best Buy (doc samples) | docs | module | csv −1 handling; `upc in(…)` URL |
| T21 | dev | `pms-testkit`: encoder, degradations, Y4M writer | GS1 tables | crate | golden module strings; rxing decodes clean renders |
| **Wave 2** | | | | | |
| T22 | deep | engine + windows (4.1–4.3) | T11–T13, T15 | `pms-policy` | every row of the 4.3 table passes |
| T23 | dev ∥ | `.ics` writer | T22 types | module | golden, folding, escaping, icalendar parse |
| T24 | deep ∥ | overlay review: re-read the research prose for every rule (bug hunt) | T15 | findings + fixes | every Block/Check rule traced to its quote |
| T25 | deep ∥ | `pms-decoder` (rlib + worker cdylib), OffscreenCanvas path, size measurement | T21 | crate | decodes testkit frames; wasm gzip size reported |
| T26 | deep | gate G1 (7.2) | T21, T25 | report | thresholds met, or plan B escalated to the lead |
| T27 | deep ∥ | relay (6) | T10, T18, T20 | `pms-relay` | 6.2 mapping tests, auth/CORS/cache/limits, no secrets in logs |
| **Wave 3** | | | | | |
| T30 | deep | app shell: state, hash routes, store picker, panic hook, error boundary | T03, T22 | `pms-web` skeleton | e2e navigation |
| T31 | dev ∥ | IndexedDB `Store` + memory implementation + migrations + export | T30 | module | native tests on the memory store; e2e round-trip |
| T32 | dev ∥ | fetch transport: budgets, timeouts, key-origin binding, no-referrer | T19 | module | unit + e2e interception |
| T33 | deep | camera + scan loop + worker host + native detector (2.3–2.4) | T25, T26 pass | scan screen | e2e flows 1, 2, 8 |
| T34 | deep | lookup orchestrator: identity merge, offers, caching, offline | T17–T20, T31, T32 | module | e2e flow 3 + offline flow |
| T35 | dev ∥ | product screen and typed-price form | T34 | UI | e2e flow 3 |
| T36 | dev ∥ | cashier card: QR, quote, proof rules, wake lock if available | T22 | UI | e2e flow 4; ≥ 28 px model number |
| T37 | dev ∥ | purchases + windows + .ics download | T22, T23 | UI | e2e flow 5 |
| T38 | dev ∥ | settings: keys, relay, tiers, licences and attribution page, "not affiliated" note | T31 | UI | keys masked; export without keys |
| T39 | dev ∥ | sw.js, manifest, icons (`xtask icons` draws PNGs with the image crate) | T03 | files | e2e flows 6–7; Chromium's installability check passes |
| T40 | dev ∥ | relay client + health check in Settings | T27 | module | e2e against a local relay |
| T41 | dev ∥ | relay Dockerfile, `mint-token`, `docs/relay-deploy.md` | T27 | files | `docker build` in CI only, not on this Mac |
| **Wave 4** | | | | | |
| T50 | dev → deep | re-extract both research files just before launch, rerun the importer, and re-check any rule whose pin fails (deep) | latest files | data | importer and 4.3 pass; PROVENANCE.md updated |
| T51 | dev → deep | full e2e, widths, axe (7.3–7.4); then deep bug hunt across flows | all | tests + fixes | CI green |
| T52 | scout | THIRD_PARTY.md against direct dependencies | Cargo.toml | file | every direct crate listed |
| T53 | lead | deploy, smoke test, send the owner the URL and the G2 checklist (dev writes `docs/device-test.md`) | — | live app | smoke passes |
| T54 | lead | relay deploy after the owner's sign-in (6.4), tokens, CSP origin, redeploy Pages | owner's choice | live relay | `/v1/health` from the phone |

Critical path: T02 → T03 → T04 → T13 → T22 → T30 → T33 (after T26) → T34 → T51 → T53. The longest parallel branch is the decoder, T21 → T25 → T26; start it in Wave 1.

## 9. Risks, decisions and owner-only items

### Risks

1. **Real-phone decode quality is unmeasured, for every option.** This is the largest risk. G1 checks it before the UI depends on rxing, G2 checks it on real phones, and plan B is ready (2.3).
2. **iPhone close focus.** Mitigated by the 1.5× zoom start, the "move back" hint, the torch toggle and typed entry. Only G2 will tell.
3. **A wrong "will match" in front of a cashier.**
   - Mitigations: rules pinned to quotes, the T24 review, "check first" whenever data is unknown, the 90-day staleness cap and the wording "the store decides".
   - Policies keep changing, as Target did in July 2025, so the research should be re-run quarterly and before Black Friday.
4. **Zero-key mode will rarely have prices for electronics.** Open Prices had 2,831 US prices in the last 30 days, mostly groceries, and Open Food Facts doesn't hold the AirPods or the LEGO test products. Its value is policy, typed prices, check-live links and the card. The UI says so plainly.
5. **The research is still changing.** Both files changed today after my first reads: at 13:33 file 1 reworded Target's notes. Extraction records each file's SHA-256, pins fail loudly on rewording, and T50 re-extracts before launch.
6. **Same-origin exposure.** 18 Pages sites share the app's origin (1.5).
7. **Pages limits.** No custom headers, so the CSP is a meta tag, with no COOP or COEP; the app needs neither. Cache-Control can't be set, but hashed names and the service worker cover it.
8. **Two-week rule.** It may hold back a crate fix; exceptions go in the repo's CLAUDE.md.
9. **Check-live templates can change** without notice. The owner spot-checks them, and fixing one is a data-only change.

### Decisions where readings differ materially (lead or owner)

- **Where keys live.** The spec says "API keys … kept only on the device", while Keepa's terms want keys on a server. This plan keeps browser-callable BYO keys on the device and puts Keepa and Best Buy keys in the relay's secrets; the device keeps only a relay token.
- **Shared origin.** The options are:
  - (a) Accept it for a personal tool, with provider-side spend caps. **Recommended for v1.**
  - (b) A custom domain, which gives the app its own origin but drops the /price-match-scanner/ path the owner asked for.
  - (c) A PIN-locked key store (WebCrypto PBKDF2 + AES-GCM): about 1 deep day.
- **Best Buy API licence scope.** Its licence grants use "in connection with offers to sell or sales of our products". Showing Best Buy prices to win a match elsewhere may fall outside that. Build it behind a setting, and turn it on only after legal review.
- **SearchApi `kroger_product`** scrapes kroger.com, while Kroger's own API bans price comparison. Serper's terms were not read. Both are built and default off until the owner reads the terms.
- **Plan B decoder** (zxing-wasm plus JS glue) needs the owner's OK if G1 fails.

### Owner-only items

All other work is done by the lead and the agents.

1. **API keys.** The lead opens each sign-up page; the owner signs in:
   - SearchApi (100 free searches);
   - Serper (2,500 free, after reading its terms);
   - optionally UPCitemdb DEV ($99 a month) and Keepa (€49 a month);
   - Best Buy, which may need a business email.

   The owner enters browser-direct keys in Settings on the phone. The lead sets relay keys as host secrets.
2. **Relay host.** Pick one from 6.4 and sign in (the lead starts the device-code or browser login), and approve any cost.
3. **Real-device tests.** Gate G2 on the phones listed in 7.2, using `docs/device-test.md` (about 30 minutes). Also tap each "Check live" link once.
4. **Launch decisions:**
   - whether to go public beyond personal use;
   - legal review: FTC 16 CFR 233 wording, SearchApi, Serper, Best Buy and Keepa terms, plain-text retailer names with no logos, quoting policy text, ODbL attribution;
   - (a), (b) or (c) above;
   - how often to refresh the policies.
