//! Price-match policies: the compiled policy table, the engine that gives each
//! offer a verdict, purchase windows, `.ics` reminders and check-live links.
//!
//! The `import` feature adds the importer (raw research schema, overlays,
//! validation, compiler). It is native only, for `cargo xtask policies`.

pub mod ics;

#[cfg(all(feature = "import", target_arch = "wasm32"))]
compile_error!("pms-policy's `import` feature is native only: the wasm build must not pull toml");

#[cfg(test)]
mod tests {
    #[test]
    fn builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "pms-policy");
    }
}
