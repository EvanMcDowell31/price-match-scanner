//! Core types every other crate shares: GTINs, money (`Cents`), model numbers,
//! and the `Product` and `Offer` types.
//!
//! Compiles for native and wasm targets and does no I/O.

#[cfg(test)]
mod tests {
    #[test]
    fn builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "pms-core");
    }
}
