//! `pms-relay`: serves the relay, or mints a device token.
//!
//! ```text
//! pms-relay                              serve (settings from the environment)
//! pms-relay mint-token --label <label>   print a new device token and its hash line
//! pms-relay --version
//! ```

use std::process::ExitCode;

use pms_relay::{Config, VERSION, auth, log_filter};

const USAGE: &str = "usage: pms-relay [serve | mint-token --label <label> | --version]";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["serve"] => serve().await,
        ["mint-token", "--label", label] => mint(label),
        ["--version" | "-V"] => {
            println!("pms-relay {VERSION}");
            ExitCode::SUCCESS
        }
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn mint(label: &str) -> ExitCode {
    match auth::mint(label) {
        Ok(minted) => {
            print!("{}", minted.instructions());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("pms-relay: {e}");
            ExitCode::from(2)
        }
    }
}

async fn serve() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(e) => {
            eprintln!("pms-relay: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (filter, bad_filter) = match log_filter(&config.log_filter) {
        Some(f) => (f, false),
        None => (log_filter("info").unwrap_or_default(), true),
    };
    if let Err(e) = tracing_subscriber::fmt().with_env_filter(filter).try_init() {
        eprintln!("pms-relay: could not start logging: {e}");
        return ExitCode::FAILURE;
    }
    if bad_filter {
        tracing::warn!("RUST_LOG does not parse; logging at info");
    }
    match pms_relay::run(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}
