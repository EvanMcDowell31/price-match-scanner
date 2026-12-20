//! The card's QR code: which URL it carries, and its picture.
//!
//! The code carries the offer's own URL only when that is on the
//! competitor's own domain (or a subdomain), with tracking parameters
//! stripped. Anything else (a redirect, an aggregator, a search engine, a
//! look-alike domain) is replaced by the competitor's own search for the
//! model number, else the barcode number (docs/PLAN.md 5, "Card QR URLs").
//! The code is made on the device, as an SVG path.

use percent_encoding::percent_decode_str;
use pms_core::{Offer, Product};
use pms_policy::{SearchKind, SearchQuery, Table};
use qrcode::{Color, EcLevel, QrCode};

/// The longest URL the code carries. Longer ones make a dense code that is
/// hard to scan; the competitor's search URL is short.
pub const MAX_URL_LEN: usize = 300;

/// Modules of white round the code, as the QR standard asks.
const QUIET_ZONE: usize = 4;

/// What the code's URL opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrKind {
    /// The offer's own page on the competitor's site.
    OfferPage,
    /// The competitor's own search for the model number.
    SearchModel,
    /// The competitor's own search for the barcode number.
    SearchUpc,
}

/// The URL the code carries, and what it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrTarget {
    pub url: String,
    pub kind: QrKind,
}

/// Query parameters that track clicks or credit an affiliate, whatever
/// their value. Names are compared in lower case.
const TRACKING: &[&str] = &[
    "tag",
    "affid",
    "aff_id",
    "affiliate",
    "affiliateid",
    "ref",
    "ref_",
    "ref_src",
    "clickid",
    "click_id",
    "gclid",
    "gclsrc",
    "dclid",
    "fbclid",
    "msclkid",
    "twclid",
    "ttclid",
    "yclid",
    "igshid",
    "mc_cid",
    "mc_eid",
    "irclickid",
    "irgwc",
    "cjevent",
    "cjdata",
    "ranmid",
    "raneaid",
    "ransiteid",
    "sscid",
    "linkcode",
    "linkid",
    "creative",
    "creativeasin",
    "camp",
    "_encoding",
    "cmpid",
    "sourceid",
    "srsltid",
    "wt.mc_id",
];

/// Parameter name prefixes that track.
const TRACKING_PREFIXES: &[&str] = &["utm_", "pf_rd_", "pd_rd_", "mkt_", "ga_"];

/// Parameters that name another page to go to: a redirect.
const REDIRECT_PARAMS: &[&str] = &[
    "url",
    "u",
    "redirect",
    "redirect_url",
    "redirect_uri",
    "redirecturl",
    "dest",
    "destination",
    "goto",
    "continue",
    "next",
    "return",
    "return_url",
    "returnurl",
    "out",
    "target",
];

/// Path segments of redirect and click-tracking pages.
const REDIRECT_SEGMENTS: &[&str] = &[
    "redirect", "click", "clk", "track", "tracking", "out", "goto", "away", "exit",
];

/// A URL taken apart. Only `https` URLs on the default port parse.
struct Parts<'a> {
    /// Lower case, without a trailing dot.
    host: String,
    /// Starts with `/`, or is empty.
    path: &'a str,
    query: Option<&'a str>,
}

fn parts(url: &str) -> Option<Parts<'_>> {
    let url = url.trim();
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let scheme = url.get(..8)?;
    if !scheme.eq_ignore_ascii_case("https://") {
        return None;
    }
    let rest = &url[8..];
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return None;
    }
    let host = match authority.rsplit_once(':') {
        Some((host, "443")) => host,
        Some(_) => return None,
        None => authority,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host_ok = !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if !host_ok {
        return None;
    }
    let (path, query) = match tail.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (tail, None),
    };
    Some(Parts { host, path, query })
}

