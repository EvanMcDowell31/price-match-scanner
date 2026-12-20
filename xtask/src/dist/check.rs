//! The site's own checks, and its sizes against the budgets.

use std::fmt::Write as _;
use std::io::Write as _;

use flate2::Compression;
use flate2::write::GzEncoder;

use super::Result;
use super::site::File;

/// Gzip budgets for the two wasm files, in bytes (KB = 1,000 bytes), by name
/// prefix: docs/PLAN.md 2.2 step 5.
const BUDGETS: [(&str, usize); 2] = [("pms_web_bg.", 700_000), ("pms_decoder_bg.", 450_000)];

/// Text a relative site must not contain, matched without regard to case: an
/// absolute path breaks under /price-match-scanner/ (docs/PLAN.md 2.6).
const ABSOLUTE: [&str; 7] = [
    "src=\"/", "src='/", "href=\"/", "href='/", "url(/", "url(\"/", "url('/",
];

fn is_text(name: &str) -> bool {
    [".html", ".js", ".css", ".webmanifest"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// Fails on any absolute `src`, `href` or CSS `url()` in a text file.
pub fn relative_urls(files: &[File]) -> Result<()> {
    let mut problems = Vec::new();
    for file in files.iter().filter(|file| is_text(&file.name)) {
        let text = String::from_utf8_lossy(&file.bytes).to_ascii_lowercase();
        for (number, line) in text.lines().enumerate() {
            for pattern in ABSOLUTE.iter().filter(|pattern| line.contains(*pattern)) {
                problems.push(format!(
                    "{}:{}: absolute URL `{pattern}…`; use a relative ./ path",
                    file.name,
                    number + 1
                ));
            }
        }
    }
    report(problems)
}

/// Fails on inline scripts, `<style>` elements, `style=` and `on…=`
/// attributes in the HTML: the CSP allows none of them.
pub fn no_inline_code(files: &[File]) -> Result<()> {
    let mut problems = Vec::new();
    for file in files.iter().filter(|file| file.name.ends_with(".html")) {
        let html = String::from_utf8_lossy(&file.bytes).to_ascii_lowercase();
        let mut rest = html.as_str();
        while let Some(open) = rest.find('<') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('>') else { break };
            let tag = &after[..close];
            rest = &after[close + 1..];
            let mut problem =
                |what: &str| problems.push(format!("{}: {what} in <{tag}>", file.name));
            let element = tag.split_ascii_whitespace().next().unwrap_or_default();
            let attributes = attribute_names(tag);
            if element == "style" {
                problem("a <style> element");
            }
            if element == "script" {
                let body = rest.find("</script").map_or(rest, |end| &rest[..end]);
                if !attributes.contains(&"src") || !body.trim().is_empty() {
                    problem("an inline script");
                }
            }
            for name in attributes {
                if name == "style" {
                    problem("a style attribute");
                } else if name.len() > 2 && name.starts_with("on") {
                    problem("an event handler attribute");
                }
            }
        }
    }
    report(problems)
}

/// The attribute names of a tag's inside (`meta charset="utf-8"`), skipping
/// quoted values.
fn attribute_names(tag: &str) -> Vec<&str> {
    let bytes = tag.as_bytes();
    let end_of_name = |b: u8| b.is_ascii_whitespace() || b == b'=' || b == b'/';
    let mut names = Vec::new();
    let mut i = bytes
        .iter()
        .position(|b| b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() || bytes[i] == b'/' {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !end_of_name(bytes[i]) {
            i += 1;
        }
        names.push(&tag[start..i]);
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            match bytes.get(i) {
                Some(&quote @ (b'"' | b'\'')) => {
                    i += 1;
                    i += bytes[i..]
                        .iter()
                        .position(|&b| b == quote)
                        .map_or(bytes.len() - i, |at| at + 1);
                }
                _ => {
                    while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                }
            }
        }
    }
    names
}

/// Fails if a file contains `home`, the builder's home folder: the
/// published site must not name the user who built it.
pub fn no_home_path(files: &[File], home: Option<&str>) -> Result<()> {
    let Some(home) = home.map(str::as_bytes).filter(|home| !home.is_empty()) else {
        return Ok(());
    };
    report(
        files
            .iter()
            .filter(|file| file.bytes.windows(home.len()).any(|part| part == home))
            .map(|file| {
                format!(
                    "{} contains the home folder's path (dist remaps it with \
                     --remap-path-prefix, which a RUSTFLAGS variable overrides)",
                    file.name
                )
            })
            .collect(),
    )
}

fn report(problems: Vec<String>) -> Result<()> {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the site failed its checks:\n  {}",
            problems.join("\n  ")
        ))
    }
}

/// One file's sizes.
pub struct Size {
    pub name: String,
    pub raw: usize,
    pub gzip: usize,
    pub budget: Option<usize>,
}

pub fn sizes(files: &[File]) -> Vec<Size> {
    files
        .iter()
        .map(|file| Size {
            name: file.name.clone(),
            raw: file.bytes.len(),
            gzip: gzip_len(&file.bytes),
            budget: BUDGETS
                .iter()
                .find(|(prefix, _)| file.name.starts_with(prefix) && file.name.ends_with(".wasm"))
                .map(|(_, budget)| *budget),
        })
        .collect()
}

/// The gzip size at the default level, near what a static host sends.
fn gzip_len(bytes: &[u8]) -> usize {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    // Writing to a Vec can't fail.
    let _ = encoder.write_all(bytes);
    encoder.finish().map_or(0, |gzip| gzip.len())
}

