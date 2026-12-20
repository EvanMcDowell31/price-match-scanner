//! The relay client (T40): Keepa, Best Buy and the UPCitemdb trial through
//! the relay with this device's token, and the health check Settings shows
//! (docs/PLAN.md 6).
//!
//! The relay is optional: the caller reads its settings (origin and device
//! token) from the store and hands them in as a [`RelayConfig`]; without one,
//! nothing here is called. Every request goes through [`transport::send`]
//! with the relay at that origin as its purpose, so it can reach no other
//! host. The only secret a request carries is the device token, in the
//! `Authorization` header: never a provider key, and never in a URL.

use pms_core::Gtin14;
use pms_sources::relay::{self, Health, RelaySource};
use pms_sources::{HttpRequest, SourceError, SourceReply};
use serde::Deserialize;

use crate::transport::{self, Purpose, Refusal, Reply, SendError};

/// Where the relay is and the token this device uses with it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct RelayConfig {
    /// `https://host[:port]`, with no path.
    pub origin: String,
    /// The device token the relay's owner minted.
    pub token: String,
}

// The token is a secret: never printed.
impl std::fmt::Debug for RelayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayConfig")
            .field("origin", &self.origin)
            .field("token", &"<hidden>")
            .finish()
    }
}

impl RelayConfig {
    /// The origin as the transport binds it: no trailing slash.
    fn origin(&self) -> &str {
        self.origin.trim_end_matches('/')
    }

    fn purpose(&self) -> Purpose {
        Purpose::Relay {
            origin: self.origin().to_owned(),
        }
    }
}

async fn send(config: &RelayConfig, request: &HttpRequest) -> Result<Reply, SendError> {
    // The transport binds a request to the origin's scheme, host and port
    // and ignores a path in it; the endpoints sit at the root, so an origin
    // with a path (`https://host/v1`) can only be a mistake.
    let origin = config.origin();
    let authority_end = origin.find("://").map_or(0, |at| at + 3);
    if origin[authority_end..].contains(['/', '?', '#']) {
        return Err(Refusal::BadRelayOrigin.into());
    }
    transport::send(request, &config.purpose()).await
}

/// Looks `gtin` up at `source` through the relay.
///
/// The relay's error codes come back as `SendError::Source(..)`:
/// a wrong or revoked token is `AuthFailed`; the device's own limit and an
/// upstream's are `RateLimited` (with the wait when the relay gives one);
/// an upstream with no allowance left is `QuotaExhausted`; a relay that
/// can't be read at all is `Blocked`.
pub async fn lookup(
    config: &RelayConfig,
    source: RelaySource,
    gtin: &Gtin14,
) -> Result<SourceReply, SendError> {
    let request = relay::request(config.origin(), &config.token, source, gtin);
    let reply = send(config, &request).await?;
    Ok(relay::parse(
        source,
        reply.status,
        &reply.headers,
        &reply.body,
    )?)
}

/// Asks the relay whether it is up, which version it runs and which sources
/// it has on. Needs no token, and sends none.
///
/// A relay whose origin isn't in the app's CSP (`web/config.toml`'s
/// `relay_origin`) can't be reached by the browser at all: that comes back
/// as `Source(Blocked)`, and [`error_text`] says why.
pub async fn health(config: &RelayConfig) -> Result<Health, SendError> {
    let request = relay::health_request(config.origin());
    let reply = send(config, &request).await?;
    Ok(relay::parse_health(
        reply.status,
        &reply.headers,
        &reply.body,
    )?)
}

/// Plain words for Settings when the relay can't be used.
pub fn error_text(err: &SendError) -> String {
    match err {
        SendError::Offline => "You're offline. The relay can't be reached.".to_owned(),
        SendError::Refused(_) => {
            "The relay's address isn't one this app can use. Check it in Settings.".to_owned()
        }
        SendError::Source(err) => source_text(err),
    }
}

