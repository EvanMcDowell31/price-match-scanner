//! `cargo xtask third-party [--check]`: THIRD_PARTY.md against the direct dependencies (docs/PLAN.md A8).
//!
//! The direct dependencies are the crates every workspace member lists under `[dependencies]`,
//! `[dev-dependencies]` and `[build-dependencies]` (also under `[target.*]`), each at the
//! version pinned in the root `[workspace.dependencies]`. Workspace crates (path
//! dependencies) are not third-party and are skipped.
//!
//! `--check` fails when a direct crate has no row in the "Rust crates" table of THIRD_PARTY.md,
//! when a row's version differs from the pin, or when a row names a crate nothing uses.
//! Without `--check` it prints the missing rows, ready to paste, with licences read from
//! `cargo metadata`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const DEP_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
const SECTION: &str = "## Rust crates";

/// The pinned version of every direct third-party crate, by crate name.
type Deps = BTreeMap<String, String>;

/// A pin in `[workspace.dependencies]`: a version, or a path to a workspace crate.
enum Pin {
    Version(String),
    Path,
}

/// `=1.2.3` and `^1.2.3` are both `1.2.3`.
fn bare_version(req: &str) -> String {
    req.trim()
        .trim_start_matches(['=', '^', '~', ' '])
        .to_string()
}

fn workspace_pins(root: &toml::Table) -> Result<BTreeMap<String, Pin>, String> {
    let table = root
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.as_table())
        .ok_or("the root Cargo.toml has no [workspace.dependencies]")?;
    let mut pins = BTreeMap::new();
    for (name, spec) in table {
        let version = match spec {
            toml::Value::String(v) => Some(v.as_str()),
            toml::Value::Table(t) if t.contains_key("path") => None,
            toml::Value::Table(t) => Some(
                t.get("version")
                    .and_then(|v| v.as_str())
                    .ok_or(format!("workspace pin {name} has no version"))?,
            ),
            _ => return Err(format!("workspace pin {name} is not a string or a table")),
        };
        let pin = version.map_or(Pin::Path, |v| Pin::Version(bare_version(v)));
        pins.insert(name.clone(), pin);
    }
    Ok(pins)
}

/// The dependency tables of one manifest: the top-level ones and those under `[target.*]`.
fn dependency_tables(manifest: &toml::Table) -> Vec<&toml::Table> {
    let mut tables = Vec::new();
    for key in DEP_TABLES {
        if let Some(t) = manifest.get(key).and_then(|v| v.as_table()) {
            tables.push(t);
        }
    }
    if let Some(targets) = manifest.get("target").and_then(|v| v.as_table()) {
        for target in targets.values() {
            for key in DEP_TABLES {
                if let Some(t) = target.get(key).and_then(|v| v.as_table()) {
                    tables.push(t);
                }
            }
        }
    }
    tables
}

/// Lists the direct third-party crates and their pinned versions, from the root manifest text
/// and the text of each member manifest.
fn direct_deps(root: &str, members: &[String]) -> Result<Deps, String> {
    let root: toml::Table = root.parse().map_err(|e| format!("root Cargo.toml: {e}"))?;
    let pins = workspace_pins(&root)?;
    let mut deps = Deps::new();
    for text in members {
        let manifest: toml::Table = text
            .parse()
            .map_err(|e| format!("a member Cargo.toml: {e}"))?;
        for table in dependency_tables(&manifest) {
            for (key, spec) in table {
                let spec_table = spec.as_table();
                if spec_table.is_some_and(|t| t.contains_key("path")) {
                    continue;
                }
                let name = spec_table
                    .and_then(|t| t.get("package"))
                    .and_then(|p| p.as_str())
                    .unwrap_or(key);
                let is_workspace = spec_table
                    .and_then(|t| t.get("workspace"))
                    .and_then(|w| w.as_bool())
                    .unwrap_or(false);
                let version = if is_workspace {
                    match pins.get(key) {
                        Some(Pin::Version(v)) => v.clone(),
                        Some(Pin::Path) => continue,
                        None => {
                            return Err(format!("{key} is `workspace = true` but not pinned"));
                        }
                    }
                } else {
                    match spec {
                        toml::Value::String(v) => bare_version(v),
                        toml::Value::Table(t) => match t.get("version").and_then(|v| v.as_str()) {
                            Some(v) => bare_version(v),
                            None => continue,
                        },
                        _ => continue,
                    }
                };
                deps.entry(name.to_string()).or_insert(version);
            }
        }
    }
    Ok(deps)
}

