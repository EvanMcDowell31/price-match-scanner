//! A static server for the built site, mounted under a base path the way
//! GitHub Pages serves a project site.

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tower_http::services::{ServeDir, ServeFile};

use crate::{BASE, Error, Result};

/// The site on `127.0.0.1` at a free port. It stops when dropped.
pub struct StaticServer {
    origin: String,
    mount: String,
    stop: Option<oneshot::Sender<()>>,
}

impl StaticServer {
    /// Serves [`crate::dist_dir`] at [`BASE`], once it holds a build for
    /// that base.
    pub async fn dist() -> Result<Self> {
        let dir = crate::dist_dir();
        check_build(&dir)?;
        Self::start(&dir, BASE).await
    }

    /// Serves `dir` at `mount`, which starts and ends with `/`.
    ///
    /// Content types come from the file extension (`.wasm` is
    /// `application/wasm`, `.js` is `text/javascript`, `.webmanifest` is
    /// `application/manifest+json`). Every response says `no-cache`, so the
    /// browser always revalidates. A missing file gets `404.html` with status
    /// 404, and the mount without its slash redirects to the mount.
    pub async fn start(dir: &Path, mount: &str) -> Result<Self> {
        if !mount.starts_with('/') || !mount.ends_with('/') {
            return Err(Error::new(format!(
                "mount {mount:?} must start and end with /"
            )));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let files = ServeDir::new(dir)
            .redirect_path_prefix(mount.trim_end_matches('/'))
            .not_found_service(ServeFile::new(dir.join("404.html")));
        let app = Router::new()
            .fallback_service(files)
            .layer(middleware::from_fn_with_state(
                Arc::<str>::from(mount),
                mounted,
            ));
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let shutdown = async {
                let _ = stopped.await;
            };
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(shutdown)
                .await;
        });
        Ok(Self {
            origin: format!("http://{addr}"),
            mount: mount.to_owned(),
            stop: Some(stop),
        })
    }

    /// `http://127.0.0.1:<port>`, without a trailing slash.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The absolute URL of `path` under the mount; `url("")` is the app.
    pub fn url(&self, path: &str) -> String {
        format!(
            "{}{}{}",
            self.origin,
            self.mount,
            path.trim_start_matches('/')
        )
    }
}

impl Drop for StaticServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// Strips the mount from the path before the files are looked up, and
/// marks every response `no-cache`.
async fn mounted(State(mount): State<Arc<str>>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let bare = mount.trim_end_matches('/');
    let mut response = if !bare.is_empty() && path == bare {
        Redirect::permanent(&mount).into_response()
    } else if let Some(rest) = path.strip_prefix(&*mount) {
        let query = request
            .uri()
            .query()
            .map(|query| format!("?{query}"))
            .unwrap_or_default();
        match Uri::try_from(format!("/{rest}{query}")) {
            Ok(uri) => {
                *request.uri_mut() = uri;
                next.run(request).await
            }
            Err(_) => StatusCode::BAD_REQUEST.into_response(),
        }
    } else {
        StatusCode::NOT_FOUND.into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

/// Fails unless `dir` holds a site built for [`BASE`].
fn check_build(dir: &Path) -> Result<()> {
    let hint = "run `cargo xtask dist --base /price-match-scanner/` first";
    let manifest = std::fs::read_to_string(dir.join("manifest.webmanifest"))
        .map_err(|err| Error::new(format!("{} holds no site ({err}); {hint}", dir.display())))?;
    let id = serde_json::from_str::<serde_json::Value>(&manifest)
        .ok()
        .and_then(|manifest| manifest.get("id")?.as_str().map(str::to_owned));
    if id.as_deref() != Some(BASE) {
        return Err(Error::new(format!(
            "{} was built for the base {}, not {BASE}; {hint}",
            dir.display(),
            id.as_deref().unwrap_or("(none)")
        )));
    }
    if !dir.join("index.html").is_file() {
        return Err(Error::new(format!(
            "{} has no index.html; {hint}",
            dir.display()
        )));
    }
    Ok(())
}
