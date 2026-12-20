//! Content-hashed names, the CSP and the `web/` templates.
//!
//! Templates use `{{NAME}}` placeholders, filled by plain string replacement.
//! An unknown placeholder is an error, so a typo can't ship.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Deserialize;

use super::wasm::Module;
use super::{Result, read_text, sha256_hex};

/// Hex digits of a SHA-256 kept in hashed names and in VERSION.
const HASH_LEN: usize = 16;

/// One file of the site.
pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Whether the service worker precaches it (the app shell).
    pub precache: bool,
}

impl File {
    pub fn new(name: &str, bytes: Vec<u8>, precache: bool) -> File {
        File {
            name: name.to_owned(),
            bytes,
            precache,
        }
    }
}

pub struct Site {
    /// Sorted by name.
    pub files: Vec<File>,
    /// The hash of the precache list, which names the service worker's cache.
    pub version: String,
}

/// `web/config.toml`: every origin the app may connect to besides its own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub api_origins: Vec<String>,
    pub relay_origin: String,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        Config::parse(&read_text(path)?).map_err(|err| format!("{}: {err}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Config> {
        let config: Config = toml::from_str(text).map_err(|err| err.to_string())?;
        let mut seen = BTreeSet::new();
        for origin in &config.api_origins {
            check_origin(origin)?;
            if !seen.insert(origin.as_str()) {
                return Err(format!("{origin} is listed twice"));
            }
        }
        config.check_relay_origin()?;
        Ok(config)
    }

    /// Replaces `relay_origin` for one build (`--relay-origin`): the end-to-end
    /// tests use it to allow their fake relay. `""` clears it.
    pub fn set_relay_origin(&mut self, origin: &str) -> Result<()> {
        origin.clone_into(&mut self.relay_origin);
        self.check_relay_origin()
    }

    fn check_relay_origin(&self) -> Result<()> {
        if self.relay_origin.is_empty() {
            return Ok(());
        }
        check_origin(&self.relay_origin)?;
        if self.api_origins.contains(&self.relay_origin) {
            return Err(format!(
                "{} is both an API and the relay",
                self.relay_origin
            ));
        }
        Ok(())
    }

    /// The API origins, then the relay's when it is set.
    pub fn connect_origins(&self) -> Vec<&str> {
        let relay = Some(self.relay_origin.as_str()).filter(|relay| !relay.is_empty());
        self.api_origins
            .iter()
            .map(String::as_str)
            .chain(relay)
            .collect()
    }
}

/// An origin is `https://` and a lowercase host, with an optional port:
/// nothing that could widen the CSP (a path, a wildcard, another scheme).
fn check_origin(origin: &str) -> Result<()> {
    let refuse = |why: &str| Err(format!("{origin:?} is not an origin: {why}"));
    let Some(authority) = origin.strip_prefix("https://") else {
        return refuse("it must start with https://");
    };
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let host_ok = !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if !host_ok {
        return refuse("the host must be lowercase letters, digits, dots and hyphens");
    }
    if let Some(port) = port
        && (port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().is_err())
    {
        return refuse("bad port");
    }
    Ok(())
}

/// `--base`: an absolute path that starts and ends with `/`, in plain URL
/// characters, without empty, `.` or `..` segments.
pub fn check_base(base: &str) -> Result<()> {
    let plain = base
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~/".contains(&b));
    let inner = base
        .strip_prefix('/')
        .and_then(|rest| rest.strip_suffix('/'));
    let segments_ok = match inner {
        Some(inner) => inner
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | "..")),
        None => false,
    };
    if base == "/" || (plain && segments_ok) {
        Ok(())
    } else {
        Err(format!(
            "--base {base:?} must be a path like /price-match-scanner/ (start and end with /)"
        ))
    }
}

/// The CSP of docs/PLAN.md 2.6. Pages can't send headers, so it is a `<meta>`.
pub fn csp(config: &Config) -> String {
    let connect: Vec<&str> = std::iter::once("'self'")
        .chain(config.connect_origins())
        .collect();
    [
        "default-src 'self'".to_owned(),
        "script-src 'self' 'wasm-unsafe-eval'".to_owned(),
        "worker-src 'self'".to_owned(),
        format!("connect-src {}", connect.join(" ")),
        "img-src 'self' data: blob:".to_owned(),
        "style-src 'self'".to_owned(),
        "object-src 'none'".to_owned(),
        "base-uri 'none'".to_owned(),
        "form-action 'none'".to_owned(),
    ]
    .join("; ")
}