fn source_text(err: &SourceError) -> String {
    match err {
        SourceError::Blocked => "The app couldn't reach the relay: this relay isn't in the app's \
             allowed list; rebuild with its origin. (Or the relay doesn't allow this site.)"
            .to_owned(),
        SourceError::AuthFailed => {
            "The relay didn't accept this device's token. Ask its owner for a new one.".to_owned()
        }
        SourceError::RateLimited {
            retry_after: Some(secs),
        } => format!("The relay is busy. Try again in {secs} seconds."),
        SourceError::RateLimited { retry_after: None } => {
            "The relay is busy. Try again in a minute.".to_owned()
        }
        SourceError::QuotaExhausted => {
            "The relay has used up its allowance for this source today.".to_owned()
        }
        SourceError::Unavailable => "The relay, or a source behind it, isn't answering.".to_owned(),
        SourceError::NotFound | SourceError::BadPayload(_) => {
            "The relay gave an answer this app can't read.".to_owned()
        }
    }
}

/// Test-only hooks, compiled only into `test-clock` builds so the end-to-end
/// tests can drive the client before any screen does. They are not an API:
/// nothing in the app calls them.
///
/// - `window.__pmsTestOnlyRelayHealth(configJson)`
/// - `window.__pmsTestOnlyRelayLookup(configJson, source, gtin)`, where
///   `configJson` is `{"origin":…,"token":…}` and `source` is `upcitemdb`,
///   `keepa` or `bestbuy`.
///
/// Each resolves to a JSON string: `{"health":{…}}`,
/// `{"found":bool,"source":…,"offers":n,"has_product":bool}` or
/// `{"error":class}` (`offline`, `refused`, `unavailable`, `blocked`,
/// `auth_failed`, `quota_exhausted`, `bad_payload`, `not_found`,
/// `rate_limited` with `retry_after`), plus `text` for [`error_text`].
#[cfg(all(feature = "test-clock", target_arch = "wasm32"))]
mod hook {
    use pms_core::Gtin14;
    use pms_sources::SourceError;
    use pms_sources::relay::RelaySource;
    use serde_json::{Value, json};
    use wasm_bindgen::prelude::*;

    use super::{RelayConfig, SendError, error_text};

