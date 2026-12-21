//! Starting the headless shell, and the session that owns it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::fetch::{
    EnableParams, EventRequestPaused, RequestPattern,
};
use chromiumoxide::{Browser, BrowserConfig};
use futures::StreamExt as _;
use tokio::sync::{Mutex, MutexGuard, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::network::{self, Fixture, NetworkLog, Rules};
use crate::{Error, Result, StaticServer, Tab, output};

/// Playwright's Chrome for Testing headless shell, under the home folder
/// (docs/PLAN.md 7.3). `PMS_CHROME` overrides it.
const DEFAULT_CHROME: &str = "Library/Caches/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-mac-arm64/chrome-headless-shell";

/// Only the static server's host resolves: whatever the interception lets
/// slip can't reach the internet.
const HOST_RULES: &str = "MAP * ~NOTFOUND , EXCLUDE 127.0.0.1";

/// How long closing may take at each step before it moves on.
const SHUTDOWN: Duration = Duration::from_secs(10);

/// One browser at a time in this process, whatever `--test-threads` says.
static ONE_BROWSER: Mutex<()> = Mutex::const_new(());

/// How a browser is started: [`Launch::new`], options, then
/// [`Launch::start`].
#[derive(Clone, Debug, Default)]
pub struct Launch {
    fake_camera: Option<PathBuf>,
    deny_camera: bool,
    fixtures: Vec<Fixture>,
}

impl Launch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Plays `y4m` as the camera (`--use-file-for-fake-video-capture`).
    /// Without it the fake device shows Chromium's test pattern; the real
    /// camera is never used either way.
    pub fn fake_camera(mut self, y4m: impl Into<PathBuf>) -> Self {
        self.fake_camera = Some(y4m.into());
        self
    }

    /// Refuses the camera, as a user who taps Don't Allow: getUserMedia
    /// rejects with `NotAllowedError`.
    pub fn deny_camera(mut self) -> Self {
        self.deny_camera = true;
        self
    }

    /// Answers external requests that match `fixture`.
    pub fn fixture(mut self, fixture: Fixture) -> Self {
        self.fixtures.push(fixture);
        self
    }

    /// Answers the sources that need no key (Open Food Facts, Open Products
    /// Facts, Open Beauty Facts and Open Prices) with "not found", for a test
    /// that opens a product screen and doesn't care what it finds. The first
    /// fixture that matches a request answers it, so add a test's own
    /// fixtures for these hosts before this.
    pub fn open_sources_not_found(self) -> Self {
        const NOT_FOUND: &str = r#"{"status":0,"status_verbose":"product not found"}"#;
        let databases = [
            "https://world.openfoodfacts.org",
            "https://world.openproductsfacts.org",
            "https://world.openbeautyfacts.org",
        ];
        databases
            .into_iter()
            .map(|origin| {
                Fixture::bytes(
                    &format!("{origin}/api/v2/product/*"),
                    "application/json",
                    NOT_FOUND,
                )
            })
            .chain([Fixture::bytes(
                "https://prices.openfoodfacts.org/api/v1/prices?*",
                "application/json",
                r#"{"items":[],"total":0}"#,
            )])
            .fold(self, Launch::fixture)
    }

    /// The command-line flags beyond chromiumoxide's defaults (which
    /// include `--headless`). The profile is set separately.
    fn flags(&self) -> Result<Vec<(&'static str, String)>> {
        // The fake prompt allows, or with "deny" refuses, every request.
        let prompt = if self.deny_camera { "deny" } else { "" };
        let mut flags = vec![
            ("use-fake-ui-for-media-stream", prompt.to_owned()),
            ("use-fake-device-for-media-stream", String::new()),
            ("host-resolver-rules", HOST_RULES.to_owned()),
            ("no-proxy-server", String::new()),
        ];
        if let Some(y4m) = &self.fake_camera {
            if !y4m.is_file() {
                return Err(Error::new(format!(
                    "fake camera {}: no such file",
                    y4m.display()
                )));
            }
            let y4m = y4m
                .to_str()
                .ok_or_else(|| Error::new(format!("fake camera {}: not UTF-8", y4m.display())))?;
            flags.push(("use-file-for-fake-video-capture", y4m.to_owned()));
        }
        Ok(flags)
    }

    /// Starts the browser, with the static server as the only origin it
    /// reaches. Waits first for any other session in the process to close.
    pub async fn start(self, server: &StaticServer) -> Result<Session> {
        let one_browser = ONE_BROWSER.lock().await;
        let chrome = chrome_path()?;
        let profile = Profile::create()?;
        let mut config = BrowserConfig::builder()
            .chrome_executable(&chrome)
            .user_data_dir(&profile.0)
            .request_timeout(Duration::from_secs(60));
        for (flag, value) in self.flags()? {
            config = if value.is_empty() {
                config.arg(flag)
            } else {
                config.arg((flag, value.as_str()))
            };
        }
        let config = config.build().map_err(Error::new)?;
        let (browser, mut handler) = Browser::launch(config)
            .await
            .map_err(|err| Error::new(format!("starting {}: {err}", chrome.display())))?;
        let handler = Task(tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                if event.is_err() {
                    break;
                }
            }
        }));
        let owned = Owned {
            browser: Arc::new(browser),
            profile,
            _one_browser: one_browser,
        };
        let browser = Arc::clone(&owned.browser);
        let paused = browser.event_listener::<EventRequestPaused>().await?;
        let everything = RequestPattern::builder().url_pattern("*").build();
        browser
            .execute(EnableParams::builder().pattern(everything).build())
            .await?;
        let log = NetworkLog::default();
        let (stop, stopped) = oneshot::channel();
        let rules = Rules::new(server.origin(), self.fixtures);
        let answered = log.clone();
        let interceptor = Task(tokio::spawn(async move {
            network::intercept(&owned.browser, paused, &rules, &answered, stopped).await;
            owned
        }));
        Ok(Session {
            interceptor: (stop, interceptor),
            browser,
            handler,
            log,
        })
    }
}

