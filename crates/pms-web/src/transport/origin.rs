//! Key-origin binding (docs/PLAN.md A2, 1.5): a request may only go to the
//! fixed origin of the source it is for. The URL is parsed first, then its
//! scheme, host and port are compared; text comparison of URLs is never used.
//!
//! Nothing here logs or prints a URL: a refusal says which rule failed, not
//! what the request held.

use pms_core::SourceId;
use pms_sources::{HttpRequest, off, open_prices, searchapi, serper, upcitemdb};

use super::Purpose;

/// Why a request was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The browser never sends this source's requests itself (Keepa and Best
    /// Buy go through the relay; typed prices go nowhere).
    #[error("this source has no browser origin")]
    NoBrowserOrigin,
    /// The request's URL does not parse as an allowed origin.
    #[error("the request URL is not an allowed https URL")]
    BadUrl,
    /// The relay origin the caller gave is not an allowed origin.
    #[error("the relay origin is not an allowed origin")]
    BadRelayOrigin,
    /// The URL's origin is not the origin fixed for the source.
    #[error("the request is for another origin than its source's")]
    WrongOrigin,
    /// A request to the relay carries something that looks like a provider key.
    #[error("a relay request must not carry a provider key")]
    ProviderKeyToRelay,
}

/// Whether `http://127.0.0.1:<port>` counts as a relay origin: test builds only.
const LOCAL_RELAY: bool = cfg!(any(test, feature = "test-clock"));

/// A parsed origin: scheme, lower-case host and port, default ports filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Origin {
    https: bool,
    host: String,
    port: u16,
}

/// The origin of an absolute URL, or `None` when it is not one this app may
/// talk to: `https` only (and, when `allow_local`, `http://127.0.0.1:<port>`),
/// a plain host name, no user info, no control or space characters, no
/// backslash, no percent-escapes in the authority.
fn parse(url: &str, allow_local: bool) -> Option<Origin> {
    if url
        .bytes()
        .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\' || !b.is_ascii())
    {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let https = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" if allow_local => false,
        _ => return None,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains(['@', '%', '[', ']']) {
        return None;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => {
            if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (host, Some(port.parse::<u16>().ok().filter(|p| *p != 0)?))
        }
        None => (authority, None),
    };
    let host = host.to_ascii_lowercase();
    let plain = !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if !plain {
        return None;
    }
    if !https && (host != "127.0.0.1" || port.is_none()) {
        return None;
    }
    Some(Origin {
        https,
        host,
        port: port.unwrap_or(443),
    })
}

/// The fixed origin of a source the browser calls directly.
pub fn source_origin(source: SourceId) -> Option<&'static str> {
    match source {
        SourceId::OpenFoodFacts => Some(off::Database::Food.origin()),
        SourceId::OpenProductsFacts => Some(off::Database::Products.origin()),
        SourceId::OpenBeautyFacts => Some(off::Database::Beauty.origin()),
        SourceId::OpenPrices => Some(open_prices::ORIGIN),
        SourceId::UpcItemDb => Some(upcitemdb::ORIGIN),
        SourceId::SearchApi => Some(searchapi::ORIGIN),
        SourceId::Serper => Some(serper::ORIGIN),
        SourceId::Keepa | SourceId::BestBuy | SourceId::Typed => None,
    }
}

/// Query names and headers that carry a provider's key in some source's API.
const KEY_QUERY_NAMES: [&str; 6] = [
    "key",
    "api_key",
    "apikey",
    "user_key",
    "key_type",
    "access_key",
];
const KEY_HEADER_NAMES: [&str; 5] = ["x-api-key", "api-key", "apikey", "user_key", "key_type"];

/// Whether a request looks like it carries a provider key: a key-like query
/// parameter in the URL, or a key-like header. The relay's own
/// `Authorization: Bearer <token>` is not one.
fn carries_provider_key(request: &HttpRequest) -> bool {
    let query = request
        .url
        .split_once('?')
        .map_or("", |(_, query)| query.split('#').next().unwrap_or(""));
    let in_query = query.split('&').any(|pair| {
        let name = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
        KEY_QUERY_NAMES.contains(&name.as_str())
    });
    let in_headers = request
        .headers
        .iter()
        .any(|(name, _)| KEY_HEADER_NAMES.contains(&name.to_ascii_lowercase().as_str()));
    in_query || in_headers
}