fn kb(bytes: usize) -> String {
    format!("{:.1} KB", bytes as f64 / 1000.0)
}

pub fn size_table(sizes: &[Size]) -> String {
    let width = sizes
        .iter()
        .map(|size| size.name.len())
        .max()
        .unwrap_or(4)
        .max(5);
    let mut table = format!(
        "  {:<width$}  {:>11}  {:>11}  gzip budget\n",
        "file", "raw", "gzip"
    );
    for size in sizes {
        let budget = size.budget.map_or(String::new(), |budget| {
            let verdict = if size.gzip <= budget { "ok" } else { "OVER" };
            format!("{} {verdict}", kb(budget))
        });
        let _ = writeln!(
            table,
            "  {:<width$}  {:>11}  {:>11}  {budget}",
            size.name,
            kb(size.raw),
            kb(size.gzip)
        );
    }
    let (raw, gzip) = sizes.iter().fold((0, 0), |(raw, gzip), size| {
        (raw + size.raw, gzip + size.gzip)
    });
    let _ = writeln!(
        table,
        "  {:<width$}  {:>11}  {:>11}",
        "total",
        kb(raw),
        kb(gzip)
    );
    table
}

/// Fails when a wasm file is over its gzip budget.
pub fn budgets(sizes: &[Size]) -> Result<()> {
    let over: Vec<String> = sizes
        .iter()
        .filter_map(|size| {
            let budget = size.budget?;
            (size.gzip > budget).then(|| {
                format!(
                    "{} is {} gzip, over its {} budget",
                    size.name,
                    kb(size.gzip),
                    kb(budget)
                )
            })
        })
        .collect();
    if over.is_empty() {
        Ok(())
    } else {
        Err(over.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> File {
        File::new(name, text.as_bytes().to_vec(), false)
    }

    #[test]
    fn absolute_urls_are_rejected() {
        for bad in [
            r#"<script type="module" src="/boot.js"></script>"#,
            r#"<link rel="manifest" HREF='/manifest.webmanifest'>"#,
            r#"<a href="//example.com/">x</a>"#,
        ] {
            let err = relative_urls(&[file("index.html", bad)]).unwrap_err();
            assert!(err.contains("index.html:1"), "{err}");
        }
        let css = relative_urls(&[file(
            "styles.0.css",
            "body {}\nb { background: url(/a.png) }",
        )])
        .unwrap_err();
        assert!(css.contains("styles.0.css:2"), "{css}");
        let fine = r#"<link href="./styles.css"><script src="./boot.js"></script><a href="https://example.com/">x</a>"#;
        assert!(relative_urls(&[file("index.html", fine), file("x.wasm", "src=\"/")]).is_ok());
    }

    #[test]
    fn inline_code_is_rejected() {
        for bad in [
            "<script>alert(1)</script>",
            "<script src=\"./a.js\">alert(1)</script>",
            "<p style=\"color: red\">x</p>",
            "<style>p {}</style>",
            "<button onclick=\"go()\">x</button>",
            "<img src=x onerror=alert(1)>",
        ] {
            assert!(no_inline_code(&[file("index.html", bad)]).is_err(), "{bad}");
        }
        let fine = r#"<meta http-equiv="Content-Security-Policy" content="style-src 'self'; onerror=x">
<link rel="stylesheet" href="./styles.css"><script type="module" src="./boot.js"></script>
<p>style="not an attribute" online</p>"#;
        assert!(no_inline_code(&[file("index.html", fine)]).is_ok());
    }

    #[test]
    fn the_home_folder_must_not_appear() {
        let files = [
            file("a.js", "x"),
            File::new(
                "b.wasm",
                b"\0/home/someone/.cargo/registry/x.rs".to_vec(),
                true,
            ),
        ];
        let err = no_home_path(&files, Some("/home/someone")).unwrap_err();
        assert!(err.contains("b.wasm contains the home folder"), "{err}");
        assert!(!err.contains("a.js"), "{err}");
        assert!(no_home_path(&files, Some("/home/other")).is_ok());
        assert!(no_home_path(&files, None).is_ok());
        assert!(no_home_path(&files, Some("")).is_ok());
    }

    #[test]
    fn attribute_names_skip_values() {
        assert_eq!(
            attribute_names(r#"meta a="x y=1" b='z' c=d e"#),
            ["a", "b", "c", "e"]
        );
        assert_eq!(attribute_names("br/"), Vec::<&str>::new());
    }

    #[test]
    fn budgets_apply_to_the_two_wasm_files() {
        let sizes = vec![
            Size {
                name: "pms_web_bg.0.wasm".into(),
                raw: 2_000_000,
                gzip: 700_000,
                budget: Some(700_000),
            },
            Size {
                name: "pms_decoder_bg.0.wasm".into(),
                raw: 900_000,
                gzip: 450_001,
                budget: Some(450_000),
            },
        ];
        let err = budgets(&sizes).unwrap_err();
        assert!(
            err.contains("pms_decoder_bg.0.wasm is 450.0 KB gzip"),
            "{err}"
        );
        assert!(!err.contains("pms_web"), "{err}");
        assert!(size_table(&sizes).contains("OVER"));

        let measured = super::sizes(&[
            file("pms_web_bg.1.wasm", "aaaa"),
            file("pms_web.1.js", "aaaa"),
        ]);
        assert_eq!(measured[0].budget, Some(700_000));
        assert_eq!(measured[1].budget, None);
        assert!(measured[0].gzip > 0);
    }
}
