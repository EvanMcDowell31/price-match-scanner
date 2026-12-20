//! `cargo xtask policies`: the policy table (docs/PLAN.md 3, task T13).
//!
//! - `extract <md> <name>` copies the last JSON code block of one file of the
//!   research notes, byte for byte, to `data/research/<name>.json`, and records
//!   the source's file name, both SHA-256s and the date in
//!   `data/research/PROVENANCE.md`.
//! - `build` compiles `data/research/`, `data/retailers.toml` and
//!   `data/overlay/` into `data/policies.compiled.json`.
//! - `--check` builds the table in memory and byte-compares it with the
//!   committed file.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;
use pms_policy::Table;
use pms_policy::compile::{self, Sources};
use sha2::{Digest, Sha256};

const USAGE: &str = "usage: cargo xtask policies <command>

commands:
  extract <md> <name>  copy the last ```json block of <md> to data/research/<name>.json
                       and record it in data/research/PROVENANCE.md
  build                compile data/policies.compiled.json
  --check              rebuild the table in memory and compare it with the committed file
";

/// The compiled table, from the repo root.
const COMPILED: &str = "data/policies.compiled.json";
/// The extracted research, from the repo root.
const RESEARCH: &str = "data/research";
const PROVENANCE: &str = "PROVENANCE.md";

/// Runs the command with the arguments after its name.
pub fn run(args: &[String]) -> ExitCode {
    let root = repo_root();
    let today = Offset::UTC.to_datetime(Timestamp::now()).date();
    let result = match args {
        [command, md, name] if command == "extract" => extract(&root, Path::new(md), name, today),
        [command] if command == "build" => build(&root, today),
        [command] if command == "--check" => check(&root, today),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("xtask policies: {message}");
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn extract(root: &Path, md: &Path, name: &str, today: Date) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!(
            "name {name:?} must be lower-case letters and digits joined by single underscores"
        ));
    }
    let shown = md.display();
    let bytes = std::fs::read(md).map_err(|e| format!("can't read {shown}: {e}"))?;
    let source = std::str::from_utf8(&bytes).map_err(|e| format!("{shown} is not UTF-8: {e}"))?;
    let json = last_json_block(source).ok_or_else(|| format!("{shown} has no ```json block"))?;
    let rows = pms_policy::raw::parse(json)
        .map_err(|e| format!("the last ```json block of {shown} is not research rows: {e}"))?;
    let source_name = md
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| format!("{shown} names no file"))?;

    let dir = root.join(RESEARCH);
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {RESEARCH}: {e}"))?;
    let file = format!("{name}.json");
    std::fs::write(dir.join(&file), json).map_err(|e| format!("can't write {file}: {e}"))?;

    let ledger = dir.join(PROVENANCE);
    let existing = match std::fs::read_to_string(&ledger) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("can't read {RESEARCH}/{PROVENANCE}: {e}")),
    };
    let entry = Provenance {
        file: file.clone(),
        source: source_name,
        source_sha256: sha256_hex(&bytes),
        file_sha256: sha256_hex(json.as_bytes()),
        date: today.to_string(),
    };
    std::fs::write(&ledger, provenance(&existing, entry))
        .map_err(|e| format!("can't write {RESEARCH}/{PROVENANCE}: {e}"))?;
    Ok(format!(
        "wrote {RESEARCH}/{file} ({} rows) and its row in {RESEARCH}/{PROVENANCE}",
        rows.len()
    ))
}

fn build(root: &Path, today: Date) -> Result<String, String> {
    let (table, text) = fresh(root, today)?;
    std::fs::write(root.join(COMPILED), text)
        .map_err(|e| format!("can't write {COMPILED}: {e}"))?;
    Ok(format!(
        "wrote {COMPILED}: {} policies, {} retailers",
        table.policies().len(),
        table.retailers().len()
    ))
}

