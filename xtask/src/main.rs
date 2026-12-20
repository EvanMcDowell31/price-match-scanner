//! `cargo xtask <command>`: the project's build and check tasks.
//!
//! Every command is a stub until its task is written.

use std::process::ExitCode;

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

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    match command.as_deref() {
        Some(name) if COMMANDS.iter().any(|(known, _)| *known == name) => {
            eprintln!("xtask {name}: not yet implemented");
        }
        Some(other) => eprintln!("xtask: unknown command {other:?}\n\n{}", usage()),
        None => eprint!("{}", usage()),
    }
    ExitCode::from(2)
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
