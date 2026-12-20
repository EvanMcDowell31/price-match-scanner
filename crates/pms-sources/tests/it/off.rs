use pms_core::{ProductField, SourceId};
use pms_sources::SourceError;
use pms_sources::off::{Database, parse, request};

use crate::support::*;

fn run(db: Database, file: &str) -> Result<pms_sources::SourceReply, SourceError> {
    let stem = file.trim_end_matches(".json");
    let gtin = match stem.rsplit('-').next().unwrap() {
        "009800895007" => nutella(),
        "071662000240" => crayola(),
        "195950543698" => airpods(),
        "673419404235" => lego(),
        other => panic!("{other}"),
    };
    parse(
        db,
        &gtin,
        now(),
        status_of(&format!("thirdparty/{stem}.headers.txt")),
        &no_headers(),
        &fixture(&format!("thirdparty/{file}")),
    )
}

#[test]
fn urls_are_pinned_per_database_with_the_gtin13() {
    let fields = "code,product_name,brands,quantity,categories_tags,countries_tags,last_modified_t";
    for (db, host) in [
        (Database::Food, "world.openfoodfacts.org"),
        (Database::Products, "world.openproductsfacts.org"),
        (Database::Beauty, "world.openbeautyfacts.org"),
    ] {
        let req = request(db, &nutella()).unwrap();
        assert_eq!(
            req.url,
            format!("https://{host}/api/v2/product/0009800895007.json?fields={fields}")
        );
        assert_eq!(req.method, pms_sources::Method::Get);
        assert!(req.headers.is_empty() && req.body.is_none());
    }
}

#[test]
fn a_key_with_no_gtin13_spelling_has_no_request() {
    assert!(request(Database::Food, &case_pack()).is_none());
}

#[test]
fn found_product_fills_name_brand_size_and_category() {
    let reply = run(Database::Food, "openfoodfacts-v2-009800895007.json").unwrap();
    assert!(reply.found);
    assert_eq!(reply.source, SourceId::OpenFoodFacts);
    assert_eq!(
        reply.attribution,
        "Product data © Open Food Facts contributors, ODbL"
    );
    let p = reply.product.unwrap();
    assert_eq!(p.gtin14, nutella());
    assert_eq!(p.name.as_deref(), Some("Nutella"));
    assert_eq!(p.brand.as_deref(), Some("Nutella"));
    assert_eq!(p.size.as_deref(), Some("13oz"));
    assert_eq!(p.category.as_deref(), Some("cocoa and hazelnuts spreads"));
    assert!(p.model.is_none());
    assert!(
        p.field_sources
            .contains(&(ProductField::Brand, SourceId::OpenFoodFacts))
    );
    assert!(reply.offers.is_empty());
}

#[test]
fn found_with_missing_fields_keeps_only_what_is_there() {
    let reply = run(Database::Food, "openfoodfacts-v2-071662000240.json").unwrap();
    assert!(reply.found);
    let p = reply.product.unwrap();
    assert_eq!(p.name, None);
    assert_eq!(p.brand, None);
    assert_eq!(p.size.as_deref(), Some("16 oz"));
    assert_eq!(
        p.field_sources,
        vec![(ProductField::Size, SourceId::OpenFoodFacts)]
    );
}

#[test]
fn status_zero_is_not_found_even_on_http_404() {
    for file in [
        "openfoodfacts-v2-195950543698.json",
        "openfoodfacts-v2-673419404235.json",
    ] {
        let reply = run(Database::Food, file).unwrap();
        assert!(!reply.found, "{file}");
        assert!(reply.product.is_none());
    }
    for file in [
        "openproductsfacts-v2-071662000240.json", // "found with a different product type"
        "openproductsfacts-v2-195950543698.json",
        "openproductsfacts-v2-673419404235.json",
    ] {
        let reply = run(Database::Products, file).unwrap();
        assert!(!reply.found, "{file}");
        assert_eq!(reply.source, SourceId::OpenProductsFacts);
        assert!(reply.attribution.contains("Open Products Facts"));
    }
}

#[test]
fn error_table() {
    let ok = r#"{"code":"0009800895007","status":1,"product":{"product_name":"X"}}"#;
    let miss = r#"{"code":"0009800895007","status":0,"status_verbose":"product not found"}"#;
    let rows = vec![
        row(200, ok, Ok(())),
        row(200, miss, Ok(())),
        row(404, miss, Ok(())),
        row(0, "", Err(SourceError::Blocked)),
        row(200, "<html>", Err(SourceError::BadPayload(String::new()))),
        row(200, "{}", Err(SourceError::BadPayload(String::new()))),
        row(404, "{}", Err(SourceError::NotFound)),
        row(404, "<html>", Err(SourceError::NotFound)),
        row(401, "", Err(SourceError::Blocked)),
        row(403, "", Err(SourceError::Blocked)),
        row(408, "", Err(SourceError::Unavailable)),
        row(500, "", Err(SourceError::Unavailable)),
        row(503, "", Err(SourceError::Unavailable)),
        row(400, "", Err(SourceError::BadPayload(String::new()))),
        row(429, "", Err(SourceError::RateLimited { retry_after: None })),
        Row {
            headers: headers(&[("Retry-After", "17")]),
            ..row(
                429,
                "",
                Err(SourceError::RateLimited {
                    retry_after: Some(17),
                }),
            )
        },
    ];
    check_table("open food facts", rows, |s, h, b| {
        parse(Database::Food, &nutella(), now(), s, h, b)
    });
}