/// `PMS_CHROME`, or the default headless shell under `HOME`. Never a
/// browser found some other way.
fn chrome_path() -> Result<PathBuf> {
    let path = match std::env::var_os("PMS_CHROME") {
        Some(path) => PathBuf::from(path),
        None => {
            let home = std::env::var_os("HOME").ok_or_else(|| {
                Error::new("HOME is not set: set PMS_CHROME to a chrome-headless-shell binary")
            })?;
            Path::new(&home).join(DEFAULT_CHROME)
        }
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err(Error::new(format!(
            "no headless Chromium at {}: set PMS_CHROME to a chrome-headless-shell binary",
            path.display()
        )))
    }
}

/// A browser profile in the temp folder, deleted on drop.
struct Profile(PathBuf);

impl Profile {
    fn create() -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "pms-e2e-profile-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // Left by an earlier run that had the same process id.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A spawned task, aborted if it is still running when dropped.
struct Task<T>(JoinHandle<T>);

impl<T> Task<T> {
    /// Its result, or `None` if it fails or takes longer than [`SHUTDOWN`].
    async fn join(mut self) -> Option<T> {
        match timeout(SHUTDOWN, &mut self.0).await {
            Ok(Ok(value)) => Some(value),
            _ => {
                self.0.abort();
                None
            }
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What the interceptor task owns, dropped in this order once the last
/// browser handle goes: the browser process is killed before its profile
/// is deleted, and the next session may start only after both.
struct Owned {
    browser: Arc<Browser>,
    profile: Profile,
    _one_browser: MutexGuard<'static, ()>,
}

/// A running browser. Close it with [`Session::close`], which also checks
/// that no request went unanswered; dropping it kills the browser.
pub struct Session {
    interceptor: (oneshot::Sender<()>, Task<Owned>),
    browser: Arc<Browser>,
    handler: Task<()>,
    log: NetworkLog,
}

impl Session {
    /// Opens `url` in a new tab. CSP and console collection are in place
    /// before the page's first script runs.
    pub async fn open(&self, url: &str) -> Result<Tab> {
        Tab::open(&self.browser, url, self.log.clone()).await
    }

    /// The browser, for CDP commands the harness doesn't wrap.
    pub fn browser(&self) -> &Browser {
        &self.browser
    }

    /// The requests so far. A request paused a moment ago may not be listed
    /// yet; [`Session::close`] returns the complete log.
    pub fn network(&self) -> &NetworkLog {
        &self.log
    }

    /// Closes the browser and returns every request it made. Fails if an
    /// external request had no fixture; the whole log is then saved as
    /// `network.txt` in the test's folder ([`crate::test_output_dir`]).
    pub async fn close(self) -> Result<NetworkLog> {
        let Session {
            interceptor: (stop, interceptor),
            browser,
            handler,
            log,
        } = self;
        // A browser round trip: on the test's current-thread runtime, every
        // request paused before the reply is now queued for the interceptor.
        let synced = browser.version().await;
        drop(browser);
        let _ = stop.send(());
        let closed = match interceptor.join().await {
            Some(Owned {
                browser,
                profile,
                _one_browser,
            }) => {
                let closed = match Arc::try_unwrap(browser) {
                    Ok(mut browser) => {
                        let closed = browser.close().await.map_err(Error::from);
                        if !matches!(timeout(SHUTDOWN, browser.wait()).await, Ok(Ok(_))) {
                            let _ = browser.kill().await;
                        }
                        closed.map(drop)
                    }
                    // Something still holds the browser; dropping kills it.
                    Err(browser) => {
                        drop(browser);
                        Ok(())
                    }
                };
                handler.join().await;
                drop(profile);
                closed
            }
            None => Err(Error::new(
                "the request interceptor did not stop, so the browser was killed",
            )),
        };

        let blocked = log.blocked();
        let outcome = if blocked.is_empty() {
            synced.map_err(Error::from).and(closed)
        } else {
            let list: Vec<String> = blocked
                .iter()
                .map(|request| format!("{} {}", request.method, request.url))
                .collect();
            Err(Error::new(format!(
                "{} external request(s) had no fixture and were failed:\n  {}",
                blocked.len(),
                list.join("\n  ")
            )))
        };
        match outcome {
            Ok(()) => Ok(log),
            Err(err) => Err(output::network_failure(&log, err)),
        }
    }
}
