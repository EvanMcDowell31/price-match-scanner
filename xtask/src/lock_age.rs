//! `cargo xtask lock-age`: see docs/PLAN.md 2.2, "Pinned tools" (task T05). A stub until that task lands.

use std::process::ExitCode;

/// Runs the command with the arguments after its name.
pub fn run(_args: &[String]) -> ExitCode {
    eprintln!("xtask lock-age: not yet implemented");
    ExitCode::from(2)
}
