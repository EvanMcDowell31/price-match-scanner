use pms_core::{Cents, IdentityBasis, Seller, SourceId};
use pms_sources::SourceError;
use pms_sources::serper::{ORIGIN, parse, shopping_request};

use crate::support::*;

#[test]
fn request_is_pinned() {
    let req = shopping_request("KEY", &nutella(), Some("Sony"), Some("WH-1000XM5")).unwrap();
    assert_eq!(req.method, pms_sources::Method::Post);
    assert_eq!(req.url, "https://google.serper.dev/shopping");
    assert_eq!(req.url, format!("{ORIGIN}/shopping"));
    assert_eq!(
        req.headers,
        headers(&[("X-API-KEY", "KEY"), ("Content-Type", "application/json")])
    );
    assert_eq!(
        req.body.as_deref(),
        Some(r#"{"q":"Sony WH-1000XM5","gl":"us"}"#)
    );
}

#[test]
fn query_falls_back_to_the_gtin12_and_is_json_escaped() {
    let req = shopping_request("KEY", &nutella(), None, None).unwrap();
    assert_eq!(
        req.body.as_deref(),
        Some(r#"{"q":"009800895007","gl":"us"}"#)
    );
    let req = shopping_request("KEY", &nutella(), Some("Five\" Star"), Some("A\\B")).unwrap();
    let body: serde_json::Value = serde_json::from_str(req.body.as_deref().unwrap()).unwrap();
    assert_eq!(body["q"], "Five\" Star A\\B");
    assert!(shopping_request("KEY", &case_pack(), None, None).is_none());
}

#[test]
fn sample_parses_into_unclaimed_fuzzy_offers_seen_now() {
    let reply = parse(
        &nutella(),
        now(),
        200,
        &no_headers(),
        &fixture("docs/serper-shopping.json"),
    )
    .unwrap();
    assert!(reply.found && reply.product.is_none());
    assert_eq!(reply.source, SourceId::Serper);
    assert_eq!(reply.attribution, "via Serper");
    assert_eq!(reply.offers.len(), 4);
    let nike = &reply.offers[0];
    assert_eq!(nike.merchant_name.as_deref(), Some("Nike"));
    assert_eq!(nike.price, Cents(10_497));
    assert_eq!(nike.shipping, Some(Cents(800)));
    assert_eq!(nike.observed_at, now());
    assert_eq!(nike.identity, IdentityBasis::Fuzzy);
    assert!(
        nike.url
            .as_deref()
            .unwrap()
            .ends_with("?nikemt=true&srsltid=EXAMPLE"),
        "kept raw"
    );
    assert_eq!(
        reply.offers[1].merchant_name.as_deref(),
        Some("DICK'S Sporting Goods")
    );
    assert_eq!(reply.offers[1].shipping, Some(Cents(0)));
    assert_eq!(reply.offers[2].price, Cents(110_500), "thousands separator");
    // "- Seller" is Google's label, but the source doesn't say marketplace in a field: never claimed.
    assert_eq!(
        reply.offers[3].merchant_name.as_deref(),
        Some("Amazon.com - Seller")
    );
    assert_eq!(reply.offers[3].seller, Seller::Unknown);
}

#[test]
fn items_without_a_readable_price_are_skipped() {
    let body = r#"{"shopping":[{"source":"A","price":"Call for price"},{"source":"B","price":"$5.50"},{"source":"C"}]}"#;
    let reply = parse(&nutella(), now(), 200, &no_headers(), body).unwrap();
    assert_eq!(reply.offers.len(), 1);
    assert_eq!(reply.offers[0].price, Cents(550));
}

#[test]
fn error_table() {
    let no_credits = r#"{"message":"Not enough credits","statusCode":400}"#;
    let rows = vec![
        row(
            200,
            r#"{"shopping":[{"source":"A","price":"$1.00"}]}"#,
            Ok(()),
        ),
        row(200, r#"{"searchParameters":{}}"#, Ok(())),
        row(200, r#"{"shopping":[]}"#, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "oops", Err(SourceError::BadPayload(String::new()))),
        row(
            403,
            r#"{"message":"Unauthorized.","statusCode":403}"#,
            Err(SourceError::AuthFailed),
        ),
        row(401, "", Err(SourceError::AuthFailed)),
        row(400, no_credits, Err(SourceError::QuotaExhausted)),
        row(
            400,
            r#"{"message":"Bad request"}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        row(404, "", Err(SourceError::NotFound)),
        row(500, "", Err(SourceError::Unavailable)),
    ];
    check_table("serper", rows, |s, h, b| parse(&nutella(), now(), s, h, b));
}
