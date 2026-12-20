//! The embedded table: it parses, resolves merchants and builds search links.

use pms_core::{Channel, RetailerId};
use pms_policy::{
    Blackout, MembershipPrice, SearchKind, SearchQuery, SellerRule, StockRule, Target, WindowStart,
    table, try_table,
};

fn id(s: &str) -> RetailerId {
    RetailerId::new(s).unwrap()
}

#[test]
fn the_embedded_table_parses() {
    let t = try_table().unwrap();
    assert_eq!(t.policies().len(), 51);
    assert_eq!(t.retailers().len(), 106);
    let ids: Vec<&RetailerId> = t.policies().iter().map(|p| &p.id).collect();
    assert!(ids.is_sorted(), "policies in id order");
    for p in t.policies() {
        assert!(t.retailer(&p.id).is_some(), "{} is in the registry", p.id);
    }
    assert!(t.policy(&id("best-buy")).is_some());
    assert!(
        t.policy(&id("ebay")).is_none(),
        "a competitor-only id has no policy"
    );
}

#[test]
fn the_research_spellings_resolve() {
    let cases = [
        ("Microcenter", "microcenter.com", "micro-center"),
        ("Amazon.com", "amazon.com", "amazon"),
        ("Office Depot/OfficeMax", "officedepot.com", "office-depot"),
        ("B&H Photo Video", "bhphotovideo.com", "bh-photo"),
        ("Bass Pro Shops", "basspro.com", "bass-pro-shops-cabelas"),
        ("Cabela's", "cabelas.com", "bass-pro-shops-cabelas"),
    ];
    for (name, domain, want) in cases {
        let t = table();
        assert_eq!(
            t.resolve_merchant(Some(name), None),
            Some(id(want)),
            "{name}"
        );
        assert_eq!(
            t.resolve_merchant(None, Some(domain)),
            Some(id(want)),
            "{domain}"
        );
        assert_eq!(t.resolve_merchant(Some(name), Some(domain)), Some(id(want)));
    }
    // No domain in the research: the name alone.
    for name in ["East Bay", "Eastbay"] {
        assert_eq!(
            table().resolve_merchant(Some(name), None),
            Some(id("eastbay")),
            "{name}"
        );
    }
}

#[test]
fn domains_resolve_first_then_names() {
    let t = table();
    // The domain wins over a name that says otherwise.
    assert_eq!(
        t.resolve_merchant(Some("Costco"), Some("www.bestbuy.com")),
        Some(id("best-buy"))
    );
    assert_eq!(
        t.resolve_merchant(None, Some("m.bestbuy.com")),
        Some(id("best-buy"))
    );
    assert_eq!(
        t.resolve_merchant(None, Some("https://WWW.Amazon.com/dp/B0X")),
        Some(id("amazon"))
    );
    // An unknown domain falls back to the name.
    assert_eq!(
        t.resolve_merchant(Some("Best Buy"), Some("example.org")),
        Some(id("best-buy"))
    );
    assert_eq!(
        t.resolve_merchant(Some("THE HOME DEPOT, INC."), None),
        Some(id("home-depot"))
    );
    assert_eq!(
        t.resolve_merchant(Some("Nobody's Shop"), Some("nobody.example")),
        None
    );
    assert_eq!(t.resolve_merchant(None, None), None);
}

#[test]
fn path_templates_get_one_encoded_segment() {
    let query = SearchQuery {
        text: Some("65\" TV/Stand + Mount ?#&=%é"),
        upc: None,
    };
    let encoded = "65%22%20TV%2FStand%20%2B%20Mount%20%3F%23%26%3D%25%C3%A9";
    for (retailer, prefix) in [
        ("home-depot", "https://www.homedepot.com/s/"),
        ("macys", "https://www.macys.com/shop/featured/"),
        ("sams-club", "https://www.samsclub.com/s/"),
    ] {
        let links = table().search_links(&id(retailer), &query);
        assert_eq!(links.len(), 1, "{retailer}");
        assert_eq!(links[0].url, format!("{prefix}{encoded}"), "{retailer}");
    }
}

#[test]
fn search_links_fill_the_registry_template() {
    let links = table().search_links(
        &id("best-buy"),
        &SearchQuery {
            text: Some("UN65DU7200 65\""),
            upc: Some("887276772423"),
        },
    );
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].kind, SearchKind::Text);
    assert_eq!(
        links[0].url,
        "https://www.bestbuy.com/site/searchpage.jsp?st=UN65DU7200%2065%22"
    );
    assert_eq!(links[1].kind, SearchKind::Upc);
    assert!(links[1].url.ends_with("887276772423"), "{}", links[1].url);
    assert!(
        links.iter().all(|l| !l.verified),
        "no template is verified yet"
    );
}

#[test]
fn best_buy_compiles_to_the_worked_example() {
    let p = table().policy(&id("best-buy")).unwrap();
    let rule = |target: &str| {
        p.competitor(&Target::Named(id(target)))
            .unwrap_or_else(|| panic!("{target} is on Best Buy's list"))
    };
    let amazon = rule("amazon");
    assert_eq!(amazon.seller, SellerRule::FirstPartyOnly);
    assert_eq!(amazon.stock, StockRule::Required);
    assert_eq!(amazon.channels, [Channel::InStore, Channel::Online]);
    let costco = rule("costco");
    assert_eq!(costco.seller, SellerRule::NoMarketplace);
    assert_eq!(costco.membership_price, MembershipPrice::LiveInStoreOnly);
    assert_eq!(
        rule("crutchfield").membership_price,
        MembershipPrice::Excluded
    );
    assert_eq!(p.competitors.len(), 19);
    assert!(p.competitor(&Target::Named(id("newegg"))).is_none());
    assert_eq!(p.blackouts, [Blackout::ThanksgivingThuBeforeToMonAfter]);
    assert_eq!(p.own_window.days, Some(15));
    assert_eq!(p.own_window.starts_from, WindowStart::Receipt);
    assert_eq!(p.member_tiers[0].own_window_days, Some(60));
    assert_eq!(p.checked.to_string(), "2026-12-20");
}