/// The `web/` sources.
pub struct Sources {
    pub index: String,
    pub not_found: String,
    pub boot: String,
    pub worker: String,
    pub sw: String,
    pub manifest: String,
    pub styles: Vec<u8>,
    /// `web/icons/*.png` as (file name, bytes); the site holds them by name.
    pub icons: Vec<(String, Vec<u8>)>,
}

impl Sources {
    pub fn load(web: &Path) -> Result<Sources> {
        let styles = web.join("styles.css");
        let icons = read_icons(&web.join("icons"))?;
        Ok(Sources {
            index: read_text(&web.join("index.html"))?,
            not_found: read_text(&web.join("404.html"))?,
            boot: read_text(&web.join("boot.js"))?,
            worker: read_text(&web.join("decoder-worker.js"))?,
            sw: read_text(&web.join("sw.js"))?,
            manifest: read_text(&web.join("manifest.webmanifest"))?,
            styles: std::fs::read(&styles)
                .map_err(|err| format!("reading {}: {err}", styles.display()))?,
            icons,
        })
    }
}

/// The PNGs in `dir`, by file name. A missing or empty folder is an error:
/// `cargo xtask icons` writes it.
fn read_icons(dir: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let entries = std::fs::read_dir(dir)
        .map_err(|err| format!("reading {}: {err} (run `cargo xtask icons`)", dir.display()))?;
    let mut icons = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|err| format!("reading {}: {err}", dir.display()))?
            .path();
        if path.extension().is_some_and(|ext| ext == "png")
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            let bytes =
                std::fs::read(&path).map_err(|err| format!("reading {}: {err}", path.display()))?;
            icons.push((name.to_owned(), bytes));
        }
    }
    if icons.is_empty() {
        return Err(format!(
            "{} holds no PNGs (run `cargo xtask icons`)",
            dir.display()
        ));
    }
    Ok(icons)
}

/// Reads `web/` and renders the site around the two modules.
pub fn render(
    web: &Path,
    config: &Config,
    base: &str,
    app: &Module,
    decoder: &Module,
) -> Result<Site> {
    build(&Sources::load(web)?, config, base, app, decoder)
}

/// `stem.<hash>.ext`, from the file's content.
fn hashed_name(stem: &str, ext: &str, bytes: &[u8]) -> String {
    format!("{stem}.{}.{ext}", &sha256_hex(bytes)[..HASH_LEN])
}

