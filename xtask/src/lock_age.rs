//! `cargo xtask lock-age [--as-of YYYY-MM-DD] [--json OUT]`: the two-week rule (docs/PLAN.md 2.2, task T05).
//!
//! Every crates.io `[[package]]` in Cargo.lock must have been published at least 14 days
//! before the as-of day (default: today, UTC), and must not be yanked. A package that fails
//! is reported with the newest release that qualifies and the `cargo update` line that pins it.
//!
//! Release lists come from crates.io's paginated versions endpoint, at most one request a
//! second, with a generic User-Agent. Answers are cached for a day in `lock-age-cache.json`
//! under the cargo target dir. Known exceptions go in `lock-age-allow.txt` at the repo root,
//! one a line as `NAME VERSION  # why`: they are reported and not counted.
//!
//! Exit codes: 0 all pass, 1 a package fails, 2 a lookup failed (or bad arguments).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jiff::civil::Date;
use jiff::tz::Offset;
use jiff::{Span, Timestamp};
use serde::{Deserialize, Serialize};

/// A release must be at least this many days old on the as-of day.
const MIN_AGE_DAYS: i64 = 14;
const API_ROOT: &str = "https://crates.io";
const USER_AGENT: &str = "pms-lock-age";
/// A cached release list is trusted for this long (a yank or a new release shows up after it).
const CACHE_TTL_SECS: u64 = 24 * 60 * 60;
/// Stop following `next_page` after this many pages for one crate.
const MAX_PAGES: usize = 100;

/// One published version of a crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Release {
    num: String,
    /// The UTC day crates.io recorded the publish.
    date: Date,
    yanked: bool,
}

#[derive(Deserialize)]
struct RawPage {
    versions: Vec<RawVersion>,
    #[serde(default)]
    meta: RawMeta,
}

#[derive(Deserialize, Default)]
struct RawMeta {
    #[serde(default)]
    next_page: Option<String>,
}

#[derive(Deserialize)]
struct RawVersion {
    num: String,
    created_at: String,
    yanked: bool,
}

/// Parses one reply of the versions endpoint into its releases and the `meta.next_page` query.
fn parse_page(json: &str) -> Result<(Vec<Release>, Option<String>), String> {
    let page: RawPage = serde_json::from_str(json).map_err(|e| format!("bad reply: {e}"))?;
    let mut releases = Vec::with_capacity(page.versions.len());
    for v in page.versions {
        let day = v.created_at.get(..10).unwrap_or(&v.created_at);
        let date = day
            .parse::<Date>()
            .map_err(|e| format!("bad created_at {:?} for {}: {e}", v.created_at, v.num))?;
        releases.push(Release {
            num: v.num,
            date,
            yanked: v.yanked,
        });
    }
    Ok((releases, page.meta.next_page.filter(|s| !s.is_empty())))
}

/// The URL of a crate's first page of versions.
fn first_page_url(name: &str) -> String {
    format!("{API_ROOT}/api/v1/crates/{name}/versions?per_page=100&sort=date")
}

/// The URL for a `meta.next_page` value: a bare query, or a path.
fn next_page_url(name: &str, next: &str) -> String {
    if next.starts_with('?') {
        format!("{API_ROOT}/api/v1/crates/{name}/versions{next}")
    } else if next.starts_with('/') {
        format!("{API_ROOT}{next}")
    } else {
        next.to_string()
    }
}

/// Fetches every page of a crate's versions, following `meta.next_page`.
fn fetch_all(
    name: &str,
    fetch: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Result<Vec<Release>, String> {
    let mut url = first_page_url(name);
    let mut all = Vec::new();
    for _ in 0..MAX_PAGES {
        let body = fetch(&url)?;
        let (mut releases, next) = parse_page(&body)?;
        all.append(&mut releases);
        match next {
            Some(next) => url = next_page_url(name, &next),
            None => return Ok(all),
        }
    }
    Err(format!("more than {MAX_PAGES} pages of versions"))
}

/// Which way a release fails the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Young,
    Yanked,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Young => "TOO YOUNG",
            Kind::Yanked => "YANKED",
        }
    }
}

