use pms_core::{
    Cents, DealKind, IdentityBasis, InStock, OfferChannel, ProductField, Seller, SourceId,
};
use pms_sources::SourceError;
use pms_sources::upcitemdb::{
    ORIGIN, STALE_AFTER_DAYS, is_stale, paid_request, parse, trial_request,
};

use crate::support::*;

fn run(file: &str, gtin: &pms_core::Gtin14) -> pms_sources::SourceReply {
    let stem = file.trim_end_matches(".json");
    parse(
        gtin,
        now(),
        status_of(&format!("thirdparty/{stem}.headers.txt")),
        &no_headers(),
        &fixture(&format!("thirdparty/{file}")),
    )
    .unwrap()
}

#[test]
fn urls_send_the_12_digit_form_when_there_is_one_else_the_13() {
    assert_eq!(ORIGIN, "https://api.upcitemdb.com");
    let t = trial_request(&nutella()).unwrap();
    assert_eq!(
        t.url,
        "https://api.upcitemdb.com/prod/trial/lookup?upc=009800895007"
    );
    assert!(t.headers.is_empty());
    let ean = ean13_only();
    assert_eq!(
        trial_request(&ean).unwrap().url,
        "https://api.upcitemdb.com/prod/trial/lookup?upc=4006381333931"
    );
    let paid = paid_request(&nutella(), "K").unwrap();
    assert_eq!(
        paid.url,
        "https://api.upcitemdb.com/prod/v1/lookup?upc=009800895007"
    );
    assert_eq!(
        paid.headers,
        headers(&[("user_key", "K"), ("key_type", "3scale")])
    );
    assert!(paid.body.is_none());
    assert!(trial_request(&case_pack()).is_none());
    assert!(paid_request(&case_pack(), "K").is_none());
}

#[test]
fn all_six_fixtures_parse() {
    let cases = [
        ("upcitemdb-009800895007.json", nutella(), 13),
        ("upcitemdb-0009800895007.json", nutella(), 13),
        ("upcitemdb-00009800895007.json", nutella(), 13),
        ("upcitemdb-071662000240.json", crayola(), 41),
        ("upcitemdb-195950543698.json", airpods(), 3),
        ("upcitemdb-673419404235.json", lego(), 10),
    ];
    for (file, gtin, offers) in cases {
        let reply = run(file, &gtin);
        assert!(reply.found, "{file}");
        assert_eq!(reply.source, SourceId::UpcItemDb);
        assert_eq!(reply.attribution, "UPCitemdb");
        assert_eq!(reply.offers.len(), offers, "{file}");
        let p = reply.product.unwrap();
        assert_eq!(p.gtin14, gtin);
        assert!(p.name.is_some() && p.brand.is_some(), "{file}");
        for o in &reply.offers {
            assert!(o.price.0 > 0, "{file}");
            assert_eq!(o.source, SourceId::UpcItemDb);
            assert_eq!(o.seller, Seller::Unknown);
            assert_eq!(o.channel, OfferChannel::Online);
            assert_eq!(o.identity, IdentityBasis::ExactGtin);
            assert!(
                o.url
                    .as_deref()
                    .unwrap()
                    .starts_with("https://example.com/")
            );
        }
    }
}

#[test]
fn model_equal_to_the_upc_is_ignored_and_real_models_kept() {
    let nutella = run("upcitemdb-009800895007.json", &nutella())
        .product
        .unwrap();
    assert_eq!(nutella.model, None);
    assert!(
        !nutella
            .field_sources
            .iter()
            .any(|(f, _)| *f == ProductField::Model)
    );
    assert_eq!(nutella.brand.as_deref(), Some("Nutella"));
    assert_eq!(nutella.color.as_deref(), Some("Burgundy"));
    assert_eq!(nutella.size, None, "an empty size is no size");
    let model = |f: &str, g: &pms_core::Gtin14| run(f, g).product.unwrap().model;
    assert_eq!(
        model("upcitemdb-071662000240.json", &crayola()).as_deref(),
        Some("52-3024")
    );
    assert_eq!(
        model("upcitemdb-195950543698.json", &airpods()).as_deref(),
        Some("MFHP4LL/A")
    );
    assert_eq!(
        model("upcitemdb-673419404235.json", &lego()).as_deref(),
        Some("10343")
    );
}

#[test]
fn offers_carry_merchant_domain_price_shipping_and_time() {
    let reply = run("upcitemdb-009800895007.json", &nutella());
    let walgreens = &reply.offers[0];
    assert_eq!(walgreens.merchant_name.as_deref(), Some("Walgreens"));
    assert_eq!(walgreens.merchant_domain.as_deref(), Some("walgreens.com"));
    assert_eq!(walgreens.price, Cents(749));
    assert_eq!(walgreens.shipping, Some(Cents(599)));
    assert_eq!(walgreens.in_stock, InStock::Unknown);
    assert_eq!(walgreens.observed_at.as_second(), 1_797_568_570);
    assert_eq!(
        walgreens.url.as_deref(),
        Some("https://example.com/offer/1")
    );
    let newegg = &reply.offers[1];
    assert_eq!(newegg.shipping, Some(Cents(0)), "Free Shipping");
    assert_eq!(newegg.in_stock, InStock::No, "Out of Stock");
    assert!(reply.notes.is_empty());
}

