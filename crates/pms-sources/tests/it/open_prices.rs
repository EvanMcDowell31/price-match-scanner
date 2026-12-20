use pms_core::{Cents, DealKind, IdentityBasis, InStock, OfferChannel, Seller, SourceId};
use pms_sources::SourceError;
use pms_sources::open_prices::{parse, request};

use crate::support::*;

fn run(file: &str, gtin: &pms_core::Gtin14) -> pms_sources::SourceReply {
    // The 12-digit probe was saved without headers; it answered 200.
    let status = if file.contains("12digit") {
        200
    } else {
        status_of(&format!(
            "thirdparty/{}.headers.txt",
            file.trim_end_matches(".json")
        ))
    };
    parse(
        gtin,
        now(),
        status,
        &no_headers(),
        &fixture(&format!("thirdparty/{file}")),
    )
    .unwrap()
}

#[test]
fn url_is_pinned_and_always_the_13_digit_form() {
    assert_eq!(
        request(&nutella()).unwrap().url,
        "https://prices.openfoodfacts.org/api/v1/prices?product_code=0009800895007&location__osm_address_country_code=US&order_by=-created&size=20"
    );
    assert!(request(&case_pack()).is_none());
}

#[test]
fn twenty_prices_parse_sorted_newest_first() {
    let reply = run("openprices-009800895007.json", &nutella());
    assert!(reply.found);
    assert_eq!(reply.source, SourceId::OpenPrices);
    assert!(reply.product.is_none());
    assert_eq!(
        reply.attribution,
        "Prices: Open Prices (Open Food Facts), ODbL"
    );
    assert_eq!(reply.offers.len(), 20);
    assert!(reply.notes.is_empty());
    let dates: Vec<_> = reply.offers.iter().map(|o| o.observed_at).collect();
    assert!(dates.windows(2).all(|w| w[0] >= w[1]), "not newest first");
    assert_eq!(dates[0].to_string(), "2026-09-15T12:00:00Z");
    // Ties keep the API's order (it is sorted by -created): Food Bazaar first.
    let top = &reply.offers[0];
    assert_eq!(top.price, Cents(659));
    assert_eq!(top.merchant_name.as_deref(), Some("Food Bazaar"));
    assert_eq!(top.seller, Seller::Unknown);
    assert_eq!(top.channel, OfferChannel::LocalAd);
    assert_eq!(top.in_stock, InStock::Unknown);
    assert_eq!(top.identity, IdentityBasis::ExactGtin);
    assert_eq!(top.shipping, None);
    assert_eq!(top.url, None);
    // The shop's brand beats its name.
    assert!(
        reply
            .offers
            .iter()
            .any(|o| o.merchant_name.as_deref() == Some("City Acres Market")
                && o.price == Cents(739))
    );
}

#[test]
fn a_loyalty_price_is_flagged_and_a_plain_sale_is_not() {
    let reply = run("openprices-009800895007.json", &nutella());
    let loyalty: Vec<_> = reply
        .offers
        .iter()
        .filter(|o| o.deal_flags.contains(&DealKind::MemberPrice))
        .collect();
    assert_eq!(loyalty.len(), 1);
    assert_eq!(loyalty[0].price, Cents(399));
    assert!(
        reply
            .offers
            .iter()
            .filter(|o| o.price == Cents(529))
            .all(|o| o.deal_flags.is_empty())
    );
    let crayola = run("openprices-071662000240.json", &crayola());
    assert_eq!(crayola.offers.len(), 1);
    assert_eq!(crayola.offers[0].price, Cents(124));
    assert_eq!(crayola.offers[0].deal_flags, vec![DealKind::MemberPrice]);
    assert_eq!(crayola.offers[0].merchant_name.as_deref(), Some("Safeway"));
}

#[test]
fn empty_replies_are_not_found() {
    for (file, gtin) in [
        ("openprices-195950543698.json", airpods()),
        ("openprices-673419404235.json", lego()),
        ("openprices-009800895007-12digit-query.json", nutella()),
    ] {
        let reply = run(file, &gtin);
        assert!(!reply.found, "{file}");
        assert!(reply.offers.is_empty());
    }
}

#[test]
fn only_us_dollar_prices_per_unit_are_kept() {
    let body = r#"{"items":[
      {"price":1.99,"currency":"EUR","date":"2026-01-02","location":{"osm_name":"A"}},
      {"price":4.5,"currency":"USD","price_per":"KILOGRAM","date":"2026-01-03","location":{"osm_name":"B"}},
      {"price":2.5,"currency":"USD","price_per":"UNIT","date":"2026-01-04","location":{"osm_name":"C"}},
      {"price":3.005,"currency":"USD","date":"2026-01-05","location":{"osm_name":"D","website_url":"https://www.example-shop.com/stores/5"}},
      {"price":"oops","currency":"USD","date":"2026-01-06","location":{"osm_name":"E"}},
      {"price":1.25,"currency":"USD","location":{"osm_name":"F"}}
    ]}"#;
    let reply = parse(&nutella(), now(), 200, &no_headers(), body).unwrap();
    let got: Vec<_> = reply
        .offers
        .iter()
        .map(|o| {
            (
                o.merchant_name.clone().unwrap(),
                o.price.0,
                o.merchant_domain.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("D".to_owned(), 301, Some("example-shop.com".to_owned())),
            ("C".to_owned(), 250, None),
        ]
    );
    assert_eq!(reply.notes.len(), 1, "rounding is flagged once");
    assert!(reply.notes[0].contains("rounded"));
}

#[test]
fn error_table() {
    let rows = vec![
        row(200, r#"{"items":[]}"#, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "nope", Err(SourceError::BadPayload(String::new()))),
        row(
            200,
            r#"{"detail":"x"}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(404, "", Err(SourceError::NotFound)),
        row(403, "", Err(SourceError::Blocked)),
        row(422, "", Err(SourceError::BadPayload(String::new()))),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        row(502, "", Err(SourceError::Unavailable)),
    ];
    check_table("open prices", rows, |s, h, b| {
        parse(&nutella(), now(), s, h, b)
    });
}