/// A row of the "Rust crates" table that matters to the check.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    name: String,
    version: String,
}

fn cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}

/// The `Name` and `Version` columns of the table under `## Rust crates`.
fn parse_rows(markdown: &str) -> Result<Vec<Row>, String> {
    let mut lines = markdown.lines().skip_while(|l| l.trim() != SECTION);
    if lines.next().is_none() {
        return Err(format!("no {SECTION:?} section in THIRD_PARTY.md"));
    }
    let table: Vec<&str> = lines
        .take_while(|l| !l.starts_with("## "))
        .filter(|l| l.trim_start().starts_with('|'))
        .collect();
    let (header, body) = table
        .split_first()
        .ok_or("the Rust crates table is missing")?;
    let header = cells(header);
    let column = |title: &str| {
        header
            .iter()
            .position(|c| c.eq_ignore_ascii_case(title))
            .ok_or(format!("the Rust crates table has no {title:?} column"))
    };
    let (name_at, version_at) = (column("name")?, column("version")?);
    let mut rows = Vec::new();
    for line in body {
        let row = cells(line);
        if row
            .iter()
            .all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        {
            continue;
        }
        let (Some(name), Some(version)) = (row.get(name_at), row.get(version_at)) else {
            return Err(format!("short row in the Rust crates table: {line}"));
        };
        rows.push(Row {
            name: name.trim_matches('`').to_string(),
            version: version.trim_matches('`').to_string(),
        });
    }
    Ok(rows)
}

/// What the check reports: missing rows, stale versions, rows nothing uses.
#[derive(Debug, Default, PartialEq, Eq)]
struct Problems {
    missing: Vec<String>,
    stale: Vec<String>,
    unused: Vec<String>,
}

impl Problems {
    fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.stale.is_empty() && self.unused.is_empty()
    }
}

fn compare(deps: &Deps, rows: &[Row]) -> Problems {
    let mut problems = Problems::default();
    for (name, version) in deps {
        match rows.iter().find(|r| &r.name == name) {
            None => problems.missing.push(name.clone()),
            Some(row) if &row.version != version => problems.stale.push(format!(
                "{name}: the row says {}, the pin is {version}",
                row.version
            )),
            Some(_) => {}
        }
    }
    for row in rows {
        if !deps.contains_key(&row.name) {
            problems.unused.push(row.name.clone());
        }
    }
    problems
}

/// A ready-to-paste row for a crate with no row yet.
fn row_text(name: &str, version: &str, licence: &str) -> String {
    format!(
        "| {name} | https://crates.io/crates/{name} | {licence} | {version} | (say what it is used for) |"
    )
}

/// The `license` of each `(name, version)` in `cargo metadata --format-version 1` output.
fn licences(metadata: &str) -> Result<BTreeMap<(String, String), String>, String> {
    let value: serde_json::Value =
        serde_json::from_str(metadata).map_err(|e| format!("cargo metadata output: {e}"))?;
    let packages = value
        .get("packages")
        .and_then(|p| p.as_array())
        .ok_or("cargo metadata output has no packages")?;
    let mut out = BTreeMap::new();
    for pkg in packages {
        let field = |key: &str| pkg.get(key).and_then(|v| v.as_str());
        if let (Some(name), Some(version)) = (field("name"), field("version")) {
            // `1.2.3+spec-1.1.0` is pinned as `1.2.3`.
            let version = version.split('+').next().unwrap_or(version);
            out.insert(
                (name.to_string(), version.to_string()),
                field("license").unwrap_or("(none declared)").to_string(),
            );
        }
    }
    Ok(out)
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// The text of every member manifest named by `workspace.members` in the root manifest.
fn member_manifests(root: &Path, root_text: &str) -> Result<Vec<String>, String> {
    let table: toml::Table = root_text
        .parse()
        .map_err(|e| format!("root Cargo.toml: {e}"))?;
    let members = table
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(|m| m.as_array())
        .ok_or("the root Cargo.toml has no workspace.members")?;
    let mut texts = Vec::new();
    for member in members {
        let dir = member
            .as_str()
            .ok_or("a workspace member is not a string")?;
        let path = root.join(dir).join("Cargo.toml");
        texts.push(
            std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?,
        );
    }
    Ok(texts)
}

fn cargo_metadata(root: &Path) -> Result<String, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked", "--offline"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("cargo metadata output: {e}"))
}

