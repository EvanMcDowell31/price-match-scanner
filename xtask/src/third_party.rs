//! `cargo xtask third-party`: see docs/PLAN.md section A8. A stub until that task lands.

use std::process::ExitCode;

/// Runs the command with the arguments after its name.
pub fn run(_args: &[String]) -> ExitCode {
    eprintln!("xtask third-party: not yet implemented");
    ExitCode::from(2)
}