    fn class(err: &SendError) -> &'static str {
        match err {
            SendError::Offline => "offline",
            SendError::Refused(_) => "refused",
            SendError::Source(err) => match err {
                SourceError::NotFound => "not_found",
                SourceError::RateLimited { .. } => "rate_limited",
                SourceError::Unavailable => "unavailable",
                SourceError::AuthFailed => "auth_failed",
                SourceError::QuotaExhausted => "quota_exhausted",
                SourceError::BadPayload(_) => "bad_payload",
                SourceError::Blocked => "blocked",
            },
        }
    }

    fn failure(err: &SendError) -> Value {
        let retry_after = match err {
            SendError::Source(SourceError::RateLimited { retry_after }) => *retry_after,
            _ => None,
        };
        json!({ "error": class(err), "retry_after": retry_after, "text": error_text(err) })
    }

    fn source(name: &str) -> Option<RelaySource> {
        match name {
            "upcitemdb" => Some(RelaySource::UpcItemDb),
            "keepa" => Some(RelaySource::Keepa),
            "bestbuy" => Some(RelaySource::BestBuy),
            _ => None,
        }
    }

    async fn health(config_json: String) -> Value {
        let Ok(config) = serde_json::from_str::<RelayConfig>(&config_json) else {
            return json!({ "error": "bad_input" });
        };
        match super::health(&config).await {
            Ok(health) => json!({ "health": health }),
            Err(err) => failure(&err),
        }
    }

    async fn lookup(config_json: String, source_name: String, gtin: String) -> Value {
        let (Ok(config), Some(source), Ok(gtin)) = (
            serde_json::from_str::<RelayConfig>(&config_json),
            source(&source_name),
            Gtin14::parse(&gtin),
        ) else {
            return json!({ "error": "bad_input" });
        };
        match super::lookup(&config, source, &gtin).await {
            Ok(reply) => json!({
                "found": reply.found,
                "source": source_name,
                "offers": reply.offers.len(),
                "has_product": reply.product.is_some(),
            }),
            Err(err) => failure(&err),
        }
    }

    /// Runs when the module loads, next to the app's own `start` and the
    /// transport's hook.
    #[wasm_bindgen(start)]
    fn install_relay_test_hook() {
        let Some(window) = web_sys::window() else {
            return;
        };
        let health_hook = Closure::<dyn Fn(String) -> js_sys::Promise>::new(|config_json| {
            wasm_bindgen_futures::future_to_promise(async move {
                Ok(JsValue::from_str(&health(config_json).await.to_string()))
            })
        });
        let lookup_hook = Closure::<dyn Fn(String, String, String) -> js_sys::Promise>::new(
            |config, src, gtin| {
                wasm_bindgen_futures::future_to_promise(async move {
                    Ok(JsValue::from_str(
                        &lookup(config, src, gtin).await.to_string(),
                    ))
                })
            },
        );
        // Set once for the page's life.
        let _ = js_sys::Reflect::set(
            &window,
            &"__pmsTestOnlyRelayHealth".into(),
            health_hook.as_ref(),
        );
        let _ = js_sys::Reflect::set(
            &window,
            &"__pmsTestOnlyRelayLookup".into(),
            lookup_hook.as_ref(),
        );
        health_hook.forget();
        lookup_hook.forget();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Refusal;

    fn config(origin: &str) -> RelayConfig {
        RelayConfig {
            origin: origin.to_owned(),
            token: "SENTINEL-TOKEN-123".to_owned(),
        }
    }

    #[test]
    fn debug_hides_the_token() {
        let text = format!("{:?}", config("https://relay.example.net"));
        assert!(text.contains("relay.example.net"), "{text}");
        assert!(!text.contains("SENTINEL"), "{text}");
    }

    #[test]
    fn requests_pass_the_transports_binding_with_only_the_token() {
        let gtin = Gtin14::parse("00009800895007").unwrap();
        for origin in ["https://relay.example.net", "https://relay.example.net/"] {
            let cfg = config(origin);
            for source in [
                RelaySource::UpcItemDb,
                RelaySource::Keepa,
                RelaySource::BestBuy,
            ] {
                let req = relay::request(cfg.origin(), &cfg.token, source, &gtin);
                assert_eq!(transport::origin::check(&req, &cfg.purpose()), Ok(()));
                assert!(!req.url.contains("SENTINEL"), "the token is never in a URL");
                assert_eq!(
                    req.headers,
                    [(
                        "Authorization".to_owned(),
                        "Bearer SENTINEL-TOKEN-123".to_owned()
                    )]
                );
            }
            let req = relay::health_request(cfg.origin());
            assert_eq!(transport::origin::check(&req, &cfg.purpose()), Ok(()));
            assert!(req.headers.is_empty());
        }
    }

    #[test]
    fn another_relays_origin_is_refused() {
        let gtin = Gtin14::parse("00009800895007").unwrap();
        let cfg = config("https://relay.example.net");
        let req = relay::request(
            "https://elsewhere.example.net",
            &cfg.token,
            RelaySource::Keepa,
            &gtin,
        );
        assert_eq!(
            transport::origin::check(&req, &cfg.purpose()),
            Err(Refusal::WrongOrigin)
        );
    }

    #[test]
    fn native_builds_have_no_network() {
        // After the checks, the transport answers `Unavailable` natively;
        // a bad origin is refused first.
        let gtin = Gtin14::parse("00009800895007").unwrap();
        let ok = futures::executor::block_on(lookup(
            &config("https://relay.example.net"),
            RelaySource::Keepa,
            &gtin,
        ));
        assert_eq!(ok.unwrap_err(), SendError::Source(SourceError::Unavailable));
        for bad in [
            "http://relay.example.net",
            "https://relay.example.net/v1",
            "https://relay.example.net/v1/",
            "https://relay.example.net?x=1",
        ] {
            let got = futures::executor::block_on(health(&config(bad)));
            assert!(matches!(got, Err(SendError::Refused(_))), "{bad}: {got:?}");
        }
    }

    #[test]
    fn errors_have_plain_words() {
        assert!(
            error_text(&SendError::Source(SourceError::Blocked))
                .contains("this relay isn't in the app's allowed list; rebuild with its origin")
        );
        assert!(error_text(&SendError::Offline).contains("offline"));
        assert!(
            error_text(&SendError::Source(SourceError::RateLimited {
                retry_after: Some(17)
            }))
            .contains("17 seconds")
        );
        for err in [
            SendError::Offline,
            SendError::Source(SourceError::AuthFailed),
            SendError::Source(SourceError::QuotaExhausted),
            SendError::Source(SourceError::Unavailable),
            SendError::Source(SourceError::NotFound),
        ] {
            let text = error_text(&err).to_lowercase();
            for banned in ["cheapest", "lowest", "guarantee", "best price"] {
                assert!(!text.contains(banned), "{text}");
            }
        }
    }
}