/// Runs the command with the arguments after its name.
pub fn run(args: &[String]) -> ExitCode {
    match run_inner(args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("xtask third-party: {message}");
            ExitCode::from(2)
        }
    }
}

fn run_inner(args: &[String]) -> Result<ExitCode, String> {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => return Err("usage: cargo xtask third-party [--check]".to_string()),
    };
    let root = repo_root();
    let root_text = std::fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("cannot read Cargo.toml: {e}"))?;
    let deps = direct_deps(&root_text, &member_manifests(&root, &root_text)?)?;
    let markdown = std::fs::read_to_string(root.join("THIRD_PARTY.md"))
        .map_err(|e| format!("cannot read THIRD_PARTY.md: {e}"))?;
    let problems = compare(&deps, &parse_rows(&markdown)?);

    if check {
        for name in &problems.missing {
            println!("missing row: {name} {}", deps[name]);
        }
        for line in &problems.stale {
            println!("stale version: {line}");
        }
        for name in &problems.unused {
            println!("row for a crate no longer used: {name}");
        }
        if problems.is_empty() {
            println!("THIRD_PARTY.md lists all {} direct crates", deps.len());
            return Ok(ExitCode::SUCCESS);
        }
        return Ok(ExitCode::from(1));
    }

    for line in &problems.stale {
        eprintln!("stale version: {line}");
    }
    for name in &problems.unused {
        eprintln!("row for a crate no longer used: {name}");
    }
    if problems.missing.is_empty() {
        println!("no missing rows");
        return Ok(ExitCode::SUCCESS);
    }
    let known = licences(&cargo_metadata(&root)?)?;
    for name in &problems.missing {
        let version = &deps[name];
        let licence = known
            .get(&(name.clone(), version.clone()))
            .ok_or(format!("{name} {version} is not in cargo metadata"))?;
        println!("{}", row_text(name, version, licence));
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"
[workspace]
members = ["crates/a", "crates/b"]

[workspace.dependencies]
a = { path = "crates/a" }
serde = { version = "=1.0.228", features = ["derive"] }
toml = "=1.2.3"
proptest = { version = "=1.12.0", default-features = false }
wasm-bindgen = "=0.2.130"
"#;

    const MEMBER_A: &str = r#"
[package]
name = "a"

[dependencies]
serde.workspace = true
toml = { workspace = true, optional = true }

[dev-dependencies]
proptest.workspace = true
"#;

    const MEMBER_B: &str = r#"
[package]
name = "b"

[dependencies]
a.workspace = true
serde = { workspace = true, features = ["rc"] }

[target.'cfg(target_arch = "wasm32")'.dependencies]
wasm-bindgen.workspace = true

[build-dependencies]
local = { path = "../local" }
"#;

    fn deps() -> Deps {
        direct_deps(ROOT, &[MEMBER_A.to_string(), MEMBER_B.to_string()]).expect("deps parse")
    }

    fn table(rows: &[(&str, &str)]) -> String {
        let mut text = String::from(
            "# Third-party\n\n## Rust crates\n\nIntro line.\n\n| Name | URL | Licence | Version | Use |\n| --- | --- | --- | --- | --- |\n",
        );
        for (name, version) in rows {
            text.push_str(&format!(
                "| {name} | https://crates.io/crates/{name} | MIT | {version} | x |\n"
            ));
        }
        text.push_str("\n## Data sources\n\n| Name | Version |\n| --- | --- |\n| zzz | 9 |\n");
        text
    }

    #[test]
    fn direct_deps_cover_normal_dev_and_target_tables_at_the_pin() {
        let d = deps();
        let listed: Vec<(&str, &str)> = d.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(
            listed,
            [
                ("proptest", "1.12.0"),
                ("serde", "1.0.228"),
                ("toml", "1.2.3"),
                ("wasm-bindgen", "0.2.130"),
            ]
        );
        // Workspace crates and path dependencies are not third-party.
        assert!(!d.contains_key("a"));
        assert!(!d.contains_key("local"));
    }

    #[test]
    fn a_workspace_dependency_without_a_pin_is_an_error() {
        let member = "[dependencies]\nmissing.workspace = true\n";
        assert!(direct_deps(ROOT, &[member.to_string()]).is_err());
    }

    #[test]
    fn complete_table_passes() {
        let md = table(&[
            ("proptest", "1.12.0"),
            ("serde", "1.0.228"),
            ("toml", "1.2.3"),
            ("wasm-bindgen", "0.2.130"),
        ]);
        let problems = compare(&deps(), &parse_rows(&md).expect("rows parse"));
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn missing_row_fails() {
        let md = table(&[
            ("proptest", "1.12.0"),
            ("serde", "1.0.228"),
            ("toml", "1.2.3"),
        ]);
        let problems = compare(&deps(), &parse_rows(&md).expect("rows parse"));
        assert_eq!(problems.missing, ["wasm-bindgen"]);
        assert!(problems.stale.is_empty() && problems.unused.is_empty());
    }

    #[test]
    fn stale_version_fails() {
        let md = table(&[
            ("proptest", "1.12.0"),
            ("serde", "1.0.200"),
            ("toml", "1.2.3"),
            ("wasm-bindgen", "0.2.130"),
        ]);
        let problems = compare(&deps(), &parse_rows(&md).expect("rows parse"));
        assert_eq!(
            problems.stale,
            ["serde: the row says 1.0.200, the pin is 1.0.228"]
        );
        assert!(problems.missing.is_empty() && problems.unused.is_empty());
    }

    #[test]
    fn row_for_an_unused_crate_fails() {
        let md = table(&[
            ("proptest", "1.12.0"),
            ("serde", "1.0.228"),
            ("toml", "1.2.3"),
            ("wasm-bindgen", "0.2.130"),
            ("gone", "0.1.0"),
        ]);
        let problems = compare(&deps(), &parse_rows(&md).expect("rows parse"));
        assert_eq!(problems.unused, ["gone"]);
        assert!(problems.missing.is_empty() && problems.stale.is_empty());
    }

    #[test]
    fn rows_after_the_rust_crates_section_are_ignored() {
        let md = table(&[("serde", "1.0.228")]);
        let rows = parse_rows(&md).expect("rows parse");
        assert_eq!(rows.len(), 1);
        assert!(parse_rows("# nothing here").is_err());
    }

    #[test]
    fn row_text_is_ready_to_paste() {
        assert_eq!(
            row_text("toml", "1.2.3", "MIT OR Apache-2.0"),
            "| toml | https://crates.io/crates/toml | MIT OR Apache-2.0 | 1.2.3 | (say what it is used for) |"
        );
    }

    #[test]
    fn licences_come_from_cargo_metadata() {
        let metadata = r#"{"packages":[
            {"name":"toml","version":"1.2.3+spec-1.1.0","license":"MIT OR Apache-2.0"},
            {"name":"odd","version":"0.1.0","license":null}]}"#;
        let known = licences(metadata).expect("metadata parses");
        assert_eq!(
            known[&("toml".to_string(), "1.2.3".to_string())],
            "MIT OR Apache-2.0"
        );
        assert_eq!(
            known[&("odd".to_string(), "0.1.0".to_string())],
            "(none declared)"
        );
    }
}