/// Whether `host` is `domain` or a subdomain of it.
fn on_domain(host: &str, domains: &[String]) -> bool {
    domains.iter().any(|domain| {
        let domain = domain.trim().trim_start_matches('.').to_ascii_lowercase();
        !domain.is_empty()
            && (host == domain || host.strip_suffix(&domain).is_some_and(|p| p.ends_with('.')))
    })
}

fn is_tracking(name: &str) -> bool {
    TRACKING.contains(&name) || TRACKING_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn decoded(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

/// `url` with its tracking parameters and fragment removed, when it is an
/// `https` page on one of `domains` (or a subdomain) and not a redirect.
/// `None` for anything else, and for a bare home page, which names no item.
pub fn clean_offer_url(url: &str, domains: &[String]) -> Option<String> {
    let parts = parts(url)?;
    if !on_domain(&parts.host, domains) {
        return None;
    }
    let redirect_segment = parts.path.split('/').any(|segment| {
        let segment = decoded(segment).to_ascii_lowercase();
        REDIRECT_SEGMENTS.contains(&segment.as_str())
    });
    if redirect_segment {
        return None;
    }
    let mut kept = Vec::new();
    for param in parts.query.unwrap_or_default().split('&') {
        if param.is_empty() {
            continue;
        }
        let (name, value) = param.split_once('=').unwrap_or((param, ""));
        let name = decoded(name).to_ascii_lowercase();
        if is_tracking(&name) {
            continue;
        }
        let value = decoded(value).to_ascii_lowercase();
        let names_a_page = value.starts_with("http://")
            || value.starts_with("https://")
            || value.starts_with("//");
        if REDIRECT_PARAMS.contains(&name.as_str()) || names_a_page {
            return None;
        }
        kept.push(param);
    }
    let path_empty = parts.path.is_empty() || parts.path == "/";
    if path_empty && kept.is_empty() {
        return None;
    }
    let mut clean = format!("https://{}{}", parts.host, parts.path);
    if !kept.is_empty() {
        clean.push('?');
        clean.push_str(&kept.join("&"));
    }
    Some(clean)
}

/// The barcode number a search uses: the UPC-A when there is one, else the
/// EAN-13, else all 14 digits.
pub fn barcode_digits(product: &Product) -> &str {
    let gtin = &product.gtin14;
    gtin.gtin12()
        .or_else(|| gtin.gtin13())
        .unwrap_or(gtin.as_str())
}

/// The model number the card and the search use: the product's, else the one
/// the competitor lists.
pub fn model_text<'a>(product: &'a Product, offer: &'a Offer) -> Option<&'a str> {
    [product.model.as_deref(), offer.model.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|m| !m.is_empty())
}

/// The URL for the card's QR code, or `None` when there is none to give.
pub fn qr_target(table: &Table, offer: &Offer, product: &Product) -> Option<QrTarget> {
    let competitor = table.retailer(&offer.competitor)?;
    let domains = &competitor.domains;
    if let Some(url) = offer
        .url
        .as_deref()
        .and_then(|url| clean_offer_url(url, domains))
        .filter(|url| url.len() <= MAX_URL_LEN)
    {
        return Some(QrTarget {
            url,
            kind: QrKind::OfferPage,
        });
    }
    let own_search = |query: SearchQuery<'_>, want: SearchKind| {
        table
            .search_links(&offer.competitor, &query)
            .into_iter()
            .filter(|link| link.kind == want)
            .filter_map(|link| {
                let on_site = parts(&link.url).is_some_and(|p| on_domain(&p.host, domains));
                on_site.then_some(link.url)
            })
            .next()
    };
    if let Some(model) = model_text(product, offer)
        && let Some(url) = own_search(
            SearchQuery {
                text: Some(model),
                upc: None,
            },
            SearchKind::Text,
        )
    {
        return Some(QrTarget {
            url,
            kind: QrKind::SearchModel,
        });
    }
    own_search(
        SearchQuery {
            text: None,
            upc: Some(barcode_digits(product)),
        },
        SearchKind::Upc,
    )
    .map(|url| QrTarget {
        url,
        kind: QrKind::SearchUpc,
    })
}

/// The code as a picture: a square `size` modules wide (quiet zone
/// included) and the SVG path that draws its dark modules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrImage {
    pub size: usize,
    /// One rectangle per run of dark modules, in module units.
    pub path: String,
}

