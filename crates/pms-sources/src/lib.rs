//! Data sources: a request builder and a response parser for each API, and
//! the resolver from merchant names to retailer ids.
//!
//! No HTTP client lives here; the app's fetch transport and the relay send the
//! requests.

#[cfg(test)]
mod tests {
    #[test]
    fn builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "pms-sources");
    }
}
