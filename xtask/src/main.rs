//! `cargo xtask <command>`: the project's build and check tasks.
//!
//! Every command is a stub until its task is written; each task replaces only
//! its own module.

use std::process::ExitCode;

mod dist;
mod lock_age;
mod policies;
mod third_party;

/// Each command and what it will do.
const COMMANDS: [(&str, &str); 6] = [
    ("dist", "build the site into dist/"),
    ("policies", "extract, compile and check the policy table"),
    ("lock-age", "check Cargo.lock against the two-week rule"),
    ("third-party", "check THIRD_PARTY.md against Cargo.toml"),
    ("icons", "draw the app icons"),
    ("serve", "serve dist/ at /price-match-scanner/ on 127.0.0.1"),
];

fn usage() -> String {
    let mut text = String::from("usage: cargo xtask <command>\n\ncommands:\n");
    for (name, what) in COMMANDS {
        text.push_str(&format!("  {name:<12} {what}\n"));
    }
    text
}

/// Each command lives in its own module with `pub fn run(args: &[String]) -> ExitCode`,
/// so the tasks that write them never need to edit this file.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprint!("{}", usage());
        return ExitCode::from(2);
    };
    match command.as_str() {
        "dist" => dist::run(rest),
        "policies" => policies::run(rest),
        "lock-age" => lock_age::run(rest),
        "third-party" => third_party::run(rest),
        name @ ("icons" | "serve") => {
            eprintln!("xtask {name}: not yet implemented");
            ExitCode::from(2)
        }
        other => {
            eprintln!("xtask: unknown command {other:?}\n\n{}", usage());
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn usage_lists_every_command() {
        let text = super::usage();
        for (name, _) in super::COMMANDS {
            assert!(text.contains(name), "{name} missing from usage");
        }
    }
}
