//! `cargo run -p pms-bench --release -- gate`: the decoder gate G1.
//!
//! Options: `--seed N` (default 2026), `--date YYYY-MM-DD` (default today,
//! UTC) and `--out DIR` (default the repo's `bench/`), and `--native-only`
//! to skip the headless-Chromium part. Exit status 0 when the gate passes,
//! 1 when it fails or is incomplete, 2 on a usage or run error.

use std::path::PathBuf;
use std::process::ExitCode;

use pms_bench::report::Wasm;

const USAGE: &str =
    "usage: pms-bench gate [--seed N] [--date YYYY-MM-DD] [--out DIR] [--native-only]";

struct Args {
    seed: u64,
    date: String,
    out: PathBuf,
    native_only: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let Some((cmd, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    if cmd != "gate" {
        return Err(format!("unknown command {cmd:?}\n{USAGE}"));
    }
    let mut a = Args {
        seed: pms_bench::DEFAULT_SEED,
        date: today(),
        out: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench")),
        native_only: false,
    };
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--seed" => a.seed = value()?.parse().map_err(|e| format!("--seed: {e}"))?,
            "--date" => {
                let d = value()?;
                d.parse::<jiff::civil::Date>()
                    .map_err(|e| format!("--date: {e}"))?;
                a.date = d.clone();
            }
            "--out" => a.out = PathBuf::from(value()?),
            "--native-only" => a.native_only = true,
            other => return Err(format!("unknown option {other:?}\n{USAGE}")),
        }
    }
    Ok(a)
}

fn today() -> String {
    jiff::tz::Offset::UTC
        .to_datetime(jiff::Timestamp::now())
        .date()
        .to_string()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = match parse(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("pms-bench: {e}");
            return ExitCode::from(2);
        }
    };
    let native = match pms_bench::run_native(a.seed) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("pms-bench: {e}");
            return ExitCode::from(2);
        }
    };
    let wasm = if a.native_only {
        Wasm::NotRun {
            reason: "run with --native-only".into(),
        }
    } else {
        Wasm::NotRun {
            reason: "the headless-Chromium run needs the dist build and the e2e harness".into(),
        }
    };
    let report = pms_bench::report(a.seed, &a.date, &native, wasm);
    match pms_bench::write_report(&a.out, &report) {
        Ok(paths) => {
            for p in paths {
                eprintln!("pms-bench: wrote {}", p.display());
            }
        }
        Err(e) => {
            eprintln!("pms-bench: {e}");
            return ExitCode::from(2);
        }
    }
    for c in &report.checks {
        let mark = match c.pass {
            Some(true) => "pass",
            Some(false) => "FAIL",
            None => "----",
        };
        println!(
            "{mark}  {}: {} (threshold {})",
            c.name, c.value, c.threshold
        );
    }
    println!("G1 verdict: {}", report.verdict);
    if report.verdict == "pass" {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
