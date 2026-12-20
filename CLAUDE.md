# Price Match Scanner: notes for agents

A phone-first PWA that scans a barcode and shows which competitor prices a store's price-match policy covers. Rust throughout: Leptos (client-side rendering) in wasm, rxing in a Web Worker, a small axum relay. The plan is `docs/PLAN.md`; its section A overrides the body.

## Rules

- **Rust only.** The non-Rust seam is fixed (plan 1.2): `web/sw.js`, `web/boot.js`, `web/decoder-worker.js`, `index.html`, `styles.css`, `manifest.webmanifest`, the glue wasm-bindgen generates, the CI workflows and the relay's Dockerfile. Test only: a vendored `axe.min.js`, pinned by SHA-256 in THIRD_PARTY.md. Nothing else.
- **Never fetch a retailer's web page,** from the app, the tests or the tools. Check-live links open in the user's own browser; nothing here loads them.
- **Never log or display a key or token.** Keys show masked (last 4 characters); the relay stores token hashes only.
- **No `unwrap` or `expect` on request paths.** Clippy warns on both outside tests, and the gates deny warnings.
- **Money is `Cents(i64)`,** parsed from text, never through a float.
- **Environment variables** are read only in `pms-relay`'s config module, once at startup; `clippy.toml` bans `std::env::var` elsewhere. Tools and tests that need one (`PMS_CHROME`) use `std::env::var_os`.
- **No personal data in the repo:** no names, emails, local user names or absolute home paths (write `~/…`).
- **Dependencies are fixed.** Every crate's dependencies are already declared in the root `Cargo.toml`, pinned with `=`, and `Cargo.lock` passes the two-week check. Don't edit either; ask the lead. The one exception: you may add `web-sys` or `js-sys` features to your own crate.
  - The two-week rule: every release, transitive ones included, published at least 14 days before the lock is made. Check each `[[package]]` against `https://crates.io/api/v1/crates/<name>/versions?per_page=100&sort=date` (generic User-Agent) until `cargo xtask lock-age` exists, and roll a young one back with `cargo update -p NAME@VER --precise OLDER`.
  - Exceptions to the rule: none.
- **rxing features:** keep `image` off (it pins image `=0.25.8`, which clashes with the workspace's 0.25.10), and never add `no_character_set_support`: its stubs call `unimplemented!()`, and when features unify it overrides `encoding_rs` and breaks QR decoding. LTO drops encoding_rs from the 1D decoder.
- **Our wasm crates** (`pms-core`, `pms-policy` without `import`, `pms-sources`, `pms-decoder`, `pms-web`) never use toml, reqwest or a tokio runtime. idb brings tokio's `sync` only.
- **No `web_sys_unstable_apis`.** Browser APIs that web-sys 0.3.107 lacks or gates behind that cfg (`requestVideoFrameCallback`, `MediaStreamTrack.getCapabilities`, wake lock, `BarcodeDetector`) get a hand-written `#[wasm_bindgen] extern` block.
- **One worktree per agent,** on its own crate or files, committing on its own branch; the lead merges.

## Builds

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=~/.cache/pms-target-<agent>   # the lead's main checkout: pms-target-main
```

Each worktree builds in its own target dir. Worktrees of one workspace that share one overwrite each other's builds of the workspace crates, and cargo can then take a stale build as fresh. Run one cargo process at a time, as `CARGO_BUILD_JOBS=4 nice -n 10 cargo …`. While iterating, test one module (`cargo test -p pms-core gtin::`); run the gates before each commit.

## Gates

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown -p pms-web -p pms-decoder -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --target wasm32-unknown-unknown -p pms-web -p pms-decoder
```

## Map

| Path | What |
| --- | --- |
| `crates/pms-core` | GTINs, `Cents`, model numbers, `Product` and `Offer`; native and wasm, no I/O |
| `crates/pms-policy` | Compiled policies, the engine, purchase windows, `.ics`, check-live links; feature `import` is the importer (native only) |
| `crates/pms-sources` | Request builders and parsers per source, merchant-to-retailer resolution, `SourceError`; no HTTP client |
| `crates/pms-decoder` | rxing wrapper: rlib for the bench, cdylib for the worker |
| `crates/pms-web` | The Leptos app (cdylib); feature `test-clock` honours `?today=` |
| `crates/pms-relay` | axum relay for Keepa, Best Buy and the UPCitemdb trial (lib and bin) |
| `crates/pms-testkit` | Test only: EAN/UPC encoder, image degradations, Y4M writer, fixture loader |
| `crates/pms-bench` | Decoder gate G1 (bin) |
| `crates/pms-e2e` | Headless Chromium tests and the static server for `dist/` |
| `xtask/` | `cargo xtask dist`, `policies`, `lock-age`, `third-party`, `icons`, `serve` |
| `docs/PLAN.md` | The plan |