/// The QR code for `url`, at error correction level M. `None` if the URL
/// doesn't fit in a code.
pub fn qr_image(url: &str) -> Option<QrImage> {
    let code = QrCode::with_error_correction_level(url.as_bytes(), EcLevel::M).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let mut path = String::new();
    for (y, row) in colors.chunks(width).enumerate() {
        let mut x = 0;
        while x < row.len() {
            if row[x] != Color::Dark {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && row[x] == Color::Dark {
                x += 1;
            }
            let (left, top, run) = (start + QUIET_ZONE, y + QUIET_ZONE, x - start);
            path.push_str(&format!("M{left} {top}h{run}v1h-{run}z"));
        }
    }
    Some(QrImage {
        size: width + 2 * QUIET_ZONE,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use pms_core::{
        Cents, Gtin14, IdentityBasis, InStock, OfferChannel, RetailerId, Seller, SourceId,
    };
    use pms_policy::table;

    fn domains(list: &[&str]) -> Vec<String> {
        list.iter().map(|d| (*d).to_owned()).collect()
    }

    fn amazon() -> Vec<String> {
        domains(&["amazon.com"])
    }

    #[test]
    fn the_competitors_own_page_stays() {
        assert_eq!(
            clean_offer_url("https://www.amazon.com/dp/B09XS7JWHH", &amazon()).as_deref(),
            Some("https://www.amazon.com/dp/B09XS7JWHH")
        );
        // The bare domain counts, and so does any subdomain.
        assert_eq!(
            clean_offer_url("https://amazon.com/dp/B09XS7JWHH", &amazon()).as_deref(),
            Some("https://amazon.com/dp/B09XS7JWHH")
        );
        assert_eq!(
            clean_offer_url("https://smile.deals.amazon.com/dp/X", &amazon()).as_deref(),
            Some("https://smile.deals.amazon.com/dp/X")
        );
        // The host is lower-cased, the scheme too; the default port goes.
        assert_eq!(
            clean_offer_url("HTTPS://WWW.Amazon.COM:443/dp/X", &amazon()).as_deref(),
            Some("https://www.amazon.com/dp/X")
        );
    }

    #[test]
    fn tracking_parameters_go_and_the_others_stay_in_order() {
        let url = "https://www.amazon.com/dp/B09XS7JWHH?tag=deals-20&th=1&utm_source=news\
                   &utm_medium=email&ref=sr_1_1&psc=1&affid=7&clickid=9&gclid=a&fbclid=b\
                   &pf_rd_r=Z&UTM_CAMPAIGN=x&Tag=y#details";
        assert_eq!(
            clean_offer_url(url, &amazon()).as_deref(),
            Some("https://www.amazon.com/dp/B09XS7JWHH?th=1&psc=1")
        );
        // Nothing left to keep: no question mark.
        assert_eq!(
            clean_offer_url("https://www.amazon.com/dp/X?tag=a&utm_x=1&", &amazon()).as_deref(),
            Some("https://www.amazon.com/dp/X")
        );
        // Kept parameters are not re-encoded.
        assert_eq!(
            clean_offer_url("https://www.amazon.com/s?k=a%20b&tag=x", &amazon()).as_deref(),
            Some("https://www.amazon.com/s?k=a%20b")
        );
    }

    #[test]
    fn another_domain_is_refused() {
        for url in [
            "https://www.google.com/shopping/product/1",
            "https://evilamazon.com/dp/X",
            "https://amazon.com.evil.example/dp/X",
            "https://www.amazon.co/dp/X",
            "https://example.com/amazon.com/dp/X",
            "https://www.amazon.com@evil.example/dp/X",
            "https://evil.example/?u=www.amazon.com",
        ] {
            assert_eq!(clean_offer_url(url, &amazon()), None, "{url}");
        }
    }

    #[test]
    fn redirects_are_refused_even_on_the_competitors_domain() {
        for url in [
            "https://www.amazon.com/gp/r.html?url=https%3A%2F%2Fevil.example%2F",
            "https://www.amazon.com/dp/X?redirect=https://evil.example",
            "https://www.amazon.com/dp/X?u=anything",
            "https://www.amazon.com/dp/X?page=https%3A%2F%2Fevil.example",
            "https://www.amazon.com/dp/X?page=//evil.example",
            "https://www.amazon.com/redirect/abc",
            "https://www.amazon.com/click/abc?x=1",
            "https://www.amazon.com/a/Out/b",
        ] {
            assert_eq!(clean_offer_url(url, &amazon()), None, "{url}");
        }
    }

    #[test]
    fn unsafe_or_odd_urls_are_refused() {
        for url in [
            "",
            "   ",
            "http://www.amazon.com/dp/X",
            "javascript:alert(1)",
            "data:text/html,x",
            "//www.amazon.com/dp/X",
            "www.amazon.com/dp/X",
            "https://www.amazon.com:8443/dp/X",
            "https://www.amazon.com/dp/X y",
            "https://www.amazon.com/dp\\X",
            "https:///dp/X",
            "https://www.amazon.com..evil/dp/X",
            // A home page names no item.
            "https://www.amazon.com",
            "https://www.amazon.com/",
            "https://www.amazon.com/?tag=x",
        ] {
            assert_eq!(clean_offer_url(url, &amazon()), None, "{url:?}");
        }
    }

    fn product(model: Option<&str>) -> Product {
        let mut product = Product::bare(Gtin14::parse("00012345678905").unwrap());
        product.model = model.map(str::to_owned);
        product
    }

    fn offer(competitor: &str, url: Option<&str>) -> Offer {
        Offer {
            competitor: RetailerId::new(competitor).unwrap(),
            merchant_name: None,
            seller: Seller::FirstParty,
            price: Cents(12_999),
            shipping: None,
            in_stock: InStock::Yes,
            channel: OfferChannel::Online,
            url: url.map(str::to_owned),
            observed_at: Timestamp::UNIX_EPOCH,
            model: None,
            identity: IdentityBasis::ExactModel,
            deal_flags: Vec::new(),
            source: SourceId::Typed,
        }
    }

    #[test]
    fn the_target_is_the_offers_own_page_when_it_is_the_competitors() {
        let target = qr_target(
            table(),
            &offer(
                "amazon",
                Some("https://www.amazon.com/dp/B09XS7JWHH?tag=x-20&th=1"),
            ),
            &product(Some("WH-1000XM5")),
        );
        assert_eq!(
            target,
            Some(QrTarget {
                url: "https://www.amazon.com/dp/B09XS7JWHH?th=1".to_owned(),
                kind: QrKind::OfferPage,
            })
        );
    }

    #[test]
    fn otherwise_the_target_is_the_competitors_search_by_model() {
        for url in [
            None,
            Some("https://www.google.com/url?q=https://www.amazon.com/dp/X"),
            Some("https://www.amazon.com/gp/r.html?url=https%3A%2F%2Fevil.example"),
            Some("https://aggregator.example/go/123"),
            Some("javascript:alert(1)"),
            Some("https://www.amazon.com/"),
        ] {
            let target = qr_target(
                table(),
                &offer("amazon", url),
                &product(Some("WH-1000XM5 / x")),
            )
            .unwrap();
            assert_eq!(target.kind, QrKind::SearchModel, "{url:?}");
            assert_eq!(
                target.url, "https://www.amazon.com/s?k=WH-1000XM5%20%2F%20x",
                "{url:?}"
            );
        }
    }

    #[test]
    fn with_no_model_the_search_is_by_barcode_number() {
        let target = qr_target(table(), &offer("amazon", None), &product(None)).unwrap();
        assert_eq!(target.kind, QrKind::SearchUpc);
        assert_eq!(target.url, "https://www.amazon.com/s?k=012345678905");
        // A blank model counts as none; the competitor's model is used if it has one.
        let target = qr_target(table(), &offer("amazon", None), &product(Some("  "))).unwrap();
        assert_eq!(target.kind, QrKind::SearchUpc);
        let mut with_model = offer("amazon", None);
        with_model.model = Some("ABC-1".to_owned());
        let target = qr_target(table(), &with_model, &product(None)).unwrap();
        assert_eq!(target.kind, QrKind::SearchModel);
        assert_eq!(target.url, "https://www.amazon.com/s?k=ABC-1");
    }

    #[test]
    fn no_url_at_all_when_the_competitor_is_unknown() {
        assert_eq!(
            qr_target(
                table(),
                &offer("not-a-store", Some("https://www.not-a-store.com/p/1")),
                &product(Some("X"))
            ),
            None
        );
    }

    #[test]
    fn no_target_is_ever_a_search_engine_or_a_redirect() {
        // Every retailer's target, with and without a URL, stays on its own domain.
        for retailer in table().retailers() {
            for url in [None, Some("https://www.google.com/shopping/x")] {
                let offer = offer(retailer.id.as_str(), url);
                let Some(target) = qr_target(table(), &offer, &product(Some("MODEL-1"))) else {
                    continue;
                };
                let parts = parts(&target.url).unwrap();
                assert!(
                    on_domain(&parts.host, &retailer.domains),
                    "{}: {}",
                    retailer.id,
                    target.url
                );
                assert!(!target.url.contains("google."), "{}", target.url);
            }
        }
    }

    #[test]
    fn a_long_offer_url_gives_way_to_the_search() {
        let long = format!("https://www.amazon.com/dp/X?q={}", "a".repeat(MAX_URL_LEN));
        let target = qr_target(
            table(),
            &offer("amazon", Some(&long)),
            &product(Some("M-1")),
        )
        .unwrap();
        assert_eq!(target.kind, QrKind::SearchModel);
    }

    #[test]
    fn the_picture_has_its_finder_patterns_and_a_quiet_zone() {
        let image = qr_image("https://www.amazon.com/dp/B09XS7JWHH?th=1").unwrap();
        // Version 3 at level M: 29 modules, plus 4 either side.
        assert!(image.size >= 21 + 8, "{}", image.size);
        // Versions grow by 4 modules from 21.
        assert_eq!((image.size - 8) % 4, 1, "{}", image.size);
        // The first row starts with the finder pattern's 7 dark modules.
        assert!(image.path.starts_with("M4 4h7v1h-7z"), "{}", image.path);
        // Every run of dark modules lies inside the code, never in the quiet zone.
        assert!(
            image
                .path
                .bytes()
                .all(|b| b"MhvzH-0123456789 ".contains(&b))
        );
        for run in image.path.split('M').filter(|run| !run.is_empty()) {
            let (left, rest) = run.split_once(' ').unwrap();
            let (top, rest) = rest.split_once('h').unwrap();
            let (len, _) = rest.split_once('v').unwrap();
            let (left, top, len): (usize, usize, usize) = (
                left.parse().unwrap(),
                top.parse().unwrap(),
                len.parse().unwrap(),
            );
            assert!(left >= QUIET_ZONE && top >= QUIET_ZONE, "{run}");
            assert!(left + len <= image.size - QUIET_ZONE, "{run}");
            assert!(top < image.size - QUIET_ZONE, "{run}");
        }
    }

    #[test]
    fn a_url_too_long_for_a_code_gives_none() {
        assert_eq!(qr_image(&"a".repeat(4000)), None);
    }
}