/// Checks `request` against `purpose`; `Ok` means it may be sent.
pub fn check(request: &HttpRequest, purpose: &Purpose) -> Result<(), Refusal> {
    check_with(request, purpose, LOCAL_RELAY)
}

fn check_with(request: &HttpRequest, purpose: &Purpose, allow_local: bool) -> Result<(), Refusal> {
    match purpose {
        Purpose::Source(source) => {
            let fixed = source_origin(*source).ok_or(Refusal::NoBrowserOrigin)?;
            let want = parse(fixed, false).ok_or(Refusal::NoBrowserOrigin)?;
            let got = parse(&request.url, false).ok_or(Refusal::BadUrl)?;
            if got == want {
                Ok(())
            } else {
                Err(Refusal::WrongOrigin)
            }
        }
        Purpose::Relay { origin } => {
            let want = parse(origin, allow_local).ok_or(Refusal::BadRelayOrigin)?;
            let got = parse(&request.url, allow_local).ok_or(Refusal::BadUrl)?;
            if got != want {
                return Err(Refusal::WrongOrigin);
            }
            if carries_provider_key(request) {
                return Err(Refusal::ProviderKeyToRelay);
            }
            Ok(())
        }
    }
}

/// The host a request's budget is counted against, from its parsed URL.
pub(super) fn host_of(url: &str) -> Option<String> {
    parse(url, LOCAL_RELAY).map(|origin| origin.host)
}

#[cfg(test)]
mod tests {
    use pms_sources::Method;

    use super::*;

    fn get(url: &str) -> HttpRequest {
        HttpRequest {
            method: Method::Get,
            url: url.to_owned(),
            headers: Vec::new(),
            body: None,
        }
    }

    fn source(id: SourceId) -> Purpose {
        Purpose::Source(id)
    }

    fn relay(origin: &str) -> Purpose {
        Purpose::Relay {
            origin: origin.to_owned(),
        }
    }

    #[test]
    fn a_request_to_its_own_origin_goes() {
        let purpose = source(SourceId::UpcItemDb);
        for url in [
            "https://api.upcitemdb.com/prod/v1/lookup?upc=1",
            "https://api.upcitemdb.com",
            "https://API.UpcItemDb.com/x",
            "https://api.upcitemdb.com:443/x",
            "HTTPS://api.upcitemdb.com/x#frag",
        ] {
            assert_eq!(check(&get(url), &purpose), Ok(()), "{url}");
        }
    }

    #[test]
    fn every_other_origin_is_refused() {
        let purpose = source(SourceId::UpcItemDb);
        for url in [
            "https://api.upcitemdb.com.evil.test/x",
            "https://evil.test/https://api.upcitemdb.com/",
            "https://evil.test/?u=https://api.upcitemdb.com",
            "https://api.upcitemdb.com@evil.test/x",
            "https://evil.test@api.upcitemdb.com/x",
            "https://user:pw@api.upcitemdb.com/x",
            "https://api.upcitemdb.com:8443/x",
            "https://api.upcitemdb.com./x",
            "https://api.upcitemdb.com%2eevil.test/x",
            "https://api.upcitemdb.com\\@evil.test/x",
            "https://api.upcitemdb.com\t.evil.test/x",
            "https://api.upcitemdb.com /x",
            "http://api.upcitemdb.com/x",
            "//api.upcitemdb.com/x",
            "/prod/v1/lookup",
            "ftp://api.upcitemdb.com/x",
            "javascript://api.upcitemdb.com/%0aalert(1)",
            "https://api.upcitemdb.com:/x",
            "https://api.upcitemdb.com:0/x",
            "https://[::1]/x",
            "https://api.upcitemdb.cоm/x",
            "",
        ] {
            assert!(check(&get(url), &purpose).is_err(), "{url:?}");
        }
        assert_eq!(
            check(&get("https://google.serper.dev/shopping"), &purpose),
            Err(Refusal::WrongOrigin)
        );
    }

