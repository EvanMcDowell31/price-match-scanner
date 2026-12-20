//! Screenshots and failure reports, in a folder per test, for CI to upload
//! when the e2e job fails.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::{NetworkLog, Result, workspace_root};

/// Where tests write screenshots and failure reports: `target/pms-e2e/` in
/// the workspace, whatever `CARGO_TARGET_DIR` says.
pub fn output_dir() -> PathBuf {
    workspace_root().join("target").join("pms-e2e")
}

/// The running test's folder in [`output_dir`], named after the test
/// (`harness.waits_and_clicks_follow_the_page`): libtest runs each test on a
/// thread of that name, and `#[tokio::test]` keeps the test on it.
pub fn test_output_dir() -> PathBuf {
    output_dir().join(file_name(
        std::thread::current().name().unwrap_or("unnamed"),
    ))
}

/// [`test_output_dir`], created, and emptied the first time this process
/// writes to it, so it only ever holds one run's files.
pub(crate) fn prepare() -> Result<PathBuf> {
    static USED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    let dir = test_output_dir();
    let first = USED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(dir.clone());
    if first && dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The stem for the next failure's files: `failure-1`, `failure-2`, …
pub(crate) fn next_failure() -> String {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    format!("failure-{}", COUNT.fetch_add(1, Ordering::Relaxed) + 1)
}

/// `name` with `::` as `.` and anything but letters, digits, `.`, `_` and
/// `-` as `_`, so it is one safe path component.
pub(crate) fn file_name(name: &str) -> String {
    let name: String = name
        .replace("::", ".")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.trim_matches('.').is_empty() {
        "unnamed".to_owned()
    } else {
        name
    }
}

/// `path` relative to the workspace root, for messages.
pub(crate) fn shown(path: &Path) -> String {
    let root = workspace_root();
    path.strip_prefix(&root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// One line per request: how it was answered, the method, URL and type.
pub(crate) fn requests_text(log: &NetworkLog) -> String {
    let mut text = String::new();
    for request in log.requests() {
        let _ = writeln!(
            text,
            "  {:?} {} {} [{}]",
            request.answer, request.method, request.url, request.resource_type
        );
    }
    if text.is_empty() {
        text.push_str("  none\n");
    }
    text
}

/// Writes the whole network log as `network.txt` in the test's folder, and
/// returns `err` with its path.
pub(crate) fn network_failure(log: &NetworkLog, err: crate::Error) -> crate::Error {
    let save = || -> Result<PathBuf> {
        let path = prepare()?.join("network.txt");
        fs::write(&path, format!("{err}\n\nrequests:\n{}", requests_text(log)))?;
        Ok(path)
    };
    match save() {
        Ok(path) => crate::Error::new(format!("{err}\n  saved: {}", shown(&path))),
        Err(save_err) => crate::Error::new(format!(
            "{err}\n  (saving the network log failed: {save_err})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_names_become_one_path_component() {
        assert_eq!(
            file_name("smoke::the_hello_app_loads"),
            "smoke.the_hello_app_loads"
        );
        assert_eq!(file_name("a/b\\c d"), "a_b_c_d");
        assert_eq!(file_name(".."), "unnamed");
        assert_eq!(file_name(""), "unnamed");
    }
}
