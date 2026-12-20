//! Shared helpers: configs, tokens, fixtures, the in-process transport, the
//! fake upstream on a socket, and requests through the router.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderName, Response, StatusCode};
use axum::response::IntoResponse;
use flate2::Compression;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use pms_core::{Gtin14, check_digit};
use pms_relay::auth::{Minted, mint_from};
use pms_relay::config::Upstreams;
use pms_relay::{
    Clock, Config, ErrorBody, HttpTransport, RawReply, Relay, Transport, TransportError,
    TransportFuture, router,
};
use pms_sources::{HttpRequest, RelayReply};
use tower::ServiceExt;

/// The browser origin the tests allow.
pub const ORIGIN: &str = "http://127.0.0.1:4173";
pub const SENTINEL: &str = "SENTINEL-KEY-123";

/// Device A's token (label `phone-a`).
pub fn device_a() -> Minted {
    mint_from("phone-a", &[0xa1; 32]).unwrap()
}

/// Device B's token (label `phone-b`).
pub fn device_b() -> Minted {
    mint_from("phone-b", &[0xb2; 32]).unwrap()
}

/// 2026-12-20 18:00 UTC, the day the fixtures were recorded.
pub fn start() -> Timestamp {
    "2026-12-20T18:00:00Z".parse().unwrap()
}

/// A config from `vars`, on top of: the test origin, devices A and B, both
/// keys `SENTINEL-KEY-123`, UPCitemdb on.
pub fn config_with(vars: &[(&str, &str)]) -> Config {
    let mut map: HashMap<String, String> = HashMap::from([
        ("RELAY_ALLOWED_ORIGINS".to_owned(), ORIGIN.to_owned()),
        (
            "RELAY_TOKEN_SHA256".to_owned(),
            format!("{},{}", device_a().hash_line, device_b().hash_line),
        ),
        ("KEEPA_KEY".to_owned(), SENTINEL.to_owned()),
        ("BESTBUY_KEY".to_owned(), SENTINEL.to_owned()),
    ]);
    for (k, v) in vars {
        map.insert((*k).to_owned(), (*v).to_owned());
    }
    Config::from_vars(|name| map.get(name).map(String::as_str)).unwrap()
}

pub fn config() -> Config {
    config_with(&[])
}

/// A router over `config` and `transport`, its clock starting at [`start`].
pub fn app(config: Config, transport: Arc<dyn Transport>) -> Router {
    router(Arc::new(Relay::new(
        config,
        transport,
        Clock::starting_at(start()),
    )))
}

/// A router whose upstreams are all at `base`, sent through reqwest.
pub fn http_app(base: &str) -> Router {
    let mut config = config();
    config.upstreams = Upstreams::all_at(base);
    app(config, Arc::new(HttpTransport::new().unwrap()))
}

// ---------------------------------------------------------------- GTINs

/// A GTIN-14 from its first 13 digits.
pub fn gtin_from_body(body13: &str) -> Gtin14 {
    let digits: Vec<u8> = body13.bytes().map(|b| b - b'0').collect();
    Gtin14::parse(&format!("{body13}{}", check_digit(&digits))).unwrap()
}

/// The n-th of many ordinary UPC-A products.
pub fn upc(n: u32) -> Gtin14 {
    gtin_from_body(&format!("0001{n:09}"))
}

pub fn nutella() -> Gtin14 {
    Gtin14::parse("00009800895007").unwrap()
}

/// The UPC in the Keepa and Best Buy documentation fixtures.
pub fn example() -> Gtin14 {
    Gtin14::parse("00012345678905").unwrap()
}

// ---------------------------------------------------------------- fixtures

/// `fixtures/<path>` from the repository root.
pub fn fixture(path: &str) -> String {
    let p: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "..", "fixtures", path]
        .iter()
        .collect();
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A saved `.headers.txt`: the status line's code and the header lines.
pub fn headers_file(path: &str) -> (u16, Vec<(String, String)>) {
    let text = fixture(path);
    let mut lines = text.lines();
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap();
    let headers = lines
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    (status, headers)
}