/// A release that breaks the rule, and the newest one that would not.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Problem {
    kind: Kind,
    published: Date,
    /// Newest release in the same semver series that is old enough and not yanked.
    precise: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Pass,
    Fail(Problem),
    /// Would fail, but is on the allowlist (the reason is the allowlist's).
    Allowed(Problem, String),
    /// The locked version is not in crates.io's list.
    Missing,
}

/// `(1, 2, 3)` for `1.2.3`, `1.2.3-rc.1` or `1.2.3+build`; `None` when it isn't three numbers.
fn triple(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// The versions cargo treats as compatible: the same major, or for 0.x the same minor.
fn series(version: &str) -> Option<(u64, Option<u64>)> {
    let (major, minor, _) = triple(version)?;
    Some(if major == 0 {
        (0, Some(minor))
    } else {
        (major, None)
    })
}

/// Checks one locked version against its release list.
fn evaluate(
    name: &str,
    version: &str,
    releases: &[Release],
    cutoff: Date,
    allow: &BTreeMap<(String, String), String>,
) -> Outcome {
    let Some(mine) = releases.iter().find(|r| r.num == version) else {
        return Outcome::Missing;
    };
    let kind = if mine.yanked {
        Kind::Yanked
    } else if mine.date > cutoff {
        Kind::Young
    } else {
        return Outcome::Pass;
    };
    let wanted = series(version);
    let precise = releases
        .iter()
        .filter(|r| {
            !r.yanked
                && r.date <= cutoff
                && r.num != version
                && !r.num.contains('-')
                && wanted.is_some()
                && series(&r.num) == wanted
        })
        .filter_map(|r| triple(&r.num).map(|t| (t, &r.num)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, num)| num.clone());
    let problem = Problem {
        kind,
        published: mine.date,
        precise,
    };
    match allow.get(&(name.to_string(), version.to_string())) {
        Some(why) => Outcome::Allowed(problem, why.clone()),
        None => Outcome::Fail(problem),
    }
}

/// The crates.io packages in a Cargo.lock, as `(name, version)`. Path and git packages have no
/// `source` or a different one, and are skipped.
fn parse_lock(text: &str) -> Result<Vec<(String, String)>, String> {
    let doc: toml::Table = text.parse().map_err(|e| format!("Cargo.lock: {e}"))?;
    let mut out = Vec::new();
    let packages = doc
        .get("package")
        .and_then(|p| p.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    for pkg in packages {
        let field = |key: &str| pkg.get(key).and_then(|v| v.as_str());
        if let (Some(name), Some(version), Some(source)) =
            (field("name"), field("version"), field("source"))
            && source.starts_with("registry+")
            && source.contains("crates.io")
        {
            out.push((name.to_string(), version.to_string()));
        }
    }
    Ok(out)
}

/// Parses `NAME VERSION  # why` lines; anything else is ignored.
fn parse_allow(text: &str) -> BTreeMap<(String, String), String> {
    let mut allowed = BTreeMap::new();
    for line in text.lines() {
        let (body, why) = line.split_once('#').unwrap_or((line, ""));
        let fields: Vec<&str> = body.split_whitespace().collect();
        if let [name, version] = fields[..] {
            allowed.insert(
                (name.to_string(), version.to_string()),
                why.trim().to_string(),
            );
        }
    }
    allowed
}

/// The day 14 days before `as_of`.
fn cutoff_for(as_of: Date) -> Result<Date, String> {
    as_of
        .checked_sub(Span::new().days(MIN_AGE_DAYS))
        .map_err(|e| format!("bad --as-of date: {e}"))
}

/// A release list and when it was fetched, as kept in the cache file.
#[derive(Serialize, Deserialize)]
struct CacheEntry {
    fetched: u64,
    versions: Vec<Release>,
}

/// The cached list when it is fresh and already holds the locked version.
fn fresh_entry<'a>(entry: &'a CacheEntry, now: u64, version: &str) -> Option<&'a [Release]> {
    let fresh = now.saturating_sub(entry.fetched) < CACHE_TTL_SECS;
    (fresh && entry.versions.iter().any(|r| r.num == version)).then_some(entry.versions.as_slice())
}

/// Spaces requests at least a second apart and fetches with `curl`.
struct Fetcher {
    last: Option<Instant>,
}

