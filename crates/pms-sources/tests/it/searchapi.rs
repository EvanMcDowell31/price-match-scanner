use pms_core::{
    Cents, DealKind, IdentityBasis, InStock, OfferChannel, ProductField, Seller, SourceId,
};
use pms_sources::SourceError;
use pms_sources::searchapi::{kroger_request, parse_kroger, parse_shopping, shopping_request};

use crate::support::*;

#[test]
fn shopping_url_is_pinned_for_brand_and_model_and_for_the_gtin12() {
    let req = shopping_request("KEY", &nutella(), Some("Sony"), Some("WH-1000XM5")).unwrap();
    assert_eq!(
        req.url,
        "https://www.searchapi.io/api/v1/search?engine=google_shopping&q=Sony%20WH-1000XM5&gl=us&api_key=KEY"
    );
    assert_eq!(req.method, pms_sources::Method::Get);
    assert!(req.headers.is_empty() && req.body.is_none());
    // Without both brand and model, the GTIN-12.
    for (brand, model) in [
        (None, None),
        (Some("Sony"), None),
        (None, Some("X")),
        (Some(" "), Some("X")),
    ] {
        let req = shopping_request("KEY", &nutella(), brand, model).unwrap();
        assert_eq!(
            req.url,
            "https://www.searchapi.io/api/v1/search?engine=google_shopping&q=009800895007&gl=us&api_key=KEY"
        );
    }
    // An EAN-13 with no UPC-A form is searched by its 13 digits.
    let ean = shopping_request("KEY", &ean13_only(), None, None).unwrap();
    assert!(ean.url.contains("&q=4006381333931&"));
    assert!(shopping_request("KEY", &case_pack(), None, None).is_none());
}

#[test]
fn a_key_is_percent_encoded_so_it_cannot_add_parameters() {
    let req = shopping_request("a&gl=de#", &nutella(), None, None).unwrap();
    assert!(
        req.url.ends_with("&gl=us&api_key=a%26gl%3Dde%23"),
        "{}",
        req.url
    );
}

#[test]
fn kroger_url_uses_the_gtin14_without_its_check_digit() {
    let req = kroger_request("KEY", &nutella());
    assert_eq!(
        req.url,
        "https://www.searchapi.io/api/v1/search?engine=kroger_product&product_id=0000980089500&api_key=KEY"
    );
}

#[test]
fn shopping_sample_parses_priced_results_and_drops_instalment_ones() {
    let reply = parse_shopping(
        &nutella(),
        now(),
        200,
        &no_headers(),
        &fixture("docs/searchapi-google_shopping.json"),
    )
    .unwrap();
    assert!(reply.found && reply.product.is_none());
    assert_eq!(reply.source, SourceId::SearchApi);
    assert_eq!(reply.attribution, "via SearchApi (Google Shopping)");
    // The iPhone result is sold with an instalment plan: its "$399.99 now" is a down payment.
    assert_eq!(reply.offers.len(), 2);
    let ps5 = &reply.offers[0];
    assert_eq!(ps5.merchant_name.as_deref(), Some("GameStop"));
    assert_eq!(ps5.merchant_domain, None);
    assert_eq!(ps5.price, Cents(42_999));
    assert_eq!(ps5.shipping, Some(Cents(0)), "Free by 7/16");
    assert_eq!(
        ps5.deal_flags,
        vec![DealKind::Used],
        "durability: Pre-owned"
    );
    assert_eq!(ps5.seller, Seller::Unknown);
    assert_eq!(ps5.identity, IdentityBasis::Fuzzy);
    assert_eq!(ps5.channel, OfferChannel::Online);
    assert_eq!(ps5.in_stock, InStock::Unknown);
    assert_eq!(ps5.observed_at.to_string(), "2026-11-30T13:20:02Z");
    // Links are kept raw, Google ones included.
    assert!(
        ps5.url
            .as_deref()
            .unwrap()
            .starts_with("https://www.google.com/search?q=Sony+PlayStation+5")
    );
    assert!(ps5.url.as_deref().unwrap().contains("&gl=us&hl=en&udm=28"));
    let keyboard = &reply.offers[1];
    assert_eq!(keyboard.merchant_name.as_deref(), Some("Micro Center"));
    assert_eq!(keyboard.price, Cents(25_995));
    assert_eq!(keyboard.shipping, None, "no delivery text");
    assert!(keyboard.deal_flags.is_empty());
}

