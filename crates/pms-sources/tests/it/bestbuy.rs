use pms_core::{Cents, IdentityBasis, InStock, OfferChannel, ProductField, Seller, SourceId};
use pms_sources::SourceError;
use pms_sources::bestbuy::{ORIGIN, parse, request};

use crate::support::*;

const SHOW: &str = "sku,name,upc,modelNumber,manufacturer,regularPrice,salePrice,onSale,priceUpdateDate,onlineAvailability,inStoreAvailability,url,categoryPath.name";

#[test]
fn url_asks_for_the_12_and_13_digit_upcs() {
    assert_eq!(
        request("KEY", &nutella()).unwrap().url,
        format!(
            "https://api.bestbuy.com/v1/products(upc%20in(009800895007,0009800895007))?format=json&show={SHOW}&apiKey=KEY"
        )
    );
    // An EAN without a UPC-A form: only the 13 digits.
    assert_eq!(
        request("KEY", &ean13_only()).unwrap().url,
        format!(
            "https://api.bestbuy.com/v1/products(upc%20in(4006381333931))?format=json&show={SHOW}&apiKey=KEY"
        )
    );
    assert!(request("KEY", &case_pack()).is_none());
    assert!(request("KEY", &nutella()).unwrap().url.starts_with(ORIGIN));
}

#[test]
fn sample_gives_the_model_number_and_best_buys_own_sale_price() {
    let reply = parse(
        &nutella(),
        now(),
        200,
        &no_headers(),
        &fixture("docs/bestbuy-products.json"),
    )
    .unwrap();
    assert!(reply.found);
    assert_eq!(reply.source, SourceId::BestBuy);
    assert_eq!(reply.attribution, "Product data and prices from Best Buy");
    let p = reply.product.unwrap();
    assert_eq!(p.model.as_deref(), Some("EX-100"));
    assert_eq!(p.brand.as_deref(), Some("Example Brand"));
    assert_eq!(p.name.as_deref(), Some("Example Brand - Example Product"));
    assert!(
        p.field_sources
            .contains(&(ProductField::Model, SourceId::BestBuy))
    );
    // The path without its "Best Buy" root, in the form the category reader takes.
    assert_eq!(p.category.as_deref(), Some("Audio > Headphones"));
    assert!(
        p.field_sources
            .contains(&(ProductField::Category, SourceId::BestBuy))
    );
    assert_eq!(reply.offers.len(), 1);
    let o = &reply.offers[0];
    assert_eq!(o.price, Cents(19_999), "salePrice, not regularPrice");
    assert_eq!(o.seller, Seller::FirstParty);
    assert_eq!(o.merchant_name.as_deref(), Some("Best Buy"));
    assert_eq!(o.merchant_domain.as_deref(), Some("bestbuy.com"));
    assert_eq!(o.in_stock, InStock::Yes);
    assert_eq!(o.channel, OfferChannel::Online);
    assert_eq!(o.identity, IdentityBasis::ExactGtin);
    assert_eq!(o.model.as_deref(), Some("EX-100"), "modelNumber");
    assert_eq!(o.observed_at.to_string(), "2026-12-19T09:30:00Z");
    assert_eq!(
        o.url.as_deref(),
        Some("https://www.bestbuy.com/site/example/1234567.p?skuId=1234567")
    );
    // Resolving the merchant carries the model number over.
    let best_buy = pms_core::RetailerId::new("best-buy").unwrap();
    let resolved = o.clone().resolve(|_, _| Some(best_buy.clone())).unwrap();
    assert_eq!(resolved.model.as_deref(), Some("EX-100"));
}

#[test]
fn zero_total_is_not_found() {
    let reply = parse(
        &nutella(),
        now(),
        200,
        &no_headers(),
        &fixture("docs/bestbuy-products-empty.json"),
    )
    .unwrap();
    assert!(!reply.found && reply.product.is_none() && reply.offers.is_empty());
}

#[test]
fn stock_and_dates_are_read_leniently() {
    let body = r#"{"total":2,"products":[
      {"name":"A","modelNumber":"M-1","salePrice":10,"onlineAvailability":false,"priceUpdateDate":"2026-12-01"},
      {"name":"B","salePrice":12.345,"priceUpdateDate":"not a date"},
      {"name":"C"}
    ]}"#;
    let reply = parse(&nutella(), now(), 200, &no_headers(), body).unwrap();
    assert_eq!(reply.offers.len(), 2, "no salePrice, no offer");
    assert_eq!(reply.offers[0].in_stock, InStock::No);
    assert_eq!(reply.offers[0].model.as_deref(), Some("M-1"));
    assert_eq!(reply.offers[1].model, None, "no modelNumber");
    assert_eq!(
        reply.offers[0].observed_at.to_string(),
        "2026-12-01T12:00:00Z"
    );
    assert_eq!(reply.offers[1].in_stock, InStock::Unknown);
    assert_eq!(reply.offers[1].observed_at, now());
    assert_eq!(reply.offers[1].price, Cents(1235));
    assert_eq!(reply.notes.len(), 1);
    let p = reply.product.unwrap();
    assert_eq!(p.category, None, "no categoryPath, no category");
}

#[test]
fn a_category_path_of_only_the_root_or_blanks_gives_no_category() {
    for path in [
        r#"[{"name":"Best Buy"}]"#,
        r#"[{"name":"  "},{"name":null},{}]"#,
        r#"[]"#,
    ] {
        let body = format!(r#"{{"products":[{{"name":"A","categoryPath":{path}}}]}}"#);
        let reply = parse(&nutella(), now(), 200, &no_headers(), &body).unwrap();
        assert_eq!(reply.product.unwrap().category, None, "{path}");
    }
    // Ids come along when a reply carries them, and blank steps drop out.
    let body = r#"{"products":[{"name":"A","categoryPath":[
      {"id":"cat00000","name":"Best Buy"},
      {"id":"abcat0100000","name":"TV & Home Theater"},
      {"name":" "},
      {"id":"abcat0101000","name":" TVs "}
    ]}]}"#;
    let reply = parse(&nutella(), now(), 200, &no_headers(), body).unwrap();
    assert_eq!(
        reply.product.unwrap().category.as_deref(),
        Some("TV & Home Theater > TVs")
    );
}

#[test]
fn error_table() {
    let rows = vec![
        row(200, r#"{"total":0,"products":[]}"#, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "<html>", Err(SourceError::BadPayload(String::new()))),
        row(403, "", Err(SourceError::AuthFailed)),
        row(
            403,
            r#"{"error":{"code":403,"message":"Over quota"}}"#,
            Err(SourceError::QuotaExhausted),
        ),
        row(403, "Over the call limit", Err(SourceError::QuotaExhausted)),
        row(401, "", Err(SourceError::AuthFailed)),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        row(404, "", Err(SourceError::NotFound)),
        row(400, "", Err(SourceError::BadPayload(String::new()))),
        row(405, "", Err(SourceError::BadPayload(String::new()))),
        row(500, "", Err(SourceError::Unavailable)),
        row(501, "", Err(SourceError::Unavailable)),
        row(503, "", Err(SourceError::Unavailable)),
    ];
    check_table("best buy", rows, |s, h, b| {
        parse(&nutella(), now(), s, h, b)
    });
}