fn check(root: &Path, today: Date) -> Result<String, String> {
    let (_, built) = fresh(root, today)?;
    let committed = std::fs::read_to_string(root.join(COMPILED))
        .map_err(|e| format!("can't read {COMPILED}: {e}"))?;
    if committed == built {
        Ok(format!("{COMPILED} is up to date"))
    } else {
        Err(diff_summary(&committed, &built))
    }
}

/// The table built from the inputs under `root`, and its bytes.
fn fresh(root: &Path, today: Date) -> Result<(Table, String), String> {
    let sources = Sources::read(&root.join("data")).map_err(|e| e.to_string())?;
    let table =
        compile::compile(&sources, today).map_err(|f| f.to_string().trim_end().to_owned())?;
    let text = compile::to_json(&table).map_err(|e| format!("can't write the table: {e}"))?;
    Ok((table, text))
}

/// `general_electronics`: lower-case letters and digits joined by single
/// underscores.
fn valid_name(name: &str) -> bool {
    name.split('_').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

/// The text inside the last fenced code block whose info string is `json`,
/// exactly as written (its final newline included). A block opens with a line
/// starting with three backticks and closes with a line of only three.
fn last_json_block(text: &str) -> Option<&str> {
    let mut open: Option<(bool, usize)> = None;
    let mut last = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        let next = offset + line.len();
        match open {
            None => {
                if let Some(info) = bare.strip_prefix("```") {
                    open = Some((info.trim() == "json", next));
                }
            }
            Some((json, start)) => {
                if bare.trim_end() == "```" {
                    if json {
                        last = Some(start..offset);
                    }
                    open = None;
                }
            }
        }
        offset = next;
    }
    last.and_then(|range| text.get(range))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One row of `PROVENANCE.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Provenance {
    file: String,
    source: String,
    source_sha256: String,
    file_sha256: String,
    date: String,
}

const LEDGER_HEAD: &str = "# Research data provenance

Each JSON file here is the last JSON code block of one file of the research
notes, copied byte for byte by `cargo xtask policies extract <md> <name>`.
That command writes this table too: re-run it to refresh a file, and never
edit either by hand. A row keeps its date while the bytes stay the same.

| File | Source | Source SHA-256 | File SHA-256 | Extracted (UTC) |
| --- | --- | --- | --- | --- |
";

/// `PROVENANCE.md` with `entry` added, or replacing the row for its file;
/// rows sorted by file. An unchanged extraction keeps its old date.
fn provenance(existing: &str, mut entry: Provenance) -> String {
    let mut rows: Vec<Provenance> = existing.lines().filter_map(parse_row).collect();
    if let Some(old) = rows.iter().find(|r| r.file == entry.file)
        && old.source == entry.source
        && old.source_sha256 == entry.source_sha256
        && old.file_sha256 == entry.file_sha256
    {
        entry.date = old.date.clone();
    }
    rows.retain(|r| r.file != entry.file);
    rows.push(entry);
    rows.sort_by(|a, b| a.file.cmp(&b.file));
    let mut text = String::from(LEDGER_HEAD);
    for r in rows {
        text.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            r.file, r.source, r.source_sha256, r.file_sha256, r.date
        ));
    }
    text
}

fn parse_row(line: &str) -> Option<Provenance> {
    let cells: Vec<&str> = line
        .strip_prefix('|')?
        .strip_suffix('|')?
        .split('|')
        .map(str::trim)
        .collect();
    let [file, source, source_sha256, file_sha256, date] = cells.as_slice() else {
        return None;
    };
    file.ends_with(".json").then(|| Provenance {
        file: (*file).to_owned(),
        source: (*source).to_owned(),
        source_sha256: (*source_sha256).to_owned(),
        file_sha256: (*file_sha256).to_owned(),
        date: (*date).to_owned(),
    })
}

/// How the committed table differs from a fresh build, in a few lines.
fn diff_summary(committed: &str, built: &str) -> String {
    let old: Vec<&str> = committed.lines().collect();
    let new: Vec<&str> = built.lines().collect();
    let len = old.len().max(new.len());
    let differs = |i: &usize| old.get(*i) != new.get(*i);
    let count = (0..len).filter(differs).count();
    let fix = "run `cargo xtask policies build` and commit the result";
    let Some(first) = (0..len).find(differs) else {
        return format!(
            "{COMPILED} is out of date: the same lines, but different bytes (line endings or the final newline)\n{fix}"
        );
    };
    let show = |line: Option<&&str>| line.map_or_else(|| "(end of file)".to_owned(), |l| clip(l));
    format!(
        "{COMPILED} is out of date: {count} of {len} lines differ ({} committed, {} built); the first is line {}\n  committed: {}\n  built:     {}\n{fix}",
        old.len(),
        new.len(),
        first + 1,
        show(old.get(first)),
        show(new.get(first)),
    )
}

/// At most 100 characters of a line.
fn clip(line: &str) -> String {
    match line.char_indices().nth(100) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert!(valid_name("general_electronics"));
        assert!(valid_name("home_sporting_grocery2"));
        for bad in ["", "_x", "x_", "a__b", "General", "a-b", "a.json", "../x"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_last_json_block_is_copied_verbatim() {
        let md = "# Notes\n\n```json\n[1]\n```\n\ntext\n\n```json\n[\n  {\"a\": 1}\n]\n```\n\n```text\nend\n```\n";
        assert_eq!(last_json_block(md), Some("[\n  {\"a\": 1}\n]\n"));
        let crlf = "```json\r\n[2]\r\n```\r\n";
        assert_eq!(last_json_block(crlf), Some("[2]\r\n"));
        let empty = "```json\n```\n";
        assert_eq!(last_json_block(empty), Some(""));
    }

    #[test]
    fn json_lines_inside_other_blocks_open_nothing() {
        let md = "```json\n[1]\n```\n```markdown\n```json is how a block starts\n```\n";
        assert_eq!(last_json_block(md), Some("[1]\n"));
        assert_eq!(last_json_block("no blocks\n"), None);
        assert_eq!(last_json_block("```json\n[1]\n"), None, "unclosed");
        assert_eq!(last_json_block("```python\nx = 1\n```\n"), None);
    }

    fn entry(file: &str, sha: &str, date: &str) -> Provenance {
        Provenance {
            file: file.into(),
            source: format!("{file}.md"),
            source_sha256: sha.into(),
            file_sha256: sha.into(),
            date: date.into(),
        }
    }

    #[test]
    fn provenance_rows_are_added_replaced_and_sorted() {
        let one = provenance("", entry("z.json", "aa", "2026-12-01"));
        assert!(one.starts_with(LEDGER_HEAD));
        assert!(one.ends_with("| z.json | z.json.md | aa | aa | 2026-12-01 |\n"));
        let two = provenance(&one, entry("a.json", "bb", "2026-12-02"));
        let rows: Vec<_> = two.lines().filter_map(parse_row).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].file, "a.json");
        assert_eq!(rows[1].file, "z.json");
        // New bytes: new hashes and date. Same bytes: the old date stays.
        let changed = provenance(&two, entry("z.json", "cc", "2026-12-20"));
        assert!(changed.contains("| z.json | z.json.md | cc | cc | 2026-12-20 |\n"));
        assert!(!changed.contains("| aa |"));
        let same = provenance(&changed, entry("z.json", "cc", "2027-01-05"));
        assert_eq!(same, changed);
    }

    #[test]
    fn the_diff_summary_names_the_first_difference() {
        let summary = diff_summary("a\nb\nc\n", "a\nB\nc\nd\n");
        assert!(
            summary.contains("2 of 4 lines differ (3 committed, 4 built)"),
            "{summary}"
        );
        assert!(summary.contains("the first is line 2"), "{summary}");
        assert!(
            summary.contains("  committed: b\n  built:     B\n"),
            "{summary}"
        );
        let bytes = diff_summary("a\n", "a");
        assert!(
            bytes.contains("the same lines, but different bytes"),
            "{bytes}"
        );
        assert_eq!(clip(&"x".repeat(150)).chars().count(), 101);
    }

    #[test]
    fn digests_are_lower_case_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
