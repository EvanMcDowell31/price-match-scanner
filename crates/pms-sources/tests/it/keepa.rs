use pms_core::{Cents, IdentityBasis, InStock, OfferChannel, ProductField, Seller, SourceId};
use pms_sources::SourceError;
use pms_sources::keepa::{ORIGIN, parse, request};

use crate::support::*;

fn parse_ok(body: &str) -> pms_sources::SourceReply {
    parse(&nutella(), now(), 200, &no_headers(), body).unwrap()
}

#[test]
fn url_is_pinned_with_domain_1_and_the_12_digit_code() {
    assert_eq!(
        request("KEY", &nutella()).unwrap().url,
        "https://api.keepa.com/product?key=KEY&domain=1&code=009800895007"
    );
    assert_eq!(
        request("KEY", &ean13_only()).unwrap().url,
        "https://api.keepa.com/product?key=KEY&domain=1&code=4006381333931"
    );
    assert!(request("KEY", &case_pack()).is_none());
    assert!(request("KEY", &nutella()).unwrap().url.starts_with(ORIGIN));
}

#[test]
fn sample_gives_amazons_own_price_and_the_marketplace_low() {
    let reply = parse_ok(&fixture("docs/keepa-product.json"));
    assert!(reply.found);
    assert_eq!(reply.source, SourceId::Keepa);
    assert_eq!(reply.attribution, "Data by Keepa");
    let p = reply.product.unwrap();
    assert_eq!(p.name.as_deref(), Some("Example Product, 16 oz"));
    assert_eq!(p.brand.as_deref(), Some("Example Brand"));
    assert_eq!(p.model.as_deref(), Some("EX-100"));
    assert_eq!(p.color.as_deref(), Some("White"));
    assert!(
        p.field_sources
            .contains(&(ProductField::Model, SourceId::Keepa))
    );
    assert_eq!(reply.offers.len(), 2);
    let amazon = &reply.offers[0];
    assert_eq!(amazon.price, Cents(1899));
    assert_eq!(amazon.seller, Seller::FirstParty);
    assert_eq!(amazon.merchant_name.as_deref(), Some("Amazon"));
    assert_eq!(amazon.merchant_domain.as_deref(), Some("amazon.com"));
    assert_eq!(amazon.in_stock, InStock::Yes);
    assert_eq!(amazon.channel, OfferChannel::Online);
    assert_eq!(amazon.identity, IdentityBasis::ExactGtin);
    assert_eq!(
        amazon.model.as_deref(),
        Some("EX-100"),
        "model, not partNumber"
    );
    assert_eq!(amazon.url, None);
    // lastUpdate is in Keepa minutes: 8 398 800 + 21 564 000 minutes after the Unix epoch.
    assert_eq!(
        amazon.observed_at.as_second(),
        (8_398_800 + 21_564_000) * 60
    );
    assert_eq!(amazon.observed_at.to_string(), "2026-12-20T12:00:00Z");
    let new = &reply.offers[1];
    assert_eq!(new.price, Cents(1549));
    assert_eq!(new.seller, Seller::Marketplace);
    assert_eq!(new.model.as_deref(), Some("EX-100"));
}

fn product(csv: &str) -> String {
    format!(r#"{{"products":[{{"title":"T","lastUpdate":8398800,"csv":{csv}}}]}}"#)
}

#[test]
fn minus_one_means_no_price() {
    // Amazon out of stock now, marketplace still has it.
    let r = parse_ok(&product("[[100,2000,200,-1],[100,1500,200,1400]]"));
    assert_eq!(r.offers.len(), 1);
    assert_eq!(r.offers[0].seller, Seller::Marketplace);
    assert_eq!(r.offers[0].price, Cents(1400));
    // Both gone.
    let r = parse_ok(&product("[[100,-1],[100,1500,200,-1]]"));
    assert!(r.found && r.offers.is_empty());
    // Amazon only.
    let r = parse_ok(&product("[[100,2000],[100,-1]]"));
    assert_eq!(r.offers.len(), 1);
    assert_eq!(r.offers[0].seller, Seller::FirstParty);
}

#[test]
fn marketplace_price_is_an_offer_only_when_below_amazons() {
    // NEW includes Amazon, so equal means the low is Amazon itself.
    let equal = parse_ok(&product("[[100,2000],[100,2000]]"));
    assert_eq!(equal.offers.len(), 1);
    // Landing price (with shipping) above Amazon's: not a better offer.
    let above = parse_ok(&product("[[100,2000],[100,2500]]"));
    assert_eq!(above.offers.len(), 1);
    let below = parse_ok(&product("[[100,2000],[100,1999]]"));
    assert_eq!(below.offers.len(), 2);
}

#[test]
fn missing_history_is_no_offer_not_an_error() {
    for csv in ["null", "[]", "[null,null]", "[[],[]]", "[[5],[5]]"] {
        let r = parse_ok(&product(csv));
        assert!(r.found, "{csv}");
        assert!(r.offers.is_empty(), "{csv}");
    }
}

#[test]
fn the_asin_whose_codes_match_wins_and_a_barcode_model_is_dropped() {
    let body = r#"{"products":[
      {"title":"Other bundle","model":"B-1","upcList":["111111111117"],"csv":[[1,100],null]},
      {"title":"Ours","model":"009800895007","partNumber":"PN-7","upcList":["009800895007"],"csv":[[1,300],null]}
    ]}"#;
    let r = parse_ok(body);
    let p = r.product.unwrap();
    assert_eq!(p.name.as_deref(), Some("Ours"));
    assert_eq!(
        p.model.as_deref(),
        Some("PN-7"),
        "model equal to the UPC is skipped"
    );
    assert_eq!(r.offers[0].price, Cents(300));
    assert_eq!(
        r.offers[0].model, None,
        "the part number is not the listing's model"
    );
}

#[test]
fn error_sample_maps_to_rate_limited_with_the_refill_time() {
    let body = fixture("docs/keepa-error-429.json");
    assert_eq!(
        parse(&nutella(), now(), 429, &no_headers(), &body).unwrap_err(),
        SourceError::RateLimited {
            retry_after: Some(13)
        },
        "12 844 ms rounds up to 13 s"
    );
}

#[test]
fn error_table() {
    let rows = vec![
        row(200, r#"{"products":[{"title":"T"}]}"#, Ok(())),
        row(200, r#"{"products":[]}"#, Ok(())),
        row(200, r#"{"tokensLeft":3}"#, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "", Err(SourceError::BadPayload(String::new()))),
        row(
            200,
            r#"{"error":{"type":"x","message":"bad"}}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(402, "", Err(SourceError::AuthFailed)),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        row(
            400,
            r#"{"error":{"message":"You used an invalid parameter"}}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(405, "", Err(SourceError::BadPayload(String::new()))),
        row(404, "", Err(SourceError::NotFound)),
        row(500, "", Err(SourceError::Unavailable)),
    ];
    check_table("keepa", rows, |s, h, b| parse(&nutella(), now(), s, h, b));
    // Retry-After is used when the body has no refill time.
    let h = headers(&[("Retry-After", "7")]);
    assert_eq!(
        parse(&nutella(), now(), 429, &h, "").unwrap_err(),
        SourceError::RateLimited {
            retry_after: Some(7)
        }
    );
}