#[test]
fn kroger_sample_gives_the_product_and_krogers_own_price() {
    let reply = parse_kroger(
        &nutella(),
        now(),
        200,
        &no_headers(),
        &fixture("docs/searchapi-kroger_product.json"),
    )
    .unwrap();
    assert!(reply.found);
    let p = reply.product.unwrap();
    assert_eq!(
        p.name.as_deref(),
        Some("Simple Truth Organic® Vitamin D Whole Milk Half Gallon")
    );
    assert_eq!(p.brand.as_deref(), Some("Simple Truth"));
    assert_eq!(p.size.as_deref(), Some("1/2 gal"));
    assert!(
        p.field_sources
            .contains(&(ProductField::Name, SourceId::SearchApi))
    );
    assert_eq!(reply.offers.len(), 1);
    let o = &reply.offers[0];
    assert_eq!(o.price, Cents(399));
    assert_eq!(o.merchant_name.as_deref(), Some("Kroger"));
    assert_eq!(o.merchant_domain.as_deref(), Some("kroger.com"));
    assert_eq!(o.seller, Seller::FirstParty, "seller.name is Kroger");
    assert_eq!(o.in_stock, InStock::Yes);
    assert_eq!(o.identity, IdentityBasis::ExactGtin);
    assert_eq!(
        o.url.as_deref(),
        Some(
            "https://www.kroger.com/p/simple-truth-organic-vitamin-d-whole-milk-half-gallon/0001111042850"
        )
    );
    assert_eq!(o.observed_at.to_string(), "2026-11-30T13:20:02Z");
}

#[test]
fn kroger_out_of_stock_and_a_third_party_seller() {
    let body = r#"{"product":{"title":"T","price":"$2.00","seller":{"name":"Someone Else"},"is_out_of_stock":true}}"#;
    let reply = parse_kroger(&nutella(), now(), 200, &no_headers(), body).unwrap();
    let o = &reply.offers[0];
    assert_eq!(o.in_stock, InStock::No);
    assert_eq!(o.seller, Seller::Unknown, "never guessed");
    assert_eq!(o.observed_at, now());
}

#[test]
fn shopping_error_table() {
    let key_err = r#"{"error":"Invalid API key."}"#;
    let quota = r#"{"error":"You have used all of your searches. Upgrade your plan."}"#;
    let rows = vec![
        row(
            200,
            r#"{"shopping_results":[{"seller":"A","price":"$1.00"}]}"#,
            Ok(()),
        ),
        row(200, r#"{"search_metadata":{"status":"Success"}}"#, Ok(())),
        row(200, r#"{"shopping_results":[]}"#, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "<html>", Err(SourceError::BadPayload(String::new()))),
        row(
            200,
            r#"{"error":"Something odd"}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(200, key_err, Err(SourceError::AuthFailed)),
        row(401, key_err, Err(SourceError::AuthFailed)),
        row(403, "", Err(SourceError::AuthFailed)),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        row(429, quota, Err(SourceError::QuotaExhausted)),
        row(402, quota, Err(SourceError::QuotaExhausted)),
        row(404, "", Err(SourceError::NotFound)),
        row(
            400,
            r#"{"error":"Missing q"}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(500, "", Err(SourceError::Unavailable)),
        row(503, "", Err(SourceError::Unavailable)),
    ];
    check_table("searchapi shopping", rows, |s, h, b| {
        parse_shopping(&nutella(), now(), s, h, b)
    });
}

#[test]
fn kroger_error_table() {
    let rows = vec![
        row(200, r#"{"product":{"title":"T","price":"$1.00"}}"#, Ok(())),
        row(200, "{}", Ok(())),
        row(404, r#"{"error":"Product not found."}"#, Ok(())),
        row(200, r#"{"error":"Product not found."}"#, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "[1", Err(SourceError::BadPayload(String::new()))),
        row(
            401,
            r#"{"error":"Invalid API key."}"#,
            Err(SourceError::AuthFailed),
        ),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        row(404, "", Err(SourceError::NotFound)),
        row(502, "", Err(SourceError::Unavailable)),
    ];
    check_table("searchapi kroger", rows, |s, h, b| {
        parse_kroger(&nutella(), now(), s, h, b)
    });
    let missing = parse_kroger(
        &nutella(),
        now(),
        404,
        &no_headers(),
        r#"{"error":"Product not found."}"#,
    )
    .unwrap();
    assert!(!missing.found);
}