impl Fetcher {
    fn get(&mut self, url: &str) -> Result<String, String> {
        let mut last_error = String::new();
        for attempt in 0..3 {
            if let Some(last) = self.last {
                std::thread::sleep(Duration::from_secs(1).saturating_sub(last.elapsed()));
            }
            self.last = Some(Instant::now());
            let out = Command::new("curl")
                .args(["-sS", "--fail", "--max-time", "30", "-A", USER_AGENT, url])
                .output()
                .map_err(|e| format!("cannot run curl: {e}"))?;
            if out.status.success() {
                return String::from_utf8(out.stdout)
                    .map_err(|e| format!("reply is not UTF-8: {e}"));
            }
            last_error = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if attempt < 2 {
                std::thread::sleep(Duration::from_secs(10));
            }
        }
        Err(last_error)
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn cache_path(root: &Path) -> PathBuf {
    let dir =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    dir.join("lock-age-cache.json")
}

struct Args {
    as_of: Option<Date>,
    json: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        as_of: None,
        json: None,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--as-of" => {
                let value = it.next().ok_or("--as-of needs a YYYY-MM-DD value")?;
                parsed.as_of = Some(
                    value
                        .parse::<Date>()
                        .map_err(|e| format!("--as-of {value:?}: {e}"))?,
                );
            }
            "--json" => {
                let value = it.next().ok_or("--json needs an output path")?;
                parsed.json = Some(PathBuf::from(value));
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(parsed)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// One printed line for a failing or allowed package.
fn describe(name: &str, version: &str, problem: &Problem, cutoff: Date) -> String {
    let fix = match &problem.precise {
        Some(older) => format!("cargo update -p {name}@{version} --precise {older}"),
        None => "no qualifying release in this series".to_string(),
    };
    format!(
        "{name} {version}\t{} (published {}, cutoff {cutoff}); {fix}",
        problem.kind.label(),
        problem.published
    )
}

/// Runs the command with the arguments after its name.
pub fn run(args: &[String]) -> ExitCode {
    match run_inner(args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("xtask lock-age: {message}");
            ExitCode::from(2)
        }
    }
}

/// A package that fails, with the reason.
type Failure = (String, String, Problem);

fn problem_json(name: &str, version: &str, p: &Problem) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "version": version,
        "kind": p.kind.label(),
        "published": p.published.to_string(),
        "precise": p.precise,
    })
}

