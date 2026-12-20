//! Shared test helpers: fixtures, GTINs and the error-table runner.

use std::path::PathBuf;

use jiff::Timestamp;
use pms_core::{Gtin14, check_digit};
use pms_sources::SourceError;

/// Reads `fixtures/<path>` from the repository root.
pub fn fixture(path: &str) -> String {
    let p: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "..", "fixtures", path]
        .iter()
        .collect();
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The status line of a saved `.headers.txt`: `HTTP/2 404` gives 404.
pub fn status_of(headers_file: &str) -> u16 {
    let text = fixture(headers_file);
    let line = text.lines().next().expect("empty headers file");
    line.split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status in {line:?}"))
}

/// A valid GTIN-14 from its first 13 digits.
pub fn gtin_from_body(body13: &str) -> Gtin14 {
    let digits: Vec<u8> = body13.bytes().map(|b| b - b'0').collect();
    assert_eq!(digits.len(), 13, "{body13}");
    Gtin14::parse(&format!("{body13}{}", check_digit(&digits))).expect("valid GTIN")
}

/// A UPC-A as its GTIN-14 (`00` + the 12 digits). Fails if the check digit is wrong.
pub fn gtin_from_upc(upc12: &str) -> Gtin14 {
    Gtin14::parse(&format!("00{upc12}")).unwrap_or_else(|e| panic!("{upc12}: {e}"))
}

pub fn nutella() -> Gtin14 {
    gtin_from_upc("009800895007")
}

pub fn crayola() -> Gtin14 {
    gtin_from_upc("071662000240")
}

pub fn airpods() -> Gtin14 {
    gtin_from_upc("195950543698")
}

pub fn lego() -> Gtin14 {
    gtin_from_upc("673419404235")
}

/// An EAN-13 that is not a UPC-A: no 12-digit spelling, a 13-digit one.
pub fn ean13_only() -> Gtin14 {
    gtin_from_body("0400638133393")
}

/// A key with a leading digit other than 0 (a case pack): neither spelling.
pub fn case_pack() -> Gtin14 {
    gtin_from_body("1400638133393")
}

/// 2026-12-20 18:00 UTC, the day the fixtures were recorded.
pub fn now() -> Timestamp {
    "2026-12-20T18:00:00Z".parse().expect("timestamp")
}

pub fn no_headers() -> Vec<(String, String)> {
    Vec::new()
}

pub fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// One row of an error table: what the upstream sent, and the class it maps to.
pub struct Row {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: &'static str,
    pub want: Result<(), SourceError>,
}

pub fn row(status: u16, body: &'static str, want: Result<(), SourceError>) -> Row {
    Row {
        status,
        headers: no_headers(),
        body,
        want,
    }
}

/// Runs every row through `parse` and checks the class (for `Ok`, only that it is `Ok`).
pub fn check_table(
    what: &str,
    rows: Vec<Row>,
    parse: impl Fn(u16, &[(String, String)], &str) -> Result<pms_sources::SourceReply, SourceError>,
) {
    for r in rows {
        let got = parse(r.status, &r.headers, r.body).map(|_| ());
        assert_eq!(
            class(got.clone()),
            class(r.want.clone()),
            "{what}: status {} body {:?} gave {got:?}",
            r.status,
            r.body
        );
    }
}

/// The error class: `BadPayload` counts as one class whatever its text.
fn class(r: Result<(), SourceError>) -> Result<(), SourceError> {
    match r {
        Err(SourceError::BadPayload(_)) => Err(SourceError::BadPayload(String::new())),
        other => other,
    }
}