/// Renders the site from its sources; no I/O.
pub fn build(
    sources: &Sources,
    config: &Config,
    base: &str,
    app: &Module,
    decoder: &Module,
) -> Result<Site> {
    let mut files = Vec::new();
    let mut asset = |stem: &str, ext: &str, bytes: Vec<u8>| {
        let name = hashed_name(stem, ext, &bytes);
        files.push(File::new(&name, bytes, true));
        name
    };
    let app_js = asset(&app.stem, "js", app.js.clone().into_bytes());
    let app_wasm = asset(&format!("{}_bg", app.stem), "wasm", app.wasm.clone());
    let decoder_js = asset(&decoder.stem, "js", decoder.js.clone().into_bytes());
    let decoder_wasm = asset(
        &format!("{}_bg", decoder.stem),
        "wasm",
        decoder.wasm.clone(),
    );
    let styles = asset("styles", "css", sources.styles.clone());

    let csp = csp(config);
    let values = [
        ("CSP", csp.as_str()),
        ("STYLES", styles.as_str()),
        ("APP_JS", app_js.as_str()),
        ("APP_WASM", app_wasm.as_str()),
        ("DECODER_JS", decoder_js.as_str()),
        ("DECODER_WASM", decoder_wasm.as_str()),
        ("BASE", base),
    ];
    let page = |name: &str, template: &str, precache: bool| -> Result<File> {
        let text = fill(template, &values).map_err(|err| format!("web/{name}: {err}"))?;
        Ok(File::new(name, text.into_bytes(), precache))
    };
    files.push(page("index.html", &sources.index, true)?);
    files.push(page("boot.js", &sources.boot, true)?);
    files.push(page("decoder-worker.js", &sources.worker, true)?);
    let manifest = page("manifest.webmanifest", &sources.manifest, true)?;
    serde_json::from_slice::<serde_json::Value>(&manifest.bytes)
        .map_err(|err| format!("web/manifest.webmanifest is not JSON once rendered: {err}"))?;
    files.push(manifest);
    // The icons keep their names (the manifest and index.html name them); the
    // precache list's hash covers their content.
    for (name, bytes) in &sources.icons {
        files.push(File::new(name, bytes.clone(), true));
    }
    files.push(page("404.html", &sources.not_found, false)?);
    files.push(File::new(".nojekyll", Vec::new(), false));

    // VERSION covers each precached file's name and content, so a change to
    // any of them (index.html's CSP included) installs a new worker.
    let mut precache: Vec<&File> = files.iter().filter(|file| file.precache).collect();
    precache.sort_by(|a, b| a.name.cmp(&b.name));
    let listing: String = precache
        .iter()
        .map(|file| format!("./{} {}\n", file.name, sha256_hex(&file.bytes)))
        .collect();
    let version = sha256_hex(listing.as_bytes())[..HASH_LEN].to_owned();
    let paths: Vec<String> = precache
        .iter()
        .map(|file| format!("./{}", file.name))
        .collect();
    let json = |list: &[&str]| serde_json::to_string(list).map_err(|err| err.to_string());
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let (precache_json, origins_json) = (json(&paths)?, json(&config.connect_origins())?);
    let sw_values = [
        ("VERSION", version.as_str()),
        ("PRECACHE", precache_json.as_str()),
        ("NETWORK_ORIGINS", origins_json.as_str()),
    ];
    let sw = fill(&sources.sw, &sw_values).map_err(|err| format!("web/sw.js: {err}"))?;
    files.push(File::new("sw.js", sw.into_bytes(), false));

    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Site { files, version })
}

/// Replaces each `{{NAME}}` with its value.
fn fill(template: &str, values: &[(&str, &str)]) -> Result<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .ok_or_else(|| "a {{ placeholder is never closed".to_owned())?;
        let name = &after[..end];
        let value = values
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
            .ok_or_else(|| format!("unknown placeholder {{{{{name}}}}}"))?;
        out.push_str(value);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