fn run_inner(args: &[String]) -> Result<ExitCode, String> {
    let args = parse_args(args)?;
    let as_of = match args.as_of {
        Some(day) => day,
        None => Offset::UTC.to_datetime(Timestamp::now()).date(),
    };
    let cutoff = cutoff_for(as_of)?;
    let root = repo_root();
    let lock = std::fs::read_to_string(root.join("Cargo.lock"))
        .map_err(|e| format!("cannot read Cargo.lock: {e}"))?;
    let packages = parse_lock(&lock)?;
    let allow = std::fs::read_to_string(root.join("lock-age-allow.txt"))
        .map(|text| parse_allow(&text))
        .unwrap_or_default();

    let cache_file = cache_path(&root);
    let mut cache: BTreeMap<String, CacheEntry> = std::fs::read_to_string(&cache_file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut fetcher = Fetcher { last: None };

    let mut failures: Vec<Failure> = Vec::new();
    let mut allowed: Vec<(Failure, String)> = Vec::new();
    let mut lookup_failures: Vec<(String, String, String)> = Vec::new();
    for (i, (name, version)) in packages.iter().enumerate() {
        let now = now_secs();
        let cached = cache
            .get(name)
            .and_then(|entry| fresh_entry(entry, now, version))
            .map(<[Release]>::to_vec);
        let releases = match cached {
            Some(list) => Ok(list),
            None => fetch_all(name, &mut |url| fetcher.get(url)).inspect(|list| {
                cache.insert(
                    name.clone(),
                    CacheEntry {
                        fetched: now,
                        versions: list.clone(),
                    },
                );
                if let Ok(text) = serde_json::to_string(&cache) {
                    if let Some(dir) = cache_file.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&cache_file, text);
                }
            }),
        };
        let releases = match releases {
            Ok(list) => list,
            Err(why) => {
                println!("{name} {version}\tLOOKUP FAILED: {why}");
                lookup_failures.push((name.clone(), version.clone(), why));
                continue;
            }
        };
        match evaluate(name, version, &releases, cutoff, &allow) {
            Outcome::Pass => {}
            Outcome::Fail(problem) => {
                println!("{}", describe(name, version, &problem, cutoff));
                failures.push((name.clone(), version.clone(), problem));
            }
            Outcome::Allowed(problem, why) => {
                println!(
                    "{} [ALLOWED: {why}]",
                    describe(name, version, &problem, cutoff)
                );
                allowed.push(((name.clone(), version.clone(), problem), why));
            }
            Outcome::Missing => {
                let why = "version not listed by crates.io".to_string();
                println!("{name} {version}\tLOOKUP FAILED: {why}");
                lookup_failures.push((name.clone(), version.clone(), why));
            }
        }
        if (i + 1) % 100 == 0 {
            eprintln!("... {}/{} checked", i + 1, packages.len());
        }
    }

    let total = packages.len();
    if failures.is_empty() && lookup_failures.is_empty() {
        println!(
            "all {total} packages pass as of {as_of} (cutoff {cutoff}); {} allowlisted",
            allowed.len()
        );
    } else {
        println!(
            "\nchecked {total} crates.io packages as of {as_of} (cutoff {cutoff}): {} fail, {} allowlisted, {} lookups failed",
            failures.len(),
            allowed.len(),
            lookup_failures.len()
        );
    }

    if let Some(path) = args.json {
        let report = serde_json::json!({
            "as_of": as_of.to_string(),
            "cutoff": cutoff.to_string(),
            "checked": total,
            "failures": failures
                .iter()
                .map(|(n, v, p)| problem_json(n, v, p))
                .collect::<Vec<_>>(),
            "allowed": allowed
                .iter()
                .map(|((n, v, p), why)| {
                    let mut value = problem_json(n, v, p);
                    value["why"] = serde_json::Value::from(why.as_str());
                    value
                })
                .collect::<Vec<_>>(),
            "lookup_failures": lookup_failures
                .iter()
                .map(|(n, v, why)| serde_json::json!({"name": n, "version": v, "why": why}))
                .collect::<Vec<_>>(),
        });
        let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }

    Ok(if !failures.is_empty() {
        ExitCode::from(1)
    } else if !lookup_failures.is_empty() {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().expect("test date")
    }

    /// A canned versions reply: `(num, created day, yanked)` rows and an optional next page.
    fn reply(rows: &[(&str, &str, bool)], next: Option<&str>) -> String {
        let versions: Vec<_> = rows
            .iter()
            .map(|(num, date, yanked)| {
                serde_json::json!({
                    "num": num,
                    "created_at": format!("{date}T12:34:56.789012+00:00"),
                    "yanked": yanked,
                    "downloads": 5,
                })
            })
            .collect();
        serde_json::json!({
            "versions": versions,
            "meta": {"total": rows.len(), "next_page": next},
        })
        .to_string()
    }

    fn releases(json: &str) -> Vec<Release> {
        parse_page(json).expect("canned reply parses").0
    }

    const AS_OF: &str = "2026-12-20";

    fn cutoff() -> Date {
        cutoff_for(day(AS_OF)).expect("cutoff")
    }

    fn check(version: &str, json: &str) -> Outcome {
        evaluate("foo", version, &releases(json), cutoff(), &BTreeMap::new())
    }

    #[test]
    fn three_day_old_release_is_flagged_with_the_precise_line() {
        let json = reply(
            &[
                ("1.4.0", "2026-12-17", false),
                ("1.3.2", "2026-12-01", false),
                ("1.3.1", "2026-11-01", false),
                ("1.3.0", "2026-10-01", false),
                ("2.0.0", "2026-06-01", false),
            ],
            None,
        );
        let Outcome::Fail(problem) = check("1.4.0", &json) else {
            panic!("expected a failure");
        };
        assert_eq!(problem.kind, Kind::Young);
        assert_eq!(problem.published, day("2026-12-17"));
        // 1.3.2 is 19 days old and the newest qualifying release in the 1.x series.
        assert_eq!(problem.precise.as_deref(), Some("1.3.2"));
        assert_eq!(
            describe("foo", "1.4.0", &problem, cutoff()),
            "foo 1.4.0\tTOO YOUNG (published 2026-12-17, cutoff 2026-12-06); cargo update -p foo@1.4.0 --precise 1.3.2"
        );
    }

    #[test]
    fn twenty_day_old_release_passes() {
        let json = reply(&[("1.0.0", "2026-11-30", false)], None);
        assert_eq!(check("1.0.0", &json), Outcome::Pass);
    }

    #[test]
    fn the_fourteenth_day_itself_passes_and_the_thirteenth_fails() {
        let json = reply(
            &[
                ("1.1.0", "2026-12-07", false),
                ("1.0.0", "2026-12-06", false),
            ],
            None,
        );
        // As of 2026-12-20 the cutoff is 2026-12-06: published that day is exactly 14 days old.
        assert_eq!(check("1.0.0", &json), Outcome::Pass);
        let Outcome::Fail(problem) = check("1.1.0", &json) else {
            panic!("13 days old must fail");
        };
        assert_eq!(problem.precise.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn time_of_day_on_the_cutoff_date_does_not_matter() {
        // serde_json 1.0.156 was published 2026-12-06T19:34Z; as of 2026-12-20 it must pass.
        let json = r#"{"versions":[{"num":"1.0.156","created_at":"2026-12-06T19:34:11.123456+00:00","yanked":false}],"meta":{"next_page":null}}"#;
        assert_eq!(check("1.0.156", json), Outcome::Pass);
        let next_day = json.replace("2026-12-06T19:34", "2026-12-07T00:00");
        assert!(matches!(check("1.0.156", &next_day), Outcome::Fail(_)));
    }

    #[test]
    fn yanked_release_fails_even_when_old() {
        let json = reply(
            &[
                ("1.2.0", "2026-01-10", true),
                ("1.1.0", "2026-01-01", false),
            ],
            None,
        );
        let Outcome::Fail(problem) = check("1.2.0", &json) else {
            panic!("a yanked release must fail");
        };
        assert_eq!(problem.kind, Kind::Yanked);
        assert_eq!(problem.precise.as_deref(), Some("1.1.0"));
    }

    #[test]
    fn precise_skips_yanked_prerelease_and_other_series() {
        let json = reply(
            &[
                ("0.5.3", "2026-12-18", false),
                ("0.5.2", "2026-10-01", true),
                ("0.5.1-rc.1", "2026-09-01", false),
                ("0.5.0", "2026-08-01", false),
                ("0.4.9", "2026-07-01", false),
            ],
            None,
        );
        let Outcome::Fail(problem) = check("0.5.3", &json) else {
            panic!("expected a failure");
        };
        // 0.x series are per minor: 0.4.9 would break a `^0.5` requirement.
        assert_eq!(problem.precise.as_deref(), Some("0.5.0"));
    }

    #[test]
    fn no_qualifying_release_says_so() {
        let json = reply(&[("3.0.0", "2026-12-19", false)], None);
        let Outcome::Fail(problem) = check("3.0.0", &json) else {
            panic!("expected a failure");
        };
        assert_eq!(problem.precise, None);
        assert!(
            describe("foo", "3.0.0", &problem, cutoff())
                .contains("no qualifying release in this series")
        );
    }

    #[test]
    fn locked_version_missing_from_the_list_is_a_lookup_problem() {
        let json = reply(&[("1.0.0", "2026-01-01", false)], None);
        assert_eq!(check("9.9.9", &json), Outcome::Missing);
    }

    #[test]
    fn allowlisted_release_is_reported_not_counted() {
        let json = reply(&[("1.4.0", "2026-12-17", false)], None);
        let allow = parse_allow("# header\nfoo 1.4.0  # no older release works\nbar 1.0.0\n");
        let outcome = evaluate("foo", "1.4.0", &releases(&json), cutoff(), &allow);
        let Outcome::Allowed(problem, why) = outcome else {
            panic!("expected Allowed, got {outcome:?}");
        };
        assert_eq!(problem.kind, Kind::Young);
        assert_eq!(why, "no older release works");
        // A different version of the same crate is not covered.
        let other = reply(&[("1.5.0", "2026-12-18", false)], None);
        assert!(matches!(
            evaluate("foo", "1.5.0", &releases(&other), cutoff(), &allow),
            Outcome::Fail(_)
        ));
    }

    #[test]
    fn allowlist_ignores_comments_and_malformed_lines() {
        let allow = parse_allow("# only a comment\n\nlonely\nfoo 1.0.0 extra  # three fields\n");
        assert!(allow.is_empty());
    }

    #[test]
    fn pagination_is_followed_until_next_page_is_null() {
        let mut urls = Vec::new();
        let pages = [
            reply(
                &[("1.4.0", "2026-12-17", false)],
                Some("?page=2&per_page=100&sort=date"),
            ),
            reply(
                &[("1.3.0", "2026-10-01", false)],
                Some("?seek=abc&per_page=100&sort=date"),
            ),
            reply(&[("1.2.0", "2026-09-01", false)], None),
        ];
        let mut served = pages.iter();
        let all = fetch_all("foo", &mut |url| {
            urls.push(url.to_string());
            served
                .next()
                .cloned()
                .ok_or_else(|| "no more pages".to_string())
        })
        .expect("all pages fetched");
        assert_eq!(
            all.iter().map(|r| r.num.as_str()).collect::<Vec<_>>(),
            ["1.4.0", "1.3.0", "1.2.0"]
        );
        assert_eq!(
            urls,
            [
                "https://crates.io/api/v1/crates/foo/versions?per_page=100&sort=date",
                "https://crates.io/api/v1/crates/foo/versions?page=2&per_page=100&sort=date",
                "https://crates.io/api/v1/crates/foo/versions?seek=abc&per_page=100&sort=date",
            ]
        );
        // The qualifying release on a later page is found by the check.
        let Outcome::Fail(problem) = evaluate("foo", "1.4.0", &all, cutoff(), &BTreeMap::new())
        else {
            panic!("expected a failure");
        };
        assert_eq!(problem.precise.as_deref(), Some("1.3.0"));
    }

    #[test]
    fn a_failed_page_fails_the_lookup() {
        let first = reply(&[("1.0.0", "2026-01-01", false)], Some("?page=2"));
        let mut calls = 0;
        let result = fetch_all("foo", &mut |_| {
            calls += 1;
            if calls == 1 {
                Ok(first.clone())
            } else {
                Err("HTTP 429".to_string())
            }
        });
        assert_eq!(result, Err("HTTP 429".to_string()));
    }

    #[test]
    fn a_reply_that_is_not_the_versions_json_is_an_error() {
        assert!(parse_page("{\"errors\":[{\"detail\":\"Not Found\"}]}").is_err());
        assert!(parse_page("<html>").is_err());
    }

    #[test]
    fn lock_parsing_keeps_only_crates_io_packages() {
        let lock = r#"
version = 4

[[package]]
name = "pms-core"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.228"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "abc"

[[package]]
name = "fancy"
version = "0.3.0"
source = "git+https://example.invalid/fancy#deadbeef"

[[package]]
name = "other"
version = "2.0.0"
source = "registry+https://example.invalid/index"
"#;
        assert_eq!(
            parse_lock(lock).expect("lock parses"),
            [("serde".to_string(), "1.0.228".to_string())]
        );
    }

    #[test]
    fn cache_entries_expire_and_must_hold_the_locked_version() {
        let entry = CacheEntry {
            fetched: 1_000,
            versions: releases(&reply(&[("1.0.0", "2026-01-01", false)], None)),
        };
        assert!(fresh_entry(&entry, 1_000 + 60, "1.0.0").is_some());
        assert!(fresh_entry(&entry, 1_000 + 60, "1.0.1").is_none());
        assert!(fresh_entry(&entry, 1_000 + CACHE_TTL_SECS, "1.0.0").is_none());
    }

    #[test]
    fn arguments_parse_and_reject_unknown_ones() {
        let args = parse_args(&[
            "--as-of".into(),
            "2026-12-20".into(),
            "--json".into(),
            "out.json".into(),
        ])
        .expect("valid arguments");
        assert_eq!(args.as_of, Some(day("2026-12-20")));
        assert_eq!(args.json, Some(PathBuf::from("out.json")));
        assert!(parse_args(&["--bogus".into()]).is_err());
        assert!(parse_args(&["--as-of".into(), "yesterday".into()]).is_err());
        assert!(parse_args(&["--as-of".into()]).is_err());
    }
}
