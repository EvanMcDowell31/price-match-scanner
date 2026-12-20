//! The relay: an axum service that calls the APIs a browser can't (Keepa,
//! Best Buy, the UPCitemdb trial) for devices that hold a token.

pub mod config;

/// The relay's version, printed by the binary.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_the_crate_version() {
        assert_eq!(super::VERSION, env!("CARGO_PKG_VERSION"));
    }
}
