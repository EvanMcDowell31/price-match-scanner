//! Calls out: the host allowlist, and the transport that sends a source's
//! request. Request URLs can hold a key, so nothing here logs or returns one.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use pms_sources::{HttpRequest, Method};
use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, HeaderMap, HeaderValue};

/// The only hosts the relay calls (docs/PLAN.md 6.1), over `https`.
pub const ALLOWED_HOSTS: [&str; 3] = ["api.keepa.com", "api.bestbuy.com", "api.upcitemdb.com"];

/// An upstream call's limit, connect to last byte.
pub const TIMEOUT: Duration = Duration::from_secs(8);

/// The largest upstream body read.
pub const MAX_BODY: usize = 4 << 20;

/// Whether the relay may send a request to `url`: `https://` to an
/// allowlisted host on the default port, or `127.0.0.1` with a port, the
/// loopback fakes that tests start. No user info, nothing else.
pub fn allowed(url: &str) -> bool {
    let (https, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (None, Some(rest)) => (false, rest),
        (None, None) => return false,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains(['@', '\\', '%']) {
        return false;
    }
    if let Some(port) = authority.strip_prefix("127.0.0.1:") {
        return !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit());
    }
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    https && ALLOWED_HOSTS.contains(&host)
}

/// `rustls` needs a process-wide crypto provider before any client is built.
/// Installing twice is harmless.
pub fn install_crypto_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// What an upstream answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawReply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Why no reply came back. No variant carries the URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("the host is not on the outbound allowlist")]
    NotAllowed,
    #[error("no reply within the time limit")]
    Timeout,
    #[error("could not connect (refused, DNS or TLS)")]
    Connect,
    #[error("the reply body is over the size limit")]
    TooLarge,
    #[error("the reply body is compressed, which this build cannot decode")]
    Encoded,
    #[error("the request failed")]
    Failed,
}

pub type TransportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<RawReply, TransportError>> + Send + 'a>>;

/// Sends a source's request. The relay uses [`HttpTransport`]; tests can
/// answer in process.
pub trait Transport: Send + Sync {
    fn send<'a>(&'a self, req: &'a HttpRequest) -> TransportFuture<'a>;
}

/// The real transport: reqwest with rustls, no proxy, no redirects, and
/// [`TIMEOUT`] for the whole exchange. reqwest is built without
/// decompression, so it asks for `Accept-Encoding: identity` and refuses a
/// compressed reply instead of handing a parser binary.
pub struct HttpTransport {
    client: reqwest::Client,
}

/// The client could not be built (TLS setup).
#[derive(Debug, thiserror::Error)]
#[error("could not build the HTTP client: {0}")]
pub struct ClientError(String);

impl HttpTransport {
    pub fn new() -> Result<Self, ClientError> {
        install_crypto_provider();
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .user_agent(concat!("pms-relay/", env!("CARGO_PKG_VERSION")))
            .default_headers(HeaderMap::from_iter([(
                ACCEPT_ENCODING,
                HeaderValue::from_static("identity"),
            )]))
            .build()
            .map_err(|e| ClientError(e.without_url().to_string()))?;
        Ok(Self { client })
    }
}

fn classify(e: &reqwest::Error) -> TransportError {
    if e.is_timeout() {
        TransportError::Timeout
    } else if e.is_connect() {
        TransportError::Connect
    } else {
        TransportError::Failed
    }
}

impl Transport for HttpTransport {
    fn send<'a>(&'a self, req: &'a HttpRequest) -> TransportFuture<'a> {
        Box::pin(async move {
            if !allowed(&req.url) {
                return Err(TransportError::NotAllowed);
            }
            let mut builder = match req.method {
                Method::Get => self.client.get(&req.url),
                Method::Post => self.client.post(&req.url),
            };
            for (name, value) in &req.headers {
                builder = builder.header(name, value);
            }
            if let Some(body) = &req.body {
                builder = builder.body(body.clone());
            }
            let mut resp = builder.send().await.map_err(|e| classify(&e))?;
            let status = resp.status().as_u16();
            if resp
                .headers()
                .get_all(CONTENT_ENCODING)
                .iter()
                .any(|v| !v.as_bytes().trim_ascii().eq_ignore_ascii_case(b"identity"))
            {
                return Err(TransportError::Encoded);
            }
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| classify(&e))? {
                if body.len() + chunk.len() > MAX_BODY {
                    return Err(TransportError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(RawReply {
                status,
                headers,
                body: String::from_utf8_lossy(&body).into_owned(),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_is_the_plans() {
        assert_eq!(
            ALLOWED_HOSTS,
            ["api.keepa.com", "api.bestbuy.com", "api.upcitemdb.com"]
        );
        for ok in [
            "https://api.keepa.com/product?key=k&domain=1&code=009800895007",
            "https://api.bestbuy.com/v1/products(upc%20in(1,2))?format=json",
            "https://api.upcitemdb.com/prod/trial/lookup?upc=009800895007",
            "https://api.upcitemdb.com",
            "https://api.keepa.com:443/product",
            "http://127.0.0.1:8080/product",
            "https://127.0.0.1:8443/product",
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            "http://api.keepa.com/product",
            "https://api.keepa.com.evil.example/product",
            "https://evil.example/api.keepa.com",
            "https://api.keepa.com@evil.example/",
            "https://user:pw@api.keepa.com/",
            "https://api.keepa.com\\@evil.example/",
            "https://api.keepa.com:8443/product",
            "https://API.KEEPA.COM/product",
            "https://www.upcitemdb.com/",
            "https://keepa.com/",
            "https://api.searchapi.io/",
            "http://127.0.0.1/",
            "http://127.0.0.1:/",
            "http://127.0.0.2:80/",
            "http://localhost:8080/",
            "ftp://api.keepa.com/",
            "api.keepa.com/product",
            "",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    #[test]
    fn the_timeout_is_8_seconds() {
        assert_eq!(TIMEOUT, Duration::from_secs(8));
    }
}
