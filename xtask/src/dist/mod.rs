//! `cargo xtask dist`: builds the static site (docs/PLAN.md 2.2).
//!
//! 1. Checks that Cargo.lock pins `wasm-bindgen` and `wasm-bindgen-cli-support`
//!    at one version, before the long build.
//! 2. Builds `pms-web` (with any `--features`) and `pms-decoder` for wasm32
//!    in one cargo process.
//! 3. Runs wasm-bindgen, linked as a library, on each (`--target web`, no
//!    TypeScript).
//! 4. Names each asset by its content hash and renders the `web/` templates.
//! 5. Checks the site (relative URLs only, no inline scripts or styles, no
//!    home folder path, no wasm `name` section), writes it, prints raw and
//!    gzip sizes and fails over the wasm budgets.

mod check;
mod lock;
mod site;
mod wasm;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Every step reports its failure as a message for the terminal.
type Result<T> = std::result::Result<T, String>;

/// Where GitHub Pages serves the project site.
const DEFAULT_BASE: &str = "/price-match-scanner/";

const USAGE: &str = "usage: cargo xtask dist [--base PATH] [--out DIR] [--features LIST]
                        [--relay-origin ORIGIN]

  --base PATH      the path the site is served under, used for the manifest id
                   (default /price-match-scanner/); every URL in the site is relative
  --out DIR        where to write the site (default: dist/ in the workspace)
  --features LIST  pms-web features for a test build, such as test-clock, separated
                   by commas or spaces (default: none, as in production)
  --relay-origin ORIGIN
                   the relay's origin for this build only, in place of web/config.toml's
                   relay_origin (for the end-to-end tests' fake relay)";

struct Options {
    base: String,
    out: PathBuf,
    /// Features of pms-web alone; pms-decoder builds with its defaults.
    features: Vec<String>,
    /// Replaces `web/config.toml`'s `relay_origin` for this build.
    relay_origin: Option<String>,
}

/// Runs the command with the arguments after its name.
pub fn run(args: &[String]) -> ExitCode {
    let options = match parse_args(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("xtask dist: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match dist(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask dist: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `Ok(None)` asks for the usage text.
fn parse_args(args: &[String]) -> Result<Option<Options>> {
    let mut base = DEFAULT_BASE.to_owned();
    let mut out = None;
    let mut features = Vec::new();
    let mut relay_origin = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "-h" | "--help" => return Ok(None),
            "--base" | "--out" | "--features" | "--relay-origin" => {
                let value = match inline {
                    Some(value) => value,
                    None => rest
                        .next()
                        .cloned()
                        .ok_or_else(|| format!("{flag} needs a value"))?,
                };
                match flag {
                    "--base" => base = value,
                    "--out" => out = Some(PathBuf::from(value)),
                    "--relay-origin" => relay_origin = Some(value),
                    _ => features.extend(feature_names(&value)?),
                }
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    site::check_base(&base)?;
    let out = out.unwrap_or_else(|| workspace_root().join("dist"));
    Ok(Some(Options {
        base,
        out,
        features,
        relay_origin,
    }))
}

/// The names in a `--features` value, which only names pms-web's own
/// features: `test-clock`, not `pms-decoder/x` or a cargo flag.
fn feature_names(value: &str) -> Result<Vec<String>> {
    let names: Vec<String> = value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    for name in &names {
        let mut chars = name.chars();
        let first = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if !first || !chars.all(|c| c.is_ascii_alphanumeric() || "_-+.".contains(c)) {
            return Err(format!(
                "--features takes pms-web's own feature names, such as test-clock, not {name:?}"
            ));
        }
    }
    Ok(names)
}

fn workspace_root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
}

fn dist(options: &Options) -> Result<()> {
    let root = workspace_root();
    let version = lock::bindgen_version(&read_text(&root.join("Cargo.lock"))?)?;
    let web = root.join("web");
    let mut config = site::Config::load(&web.join("config.toml"))?;
    if let Some(origin) = &options.relay_origin {
        config.set_relay_origin(origin)?;
    }
    let home = home_dir();
    let built = wasm::build(&root, home.as_deref(), &options.features)?;
    println!("xtask dist: wasm-bindgen {version} (the library and the crate match in Cargo.lock)");
    let app = wasm::bindgen(&built.app)?;
    let decoder = wasm::bindgen(&built.decoder)?;
    let site = site::render(&web, &config, &options.base, &app, &decoder)?;
    check::relative_urls(&site.files)?;
    check::no_inline_code(&site.files)?;
    check::no_home_path(&site.files, home.as_deref())?;
    check::no_name_section(&site.files)?;
    write_site(&options.out, &site.files)?;

    let mut sizes = check::sizes(&site.files);
    if !options.features.is_empty() {
        // The budgets are for what a phone downloads. A test build carries
        // fixtures and the fake clock, so it is measured but not held to them.
        for size in &mut sizes {
            size.budget = None;
        }
    }
    let features = if options.features.is_empty() {
        String::new()
    } else {
        format!(", pms-web features {}", options.features.join(","))
    };
    let features = match &options.relay_origin {
        Some(origin) => format!("{features}, relay origin {origin}"),
        None => features,
    };
    println!(
        "xtask dist: wrote {} (base {}, VERSION {}{features})\n",
        options.out.display(),
        options.base,
        site.version
    );
    print!("{}", check::size_table(&sizes));
    check::budgets(&sizes)
}

/// Replaces `out` with the site. Only an empty directory or an earlier build
/// (one with `sw.js` and `.nojekyll`) is ever removed.
fn write_site(out: &Path, files: &[site::File]) -> Result<()> {
    if out.exists() {
        let earlier_build = out.join("sw.js").is_file() && out.join(".nojekyll").is_file();
        let empty = fs::read_dir(out)
            .map_err(|err| format!("{}: {err}", out.display()))?
            .next()
            .is_none();
        if !earlier_build && !empty {
            return Err(format!(
                "refusing to replace {}: it is neither empty nor an earlier build",
                out.display()
            ));
        }
        fs::remove_dir_all(out).map_err(|err| format!("removing {}: {err}", out.display()))?;
    }
    fs::create_dir_all(out).map_err(|err| format!("creating {}: {err}", out.display()))?;
    for file in files {
        let path = out.join(&file.name);
        fs::write(&path, &file.bytes)
            .map_err(|err| format!("writing {}: {err}", path.display()))?;
    }
    Ok(())
}

/// The home folder of whoever builds, which the site must not contain:
/// dependencies' source paths sit under it and end up in panic messages.
fn home_dir() -> Option<String> {
    let home = std::env::var_os("HOME")?.into_string().ok()?;
    let home = home.trim_end_matches('/');
    (home.len() > 1).then(|| home.to_owned())
}

fn read_text(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))
}

/// The SHA-256 of `bytes`, in lowercase hex.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest.iter() {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn defaults() {
        let options = parse_args(&[]).unwrap().unwrap();
        assert_eq!(options.base, "/price-match-scanner/");
        assert_eq!(options.out, workspace_root().join("dist"));
    }

    #[test]
    fn flags_take_separate_or_inline_values() {
        let options = parse_args(&args(&["--base", "/", "--out=site"]))
            .unwrap()
            .unwrap();
        assert_eq!(options.base, "/");
        assert_eq!(options.out, PathBuf::from("site"));
    }

    #[test]
    fn features_name_pms_web_features_only() {
        assert!(parse_args(&[]).unwrap().unwrap().features.is_empty());
        let options = parse_args(&args(&[
            "--features",
            "test-clock",
            "--out",
            "dist-e2e",
            "--features=a,b c",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(options.features, ["test-clock", "a", "b", "c"]);
        assert_eq!(options.out, PathBuf::from("dist-e2e"));
        assert!(
            parse_args(&args(&["--features", ""]))
                .unwrap()
                .unwrap()
                .features
                .is_empty()
        );
        for bad in ["pms-decoder/x", "-x", "--release", "a;b", "é"] {
            let err = parse_args(&args(&["--features", bad])).err().unwrap();
            assert!(err.contains("pms-web's own feature names"), "{bad}: {err}");
        }
        assert!(parse_args(&args(&["--features"])).is_err());
    }

    #[test]
    fn the_relay_origin_flag_is_checked_when_the_site_is_built() {
        assert_eq!(parse_args(&[]).unwrap().unwrap().relay_origin, None);
        let options = parse_args(&args(&["--relay-origin", "https://relay.test.example"]))
            .unwrap()
            .unwrap();
        assert_eq!(
            options.relay_origin.as_deref(),
            Some("https://relay.test.example")
        );
        assert!(parse_args(&args(&["--relay-origin"])).is_err());
    }

    #[test]
    fn bad_arguments_are_refused() {
        assert!(parse_args(&args(&["--out"])).is_err());
        assert!(parse_args(&args(&["--wasm-opt"])).is_err());
        assert!(parse_args(&args(&["--base", "price-match-scanner"])).is_err());
        assert!(parse_args(&args(&["--help"])).unwrap().is_none());
    }

    #[test]
    fn sha256_of_abc() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn write_site_replaces_only_a_build() {
        let dir = std::env::temp_dir().join(format!("xtask-dist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let out = dir.join("site");
        let files = vec![
            site::File::new("sw.js", b"//".to_vec(), false),
            site::File::new(".nojekyll", Vec::new(), false),
        ];
        write_site(&out, &files).unwrap();
        fs::write(out.join("stale.js"), "old").unwrap();
        write_site(&out, &files).unwrap();
        assert!(
            !out.join("stale.js").exists(),
            "an earlier build is replaced whole"
        );

        let other = dir.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("notes.txt"), "keep").unwrap();
        assert!(write_site(&other, &files).is_err());
        assert!(other.join("notes.txt").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
