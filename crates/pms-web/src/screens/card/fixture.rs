//! TEST BUILDS ONLY (feature `test-clock`): offers for the end-to-end tests
//! to open. Until the lookup (T34) saves real offers there is nothing else
//! to show on a card. These are not an API and are not in the production
//! build; the ids are the only way to reach them.

use jiff::Timestamp;
use jiff::civil::Date;
use pms_core::{
    Cents, Channel, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product, RetailerId,
    Seller, SourceId,
};
use pms_policy::{Ctx, evaluate, table};

use crate::lookup::CardData;
use crate::route::OfferId;

/// A plain offer, with tracking parameters on its URL.
pub const PLAIN: &str = "test-fixture-card";
/// A product named like an attack, to see it shown as text.
pub const ESCAPING: &str = "test-fixture-escaping";
/// An offer whose URL is a redirect, so the QR falls back to a search.
pub const REDIRECT: &str = "test-fixture-redirect";

const ATTACK: &str = "<img src=x onerror=alert(1)>";

/// The fixed offer behind `id`, with a verdict from the real engine and the
/// real table, as of `today`; `None` for any other id.
pub fn seeded(id: &OfferId, today: Date) -> Option<CardData> {
    let url = match id.as_str() {
        PLAIN => {
            "https://www.amazon.com/dp/B09XS7JWHH?tag=deals-20&utm_source=news&th=1&ref=sr_1_1"
        }
        ESCAPING => "javascript:alert(1)",
        REDIRECT => "https://www.google.com/url?q=https://www.amazon.com/dp/B09XS7JWHH",
        _ => return None,
    };
    let now = Timestamp::now();
    let seen = Timestamp::from_second(now.as_second() - 2 * 60 * 60).ok()?;
    let mut product = Product::bare(Gtin14::parse("00012345678905").ok()?);
    product.brand = Some("Sony".to_owned());
    if id.as_str() == ESCAPING {
        product.name = Some(ATTACK.to_owned());
        product.model = Some(ATTACK.to_owned());
        product.brand = Some(ATTACK.to_owned());
    } else {
        product.name = Some("Wireless noise-cancelling headphones".to_owned());
        product.model = Some("WH-1000XM5".to_owned());
    }
    let offer = Offer {
        competitor: RetailerId::new("amazon").ok()?,
        merchant_name: Some(if id.as_str() == ESCAPING {
            ATTACK.to_owned()
        } else {
            "Amazon.com".to_owned()
        }),
        seller: Seller::FirstParty,
        price: Cents(27_999),
        shipping: Some(Cents::ZERO),
        in_stock: InStock::Yes,
        channel: OfferChannel::Online,
        url: Some(url.to_owned()),
        observed_at: seen,
        model: None,
        identity: IdentityBasis::ExactModel,
        deal_flags: Vec::new(),
        source: SourceId::Typed,
    };
    let store = RetailerId::new("best-buy").ok()?;
    let mut ctx = Ctx::new(today, now, Channel::InStore);
    ctx.utc_offset_mins = super::utc_offset_mins();
    let verdict = evaluate(table(), &store, &offer, &product, &ctx);
    Some(CardData {
        store,
        product,
        offer,
        verdict,
    })
}
