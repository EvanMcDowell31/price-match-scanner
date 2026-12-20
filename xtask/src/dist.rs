//! `cargo xtask dist`: see docs/PLAN.md 2.2 (task T03). A stub until that task lands.

use std::process::ExitCode;

/// Runs the command with the arguments after its name.
pub fn run(_args: &[String]) -> ExitCode {
    eprintln!("xtask dist: not yet implemented");
    ExitCode::from(2)
}
