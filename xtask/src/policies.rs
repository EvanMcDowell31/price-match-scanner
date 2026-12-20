//! `cargo xtask policies`: see docs/PLAN.md 3 (task T13). A stub until that task lands.

use std::process::ExitCode;

/// Runs the command with the arguments after its name.
pub fn run(_args: &[String]) -> ExitCode {
    eprintln!("xtask policies: not yet implemented");
    ExitCode::from(2)
}
