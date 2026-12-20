//! Calls out: the host allowlist, and the transport that sends a source's
//! request. Request URLs can hold a key, so nothing here logs or returns one.

use std::future::Future;
use std::io::Read;
use std::pin::Pin;
use std::time::Duration;

use flate2::read::GzDecoder;
use pms_sources::{HttpRequest, Method};
use reqwest::header::{ACCEPT_ENCODING, HeaderMap, HeaderValue};

/// The only hosts the relay calls (docs/PLAN.md 6.1), over `https`.
pub const ALLOWED_HOSTS: [&str; 3] = ["api.keepa.com", "api.bestbuy.com", "api.upcitemdb.com"];

/// An upstream call's limit, connect to last byte.
pub const TIMEOUT: Duration = Duration::from_secs(8);

/// The largest upstream body read, before and after decoding.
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
    #[error("the reply body's content coding is unsupported or corrupt")]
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
/// decompression, so this asks for `Accept-Encoding: gzip` and inflates gzip
/// itself (Keepa may send gzip whatever is asked); see [`decode_body`].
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
                HeaderValue::from_static("gzip"),
            )]))
            .build()
            .map_err(|e| ClientError(e.without_url().to_string()))?;
        Ok(Self { client })
    }
}

/// Undoes a reply's content coding, by its `Content-Encoding` headers.
/// None, or only `identity`, passes the body through. One `gzip` (or
/// `x-gzip`) is inflated to at most [`MAX_BODY`] bytes, and the two headers
/// that described the compressed body are dropped. Any other coding, more
/// than one, or a corrupt gzip is [`TransportError::Encoded`]. An empty body
/// passes through whatever the headers say, so an empty error reply keeps
/// its status's row in docs/PLAN.md 6.2.
pub fn decode_body(
    headers: &mut Vec<(String, String)>,
    body: Vec<u8>,
) -> Result<Vec<u8>, TransportError> {
    if body.is_empty() {
        return Ok(body);
    }
    let mut gzip = 0;
    for (_, value) in headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-encoding"))
    {
        for coding in value.split(',').map(str::trim).filter(|c| !c.is_empty()) {
            match coding.to_ascii_lowercase().as_str() {
                "identity" => {}
                "gzip" | "x-gzip" => gzip += 1,
                _ => return Err(TransportError::Encoded),
            }
        }
    }
    match gzip {
        0 => Ok(body),
        1 => {
            let body = gunzip(&body)?;
            headers.retain(|(name, _)| {
                !name.eq_ignore_ascii_case("content-encoding")
                    && !name.eq_ignore_ascii_case("content-length")
            });
            Ok(body)
        }
        _ => Err(TransportError::Encoded),
    }
}

/// Inflates one gzip member, reading at most one byte past [`MAX_BODY`] so a
/// small body can't grow past the cap.
fn gunzip(body: &[u8]) -> Result<Vec<u8>, TransportError> {
    let mut out = Vec::new();
    GzDecoder::new(body)
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| TransportError::Encoded)?;
    if out.len() > MAX_BODY {
        return Err(TransportError::TooLarge);
    }
    Ok(out)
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
            let mut headers = resp
                .headers()
                .iter()
                .map(|(k, v)| {
                    let v = String::from_utf8_lossy(v.as_bytes()).into_owned();
                    (k.as_str().to_owned(), v)
                })
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| classify(&e))? {
                if body.len() + chunk.len() > MAX_BODY {
                    return Err(TransportError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            let body = decode_body(&mut headers, body)?;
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

    fn gzip(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    struct Decoded {
        headers: Vec<(String, String)>,
        body: Result<Vec<u8>, TransportError>,
    }

    fn with_coding(codings: &[&str], body: &[u8]) -> Decoded {
        let mut headers: Vec<(String, String)> = codings
            .iter()
            .map(|c| ("content-encoding".to_owned(), (*c).to_owned()))
            .collect();
        headers.push(("content-length".to_owned(), body.len().to_string()));
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
        let body = decode_body(&mut headers, body.to_vec());
        Decoded { headers, body }
    }

    #[test]
    fn plain_bodies_pass_through() {
        for codings in [&[][..], &["identity"], &["IDENTITY"], &[" identity , "]] {
            let got = with_coding(codings, b"\x1f\x8b not touched");
            assert_eq!(got.body.unwrap(), b"\x1f\x8b not touched", "{codings:?}");
            assert_eq!(got.headers.len(), codings.len() + 2, "{codings:?}");
        }
    }

    #[test]
    fn gzip_is_inflated() {
        let body = gzip(br#"{"products":[]}"#);
        for codings in [
            &["gzip"][..],
            &["GZIP"],
            &["x-gzip"],
            &[" gzip "],
            &["identity, gzip"],
            &["identity", "gzip"],
        ] {
            let got = with_coding(codings, &body);
            assert_eq!(got.body.unwrap(), br#"{"products":[]}"#, "{codings:?}");
            // The body is no longer the one these described.
            assert_eq!(
                got.headers,
                [("content-type".to_owned(), "application/json".to_owned())],
                "{codings:?}"
            );
        }
    }

    #[test]
    fn other_codings_and_corrupt_gzip_are_refused() {
        let body = gzip(br#"{"products":[]}"#);
        for codings in [
            &["br"][..],
            &["deflate"],
            &["zstd"],
            &["compress"],
            &["gzip, br"],
            &["br, gzip"],
            &["gzip, gzip"],
            &["gzip", "gzip"],
        ] {
            assert_eq!(
                with_coding(codings, &body).body,
                Err(TransportError::Encoded),
                "{codings:?}"
            );
        }
        let mut bad_crc = body.clone();
        let crc = bad_crc.len() - 8;
        bad_crc[crc] ^= 0xff;
        let mut bad_size = body.clone();
        let size = bad_size.len() - 1;
        bad_size[size] ^= 0x01;
        for corrupt in [
            bad_crc,
            bad_size,
            body[..body.len() / 2].to_vec(),
            body[..5].to_vec(),
            br#"{"products":[]}"#.to_vec(),
        ] {
            assert_eq!(
                with_coding(&["gzip"], &corrupt).body,
                Err(TransportError::Encoded)
            );
        }
    }

    #[test]
    fn an_empty_body_passes_whatever_the_coding() {
        for codings in [&["gzip"][..], &["br"], &["gzip, gzip"]] {
            assert_eq!(
                with_coding(codings, b"").body,
                Ok(Vec::new()),
                "{codings:?}"
            );
        }
    }

    #[test]
    fn the_cap_applies_after_inflating() {
        let at_cap = gzip(&vec![b'x'; MAX_BODY]);
        assert!(at_cap.len() < 64 << 10);
        assert_eq!(
            with_coding(&["gzip"], &at_cap).body.unwrap().len(),
            MAX_BODY
        );
        let over = gzip(&vec![b'x'; MAX_BODY + 1]);
        assert_eq!(
            with_coding(&["gzip"], &over).body,
            Err(TransportError::TooLarge)
        );
    }
}
