//! The relay's configuration, read from the environment once at startup into a
//! typed struct.
//!
//! This is the one module allowed to read environment variables: `clippy.toml`
//! bans `std::env::var` everywhere else.
#![allow(clippy::disallowed_methods)]