api_origins = ["https://world.openfoodfacts.org", "https://google.serper.dev"]
relay_origin = ""
"#;

    fn module(stem: &str) -> Module {
        Module {
            stem: stem.to_owned(),
            js: format!("export default function init() {{}} // {stem}"),
            wasm: stem.as_bytes().to_vec(),
        }
    }

    fn web() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../web")
    }

    /// The real templates, around stand-in modules.
    fn site(config: &Config) -> Site {
        let sources = Sources::load(&web()).unwrap();
        build(
            &sources,
            config,
            "/price-match-scanner/",
            &module("pms_web"),
            &module("pms_decoder"),
        )
        .unwrap()
    }

    fn text<'a>(site: &'a Site, name: &str) -> &'a str {
        let file = site.files.iter().find(|file| file.name == name).unwrap();
        std::str::from_utf8(&file.bytes).unwrap()
    }

    #[test]
    fn the_real_config_lists_only_section_5_apis() {
        let config = Config::load(&web().join("config.toml")).unwrap();
        assert_eq!(
            config.api_origins,
            [
                "https://world.openfoodfacts.org",
                "https://world.openproductsfacts.org",
                "https://world.openbeautyfacts.org",
                "https://prices.openfoodfacts.org",
                "https://api.upcitemdb.com",
                "https://www.searchapi.io",
                "https://google.serper.dev",
            ]
        );
        assert_eq!(config.relay_origin, "");
    }

    #[test]
    fn the_relay_origin_can_be_replaced_for_one_build() {
        let mut config = Config::parse(CONFIG).unwrap();
        config
            .set_relay_origin("https://relay.test.example")
            .unwrap();
        assert_eq!(
            config.connect_origins().last(),
            Some(&"https://relay.test.example")
        );
        for bad in [
            "http://relay.test.example",
            "https://relay.test.example/",
            "https://*.test.example",
            "https://world.openfoodfacts.org",
        ] {
            assert!(config.set_relay_origin(bad).is_err(), "{bad}");
        }
        config.set_relay_origin("").unwrap();
        assert_eq!(config.connect_origins().len(), 2);
    }

    #[test]
    fn origins_must_be_bare_https() {
        for bad in [
            "http://world.openfoodfacts.org",
            "https://world.openfoodfacts.org/",
            "https://*.openfoodfacts.org",
            "https://World.openfoodfacts.org",
            "https://world.openfoodfacts.org:x",
            "https://",
            "https://a..b",
            "'self'",
        ] {
            assert!(check_origin(bad).is_err(), "{bad}");
        }
        assert!(check_origin("https://relay.example.net:8443").is_ok());
        let twice =
            "api_origins = [\"https://a.example\", \"https://a.example\"]\nrelay_origin = \"\"";
        assert!(Config::parse(twice).is_err());
        assert!(Config::parse("api_origins = []\nrelay_origin = \"\"\nextra = 1").is_err());
    }

    #[test]
    fn bases() {
        for good in ["/", "/price-match-scanner/", "/a/b-c_d.e~/"] {
            assert!(check_base(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "price-match-scanner/",
            "/price-match-scanner",
            "//",
            "/a//b/",
            "/../",
            "/a b/",
            "/\"/",
        ] {
            assert!(check_base(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn csp_connects_to_self_the_apis_and_the_relay() {
        let mut config = Config::parse(CONFIG).unwrap();
        assert_eq!(
            csp(&config),
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; \
             connect-src 'self' https://world.openfoodfacts.org https://google.serper.dev; \
             img-src 'self' data: blob:; style-src 'self'; object-src 'none'; base-uri 'none'; \
             form-action 'none'"
        );
        config.relay_origin = "https://relay.example.net".to_owned();
        assert!(csp(&config).contains("https://google.serper.dev https://relay.example.net;"));
    }

    #[test]
    fn fill_replaces_known_placeholders_only() {
        assert_eq!(fill("a{{X}}b{{X}}", &[("X", "1")]).unwrap(), "a1b1");
        assert!(fill("{{Y}}", &[("X", "1")]).unwrap_err().contains("{{Y}}"));
        assert!(fill("{{X", &[("X", "1")]).is_err());
    }

    #[test]
    fn assets_get_hashed_names() {
        let site = site(&Config::parse(CONFIG).unwrap());
        let names: Vec<&str> = site.files.iter().map(|file| file.name.as_str()).collect();
        let hashed = |stem: &str, ext: &str| {
            names.iter().any(|name| {
                name.strip_prefix(stem)
                    .and_then(|rest| rest.strip_suffix(ext))
                    .is_some_and(|hash| {
                        hash.len() == HASH_LEN && hash.bytes().all(|b| b.is_ascii_hexdigit())
                    })
            })
        };
        assert!(hashed("pms_web.", ".js"));
        assert!(hashed("pms_web_bg.", ".wasm"));
        assert!(hashed("pms_decoder.", ".js"));
        assert!(hashed("pms_decoder_bg.", ".wasm"));
        assert!(hashed("styles.", ".css"));
        for fixed in [
            ".nojekyll",
            "404.html",
            "boot.js",
            "decoder-worker.js",
            "index.html",
            "manifest.webmanifest",
            "sw.js",
        ] {
            assert!(names.contains(&fixed), "{fixed}");
        }
        assert_eq!(names.len(), 18);
    }

    #[test]
    fn templates_reference_the_hashed_files() {
        let site = site(&Config::parse(CONFIG).unwrap());
        let name = |prefix: &str| {
            site.files
                .iter()
                .map(|file| file.name.as_str())
                .find(|name| name.starts_with(prefix))
                .unwrap()
        };
        let index = text(&site, "index.html");
        assert!(index.contains(&format!("href=\"./{}\"", name("styles."))));
        assert!(index.contains("src=\"./boot.js\""));
        assert!(index.contains(&format!(
            "content=\"{}\"",
            csp(&Config::parse(CONFIG).unwrap())
        )));
        let boot = text(&site, "boot.js");
        assert!(boot.contains(&format!("\"./{}\"", name("pms_web."))));
        assert!(boot.contains(&format!("\"./{}\"", name("pms_web_bg."))));
        assert_eq!(boot.lines().count(), 3);
        let worker = text(&site, "decoder-worker.js");
        assert!(worker.contains(&format!("\"./{}\"", name("pms_decoder."))));
        assert!(worker.contains(&format!("\"./{}\"", name("pms_decoder_bg."))));
        assert_eq!(worker.lines().count(), 3);
        let manifest: serde_json::Value =
            serde_json::from_str(text(&site, "manifest.webmanifest")).unwrap();
        assert_eq!(manifest["id"], "/price-match-scanner/");
        assert_eq!(manifest["start_url"], "./");
        assert_eq!(manifest["scope"], "./");
        assert_eq!(manifest["display"], "standalone");
        assert!(text(&site, "404.html").contains("href=\"./\""));
    }

    #[test]
    fn the_icons_are_in_the_site_the_manifest_and_the_head() {
        let site = site(&Config::parse(CONFIG).unwrap());
        let manifest: serde_json::Value =
            serde_json::from_str(text(&site, "manifest.webmanifest")).unwrap();
        let icons = manifest["icons"].as_array().unwrap();
        let purposes: Vec<&str> = icons
            .iter()
            .map(|i| i["purpose"].as_str().unwrap())
            .collect();
        assert_eq!(purposes, ["any", "any", "maskable", "maskable"]);
        let index = text(&site, "index.html");
        let mut wanted: Vec<&str> = icons.iter().map(|i| i["src"].as_str().unwrap()).collect();
        wanted.extend(["./favicon-32.png", "./apple-touch-icon-180.png"]);
        for src in wanted {
            let name = src.strip_prefix("./").unwrap();
            let file = site.files.iter().find(|file| file.name == name).unwrap();
            assert!(file.precache, "{name} is precached");
            assert!(file.bytes.starts_with(b"\x89PNG"), "{name}");
        }
        for link in ["./favicon-32.png", "./apple-touch-icon-180.png"] {
            assert!(index.contains(&format!("href=\"{link}\"")), "{link}");
        }
        assert!(index.contains("media=\"(prefers-color-scheme: dark)\""));
        assert!(index.contains("apple-mobile-web-app-title"));
    }

    #[test]
    fn the_service_worker_gets_version_precache_and_origins() {
        let config = Config::parse(CONFIG).unwrap();
        let site = site(&config);
        let sw = text(&site, "sw.js");
        assert!(sw.contains(&format!("const VERSION = \"{}\";", site.version)));
        let precached: Vec<String> = site
            .files
            .iter()
            .filter(|file| file.precache)
            .map(|file| format!("./{}", file.name))
            .collect();
        assert_eq!(precached.len(), 15);
        assert!(sw.contains(&format!(
            "const PRECACHE = {};",
            serde_json::to_string(&precached).unwrap()
        )));
        assert!(sw.contains(
            "const NETWORK_ORIGINS = [\"https://world.openfoodfacts.org\",\"https://google.serper.dev\"];"
        ));
        for not_precached in ["./sw.js", "./404.html", "./.nojekyll"] {
            assert!(!precached.iter().any(|path| path == not_precached));
        }
        assert!(
            sw.lines().count() <= 70,
            "sw.js stays small: {} lines",
            sw.lines().count()
        );
    }

    #[test]
    fn version_follows_any_precached_content() {
        let config = Config::parse(CONFIG).unwrap();
        let mut sources = Sources::load(&web()).unwrap();
        let (app, decoder) = (module("pms_web"), module("pms_decoder"));
        let first = build(&sources, &config, "/price-match-scanner/", &app, &decoder).unwrap();
        let again = build(&sources, &config, "/price-match-scanner/", &app, &decoder).unwrap();
        assert_eq!(first.version, again.version, "the build is deterministic");
        sources.index.push('\n');
        let changed = build(&sources, &config, "/price-match-scanner/", &app, &decoder).unwrap();
        assert_ne!(first.version, changed.version);
        let other_base = build(
            &Sources::load(&web()).unwrap(),
            &config,
            "/",
            &app,
            &decoder,
        )
        .unwrap();
        assert_ne!(
            first.version, other_base.version,
            "the manifest id is precached"
        );
    }
}