    #[test]
    fn sources_without_a_browser_origin_are_never_sent() {
        for id in [SourceId::Keepa, SourceId::BestBuy, SourceId::Typed] {
            assert_eq!(
                check(&get("https://api.keepa.com/product"), &source(id)),
                Err(Refusal::NoBrowserOrigin)
            );
        }
    }

    #[test]
    fn every_browser_source_has_a_parsable_https_origin() {
        for id in [
            SourceId::OpenFoodFacts,
            SourceId::OpenProductsFacts,
            SourceId::OpenBeautyFacts,
            SourceId::OpenPrices,
            SourceId::UpcItemDb,
            SourceId::SearchApi,
            SourceId::Serper,
        ] {
            let origin = source_origin(id).unwrap();
            let parsed = parse(origin, false).unwrap();
            assert!(parsed.https && parsed.port == 443, "{origin}");
            assert_eq!(check(&get(&format!("{origin}/x")), &source(id)), Ok(()));
        }
    }

    #[test]
    fn the_relay_origin_is_the_one_the_caller_gives() {
        let purpose = relay("https://relay.example.test");
        assert_eq!(
            check(
                &get("https://relay.example.test/v1/keepa/product?gtin=1"),
                &purpose
            ),
            Ok(())
        );
        assert_eq!(
            check(&get("https://relay.example.test:443/v1/x"), &purpose),
            Ok(())
        );
        for url in [
            "https://other.example.test/v1/x",
            "https://relay.example.test.evil.test/v1/x",
            "https://relay.example.test@evil.test/v1/x",
            "http://relay.example.test/v1/x",
            "https://api.keepa.com/product",
        ] {
            assert!(check(&get(url), &purpose).is_err(), "{url}");
        }
        for origin in [
            "",
            "relay.example.test",
            "http://relay.example.test",
            "https://@x",
        ] {
            assert_eq!(
                check(&get("https://relay.example.test/x"), &relay(origin)),
                Err(Refusal::BadRelayOrigin),
                "{origin:?}"
            );
        }
    }

    #[test]
    fn plain_http_is_only_for_a_local_relay_in_test_builds() {
        let purpose = relay("http://127.0.0.1:4010");
        let request = get("http://127.0.0.1:4010/v1/x");
        assert_eq!(check_with(&request, &purpose, true), Ok(()));
        assert_eq!(
            check_with(&request, &purpose, false),
            Err(Refusal::BadRelayOrigin)
        );
        for origin in [
            "http://127.0.0.1",
            "http://localhost:4010",
            "http://192.168.0.2:4010",
            "http://127.0.0.2:4010",
        ] {
            assert_eq!(
                check_with(&get(&format!("{origin}/x")), &relay(origin), true),
                Err(Refusal::BadRelayOrigin),
                "{origin}"
            );
        }
        // Another port is another origin.
        assert_eq!(
            check_with(&get("http://127.0.0.1:4011/v1/x"), &purpose, true),
            Err(Refusal::WrongOrigin)
        );
        // A provider's origin never takes plain http.
        assert!(
            check_with(
                &get("http://127.0.0.1:4010/x"),
                &source(SourceId::Serper),
                true
            )
            .is_err()
        );
    }

    #[test]
    fn a_relay_request_carries_no_provider_key() {
        let purpose = relay("https://relay.example.test");
        let mut bearer = get("https://relay.example.test/v1/keepa/product?gtin=00012345678905");
        bearer.headers = vec![("Authorization".to_owned(), "Bearer device-token".to_owned())];
        assert_eq!(check(&bearer, &purpose), Ok(()));
        for url in [
            "https://relay.example.test/v1/x?gtin=1&api_key=k",
            "https://relay.example.test/v1/x?apiKey=k",
            "https://relay.example.test/v1/x?KEY=k",
            "https://relay.example.test/v1/x?user_key=k",
        ] {
            assert_eq!(
                check(&get(url), &purpose),
                Err(Refusal::ProviderKeyToRelay),
                "{url}"
            );
        }
        for header in ["X-API-KEY", "user_key", "key_type", "apikey"] {
            let mut request = get("https://relay.example.test/v1/x");
            request.headers = vec![(header.to_owned(), "k".to_owned())];
            assert_eq!(
                check(&request, &purpose),
                Err(Refusal::ProviderKeyToRelay),
                "{header}"
            );
        }
    }
}