#[test]
fn offers_in_other_currencies_and_zero_prices_are_dropped() {
    let reply = run("upcitemdb-071662000240.json", &crayola());
    let names: Vec<_> = reply
        .offers
        .iter()
        .filter_map(|o| o.merchant_name.as_deref())
        .collect();
    for gone in [
        "Newegg Canada",
        "WalMart Canada",
        "Hook Bag",
        "Alibris UK",
        "OnBuy.com",
        "Albertsons",
    ] {
        assert!(!names.contains(&gone), "{gone}");
    }
    assert!(names.contains(&"Target"));
}

#[test]
fn odd_merchant_and_domain_text_is_cleaned() {
    let reply = run("upcitemdb-071662000240.json", &crayola());
    let by = |name: &str| {
        reply
            .offers
            .iter()
            .find(|o| o.merchant_name.as_deref() == Some(name))
            .unwrap()
    };
    assert_eq!(
        by("Concord Supplies").merchant_domain.as_deref(),
        Some("concordsupplies.com")
    );
    assert_eq!(
        by("Groupon").merchant_domain,
        None,
        "a name is not a domain"
    );
    assert!(
        reply
            .offers
            .iter()
            .any(|o| o.merchant_name.as_deref() == Some("Farm & Home Supply Center, Inc"))
    );
}

#[test]
fn offers_older_than_30_days_are_stale_by_observed_at() {
    assert_eq!(STALE_AFTER_DAYS, 30);
    let reply = run("upcitemdb-009800895007.json", &nutella());
    let at = |m: &str| {
        reply
            .offers
            .iter()
            .find(|o| o.merchant_name.as_deref() == Some(m))
            .unwrap()
            .observed_at
    };
    assert!(!is_stale(at("Walgreens"), now()), "two days old");
    assert!(is_stale(at("Newegg.com"), now()), "2018");
    // The boundary: exactly 30 days is fresh, a second more is stale.
    let seen = now();
    let exactly = jiff::Timestamp::from_second(seen.as_second() - 30 * 86_400).unwrap();
    let over = jiff::Timestamp::from_second(seen.as_second() - 30 * 86_400 - 1).unwrap();
    assert!(!is_stale(exactly, seen));
    assert!(is_stale(over, seen));
}

#[test]
fn conditions_set_deal_flags_only_when_stated() {
    let body = r#"{"code":"OK","total":1,"offset":0,"items":[{"title":"T","brand":"B","model":"M1","offers":[
      {"merchant":"A","domain":"a.com","price":10,"condition":"Refurbished","updated_t":1797000000},
      {"merchant":"B","domain":"b.com","price":11,"condition":"Used - Good","updated_t":1797000000},
      {"merchant":"C","domain":"c.com","price":12,"condition":"New","updated_t":1797000000},
      {"merchant":"D","domain":"d.com","price":12.349,"condition":"","updated_t":1797000000}
    ]}]}"#;
    let reply = parse(&nutella(), now(), 200, &no_headers(), body).unwrap();
    let flags: Vec<_> = reply.offers.iter().map(|o| o.deal_flags.clone()).collect();
    assert_eq!(
        flags,
        vec![
            vec![DealKind::Refurbished],
            vec![DealKind::Used],
            vec![],
            vec![]
        ]
    );
    assert_eq!(reply.offers[3].price, Cents(1235), "12.349 rounds half up");
    assert_eq!(reply.notes.len(), 1);
}

#[test]
fn error_table() {
    let ok = r#"{"code":"OK","total":0,"offset":0,"items":[]}"#;
    let over_daily = r#"{"code":"EXCEED_LIMIT","message":"Exceed daily limit"}"#;
    let too_fast = r#"{"code":"TOO_FAST","message":"slow down"}"#;
    let rows = vec![
        row(200, ok, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "<html>", Err(SourceError::BadPayload(String::new()))),
        row(429, over_daily, Err(SourceError::QuotaExhausted)),
        row(
            429,
            too_fast,
            Err(SourceError::RateLimited { retry_after: None }),
        ),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        Row {
            headers: headers(&[("retry-after", "30")]),
            ..row(
                429,
                too_fast,
                Err(SourceError::RateLimited {
                    retry_after: Some(30),
                }),
            )
        },
        row(401, "", Err(SourceError::AuthFailed)),
        row(403, "", Err(SourceError::AuthFailed)),
        row(404, "", Err(SourceError::NotFound)),
        row(
            400,
            r#"{"code":"INVALID_UPC"}"#,
            Err(SourceError::BadPayload(String::new())),
        ),
        row(500, "", Err(SourceError::Unavailable)),
        row(504, "", Err(SourceError::Unavailable)),
    ];
    check_table("upcitemdb", rows, |s, h, b| {
        parse(&nutella(), now(), s, h, b)
    });
}

#[test]
fn an_empty_item_list_is_not_found() {
    let reply = run("upcitemdb-195950543698.json", &airpods());
    assert!(reply.found);
    let none = parse(
        &airpods(),
        now(),
        200,
        &no_headers(),
        r#"{"code":"OK","total":0,"offset":0,"items":[]}"#,
    )
    .unwrap();
    assert!(!none.found && none.product.is_none() && none.offers.is_empty());
}