pub fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> RawReply {
    RawReply {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: body.to_owned(),
    }
}

/// What the upstreams answer for a request path and query: the recorded
/// UPCitemdb trial replies (with their rate headers), the documentation's
/// Keepa and Best Buy examples, and an empty UPCitemdb reply for codes with
/// no recording.
pub fn fixture_reply(path_and_query: &str) -> RawReply {
    if let Some(code) = path_and_query.strip_prefix("/prod/trial/lookup?upc=") {
        let name = format!("thirdparty/upcitemdb-{code}");
        let p: PathBuf = [
            env!("CARGO_MANIFEST_DIR"),
            "..",
            "..",
            "fixtures",
            &format!("{name}.json"),
        ]
        .iter()
        .collect();
        if p.exists() {
            let (status, headers) = headers_file(&format!("{name}.headers.txt"));
            return RawReply {
                status,
                headers,
                body: fixture(&format!("{name}.json")),
            };
        }
        return reply(200, &[], r#"{"code":"OK","total":0,"offset":0,"items":[]}"#);
    }
    if path_and_query.starts_with("/product?") {
        return reply(200, &[], &fixture("docs/keepa-product.json"));
    }
    if path_and_query.starts_with("/v1/products(") {
        return reply(200, &[], &fixture("docs/bestbuy-products.json"));
    }
    reply(404, &[], "no such path")
}

/// The path and query of a URL.
pub fn path_and_query(url: &str) -> &str {
    let after = url.find("://").map_or(0, |i| i + 3);
    url[after..].find('/').map_or("", |i| &url[after + i..])
}

// ---------------------------------------------------------------- in-process transport

type Script = dyn Fn(&HttpRequest) -> Result<RawReply, TransportError> + Send + Sync;

/// Answers in process (no socket), so paused-time tests stay exact. Counts
/// and keeps every request.
pub struct Scripted {
    script: Box<Script>,
    seen: Mutex<Vec<String>>,
}

impl Scripted {
    pub fn new(
        script: impl Fn(&HttpRequest) -> Result<RawReply, TransportError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            script: Box::new(script),
            seen: Mutex::new(Vec::new()),
        })
    }

    /// Serves [`fixture_reply`].
    pub fn fixtures() -> Arc<Self> {
        Self::new(|req| Ok(fixture_reply(path_and_query(&req.url))))
    }

    pub fn calls(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    pub fn urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for Scripted {
    fn send<'a>(&'a self, req: &'a HttpRequest) -> TransportFuture<'a> {
        self.seen.lock().unwrap().push(req.url.clone());
        let result = (self.script)(req);
        Box::pin(async move { result })
    }
}

// ---------------------------------------------------------------- fake upstream on a socket

pub enum Behaviour {
    Reply(RawReply),
    /// A reply whose body is bytes, such as a compressed one.
    Bytes {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Never answers.
    Stall,
}

/// `data` as one gzip member.
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// `r` with its body gzipped and `Content-Encoding: gzip`, whatever the
/// request asked for.
pub fn gzipped(r: RawReply) -> Behaviour {
    let mut headers = r.headers;
    headers.push(("Content-Encoding".to_owned(), "gzip".to_owned()));
    Behaviour::Bytes {
        status: r.status,
        body: gzip(r.body.as_bytes()),
        headers,
    }
}

/// A small axum server on `127.0.0.1:0`.
pub struct FakeUpstream {
    pub base: String,
    hits: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<String>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl FakeUpstream {
    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    /// Paths and queries received, in order.
    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// Each request's `Accept-Encoding` (`none` when absent), in order.
    pub fn accept_encodings(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// `resp` with the given headers that the relay reads. Recorded headers that
/// described the original transfer (length, chunking) are left out.
fn with_headers(mut resp: Response<Body>, headers: Vec<(String, String)>) -> Response<Body> {
    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        if lower.starts_with("x-ratelimit")
            || [
                "retry-after",
                "content-type",
                "content-encoding",
                "location",
            ]
            .contains(&lower.as_str())
        {
            resp.headers_mut()
                .insert::<HeaderName>(lower.parse().unwrap(), v.parse().unwrap());
        }
    }
    resp
}

/// Starts a fake whose answer to each request is `behave(path_and_query)`.
pub async fn fake_upstream(
    behave: impl Fn(&str) -> Behaviour + Send + Sync + 'static,
) -> FakeUpstream {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let behave = Arc::new(behave);
    let (h, s, a) = (hits.clone(), seen.clone(), asked.clone());
    let app = Router::new().fallback(move |req: Request| {
        let (behave, hits, seen, asked) = (behave.clone(), h.clone(), s.clone(), a.clone());
        async move {
            let pq = req
                .uri()
                .path_and_query()
                .map(|p| p.as_str().to_owned())
                .unwrap_or_default();
            hits.fetch_add(1, Ordering::SeqCst);
            seen.lock().unwrap().push(pq.clone());
            let encoding = req
                .headers()
                .get("accept-encoding")
                .map_or("none", |v| v.to_str().unwrap());
            asked.lock().unwrap().push(encoding.to_owned());
            match behave(&pq) {
                Behaviour::Reply(r) => with_headers(
                    (StatusCode::from_u16(r.status).unwrap(), r.body).into_response(),
                    r.headers,
                ),
                Behaviour::Bytes {
                    status,
                    headers,
                    body,
                } => with_headers(
                    (StatusCode::from_u16(status).unwrap(), body).into_response(),
                    headers,
                ),
                Behaviour::Stall => std::future::pending::<Response<Body>>().await,
            }
        }
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    FakeUpstream {
        base,
        hits,
        seen,
        asked,
    }
}

/// A fake that answers every request with `status`, `headers` and the
/// bytes `body`.
pub async fn fake_bytes(status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> FakeUpstream {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    fake_upstream(move |_| Behaviour::Bytes {
        status,
        headers: headers.clone(),
        body: body.clone(),
    })
    .await
}

/// A fake that answers every request with `status`, `headers` and `body`.
pub async fn fake_replying(status: u16, headers: &[(&str, &str)], body: &str) -> FakeUpstream {
    let r = reply(status, headers, body);
    fake_upstream(move |_| Behaviour::Reply(r.clone())).await
}

/// A loopback base URL with nothing listening.
pub async fn closed_port() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{addr}")
}

// ---------------------------------------------------------------- requests

/// `GET path` from the test origin with device A's token.
pub fn get(path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method("GET")
        .uri(path)
        .header("origin", ORIGIN)
        .header("authorization", format!("Bearer {}", device_a().token))
}

/// A reply read whole.
pub struct Got {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    pub fn relay(&self) -> RelayReply {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {} {}", self.status, self.body))
    }

    pub fn error(&self) -> ErrorBody {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {} {}", self.status, self.body))
    }

    /// Asserts an error reply: status, JSON code and `Retry-After`.
    #[track_caller]
    pub fn assert_error(&self, status: u16, code: &str, retry_after: Option<&str>) {
        assert_eq!(self.status.as_u16(), status, "{}", self.body);
        assert_eq!(self.error().code, code, "{}", self.body);
        assert_eq!(self.header("retry-after"), retry_after, "{}", self.body);
        assert_eq!(self.header("content-type"), Some("application/json"));
    }
}

pub async fn send(app: &Router, req: axum::http::request::Builder) -> Got {
    send_req(app, req.body(Body::empty()).unwrap()).await
}

pub async fn send_req(app: &Router, req: Request) -> Got {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    Got {
        status,
        headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// `GET /v1/<source path>?gtin=<gtin>` with device A's token.
pub async fn lookup(app: &Router, path: &str, gtin: &Gtin14) -> Got {
    send(app, get(&format!("{path}?gtin={gtin}"))).await
}

pub const UPCITEMDB: &str = "/v1/upcitemdb/lookup";
pub const KEEPA: &str = "/v1/keepa/product";
pub const BESTBUY: &str = "/v1/bestbuy/product";
pub const SOURCES: [&str; 3] = [UPCITEMDB, KEEPA, BESTBUY];
