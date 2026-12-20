# Policy gaps

These are the gaps in the overlay format and the engine that the overlay reviews found and that are still open. Where two reviews found the same gap, they are merged into one entry. Each entry gives:

- the retailers;
- the words, quoted short from the research rows;
- what the app says today;
- what it should say;
- the change needed.

The wrong "Will match" verdicts come first. Unless an entry says otherwise, "today" means the committed table, an in-stock item with a matching model number, and a price seen in the last hour.

Already closed:

- Local ads now resolve against the stores the words cover, and carry the terms every competitor gets: stock, seller, categories and a distance in miles.
- Rule 3 reads the store side.
- H-E-B's and Home Depot's rows leave their own website open.
- RockAuto and Temu are in the registry.
- Best Buy's competitor window carries a note.

## Wrong "Will match" today

### 1. Partner sellers on the store's own website (Target)

- **Words:** "Target Plus partner items match only the same partner's lower Target.com price within 14 days and cannot match Target items".
- **Today:** Will match, at a Target store, for a Target.com price from a partner seller or from an unknown seller.
- **Should:** Check: ask whether the price is Target's own. The words don't cover a Target item against a partner's price.
- **Change:** a seller stance for `[own_site]` that turns a marketplace or unknown seller into a Check. Today `unstated` says nothing.

### 2. A proof form for one store side only (Home Depot)

- **Words:** "in store a screenshot or link is accepted"; "proof: ad, printout or website link (for Amazon, a screenshot or link)".
- **Today:** an Amazon screenshot is Will match on a homedepot.com order as well as in store. The Amazon rule's proof override reaches both sides.
- **Should:** Check on an online order, where the words name only a link.
- **Change:** a competitor `proof` override that names its store side.

### 3. Deals the shopper can't flag (most retailers)

- **Words, for example:**
  - Lowe's: "Buy 1 Get 1, Buy More Save More" and "advertising pricing errors or misprints".
  - Dick's: "items more than 80% off the retailer's regular price" and "trade-in offers".
  - Bass Pro Shops / Cabela's: "site-wide promotions on the qualifying website (e.g., 20% off anything)" and "special financing".
  - Tractor Supply: "subscribe-and-save pricing".
  - Home Depot: "bulk purchase and contractor or professional pricing".
  - Best Buy: "pre-orders" and "limited quantity".
  - Walmart: "gift-card-with-purchase ads".
- **Today:** Will match where the rest qualifies. No `DealKind` exists for these deals, so they read as regular prices.
- **Should:** Won't match once the shopper flags the deal.
- **Change:** a `DealKind` for each of these:
  - BOGO and buy-more-save-more;
  - free items and gift cards with purchase;
  - volume and contractor pricing;
  - misprints and pricing errors;
  - financing;
  - subscribe-and-save;
  - trade-ins;
  - site-wide promotions;
  - limited quantity;
  - pre-orders.

  Also an `exclude_deals` that reaches competitors' prices only. A policy-level exclusion also reaches the store's own website, so exclusions from a list of competitor pricing are left out today (Bass Pro's "loyalty program offers").

### 4. Event days the shopper doesn't flag (Staples, Office Depot)

- **Words:** "holiday sale offers including Black Friday and Cyber Monday" (both).
- **Today:** the offer is refused only when the shopper flags it as a limited-time event. An unflagged Amazon price seen on Black Friday 2026 is Will match at Staples. At Office Depot, the Check for its unpublished list hides it.
- **Should:** Check on those days: ask whether the price is a holiday sale offer.
- **Change:** a soft event-day rule, with dates and a Check, apart from blackouts.

### 5. Excluded categories (Walgreens, Michaels, Advance Auto Parts)

- **Words:**
  - Walgreens: "contact lenses, photo, pharmacy and health services".
  - Michaels: "technology products (including sewing machines)".
  - Advance: "engines, transmissions and commercial heavy-use products" and "commodity items facing global supply constraints (e.g., motor oil)".
- **Today:** Will match in a Walgreens store for a Walgreens.com price on contact lenses. At Michaels and Advance, Checks for other reasons hide it.
- **Should:** Won't match for those categories.
- **Change:**
  - a category deny-list, under `[own_site]` too;
  - categories for health and pharmacy, craft, automotive, toys and baby, pets, services and collectibles.

### 6. Unconfirmed entries in a competitor list (Academy, Dick's)

- **Words:**
  - Academy's notes: "the disclaimers page (Wayback 2026-11-19) lists Gander Outdoors". That page leaves out Dunham's Sports and Sportsman's Warehouse.
  - Dick's notes: the FAQ "adds Moosejaw and Edwin Watts and omits Scheels, Worldwide Golf Shops, Carl's Golfland and TGW".
- **Today:** Will match at Academy for Dunham's Sports, like any listed store.
- **Should:** Check for a store that one of the retailer's pages lists and another doesn't.
- **Change:** a mark for unconfirmed list entries, read as a Check.

### 7. Another of the store's own stores (Target, Walmart, Lowe's, Staples, Advance Auto Parts)

- **Words:**
  - Target: "other Target stores' in-store prices".
  - Walmart: "other Walmart or Neighborhood Market stores".
  - Lowe's: "prices at another Lowe's store or in another ZIP code".
  - Staples: "Staples.com: Staples in-store prices except for BOPIS orders".
  - Advance: "another Advance Auto Parts store's price".
- **Today:** an offer from the store itself is read as its website's price. That is Will match at Target. At Walmart (proof), Lowe's and Advance (own website unclear), a Check for other reasons hides it.
- **Should:** Won't match for another store's in-store price; the website's price as today.
- **Change:** a channel on the store's own offers (website or a store), and an `[own_site]` key that refuses the store channel.

### 8. Region and ship-to limits (Target, Walmart, JCPenney, Newegg, Fred Meyer, Home Depot)

- **Words:**
  - Target: "Target.com and app prices in Alaska and Hawaii".
  - Walmart: "Alaska, Hawaii, Puerto Rico".
  - JCPenney: "Alaska and Puerto Rico".
  - Newegg: "purchase made within the United States".
  - Fred Meyer: "must ship to an address within 20 miles of the Fred Meyer store".
  - Home Depot: "must ship to the shopper's location".
- **Today:** the app doesn't know where the shopper is. It shows these terms only as text, or as Info for Home Depot. A Target.com price is Will match at a Target store in Alaska.
- **Should:**
  - Won't match where the shopper is in an excluded place.
  - Check where the competitor's delivery area decides.
- **Change:** region and ship-to keys, and the shopper's state in the context.

## Other verdicts the words don't support

### 9. Instant rebates (Office Depot, Staples, Best Buy)

- **Words:**
  - Office Depot's notes: "the competitor's price after its instant savings, rebates and coupons".
  - Staples and Office Depot: "competitors' mail-in rebates".
  - Best Buy: "mail-in offers".
- **Today:** a price flagged as a rebate is Won't match at all three.
- **Should:** an instant rebate is Will match on the price after it. A mail-in rebate stays Won't.
- **Change:** split the `rebate` deal kind into instant and mail-in.

### 10. Conditional proof (Staples, JCPenney)

- **Words:**
  - Staples: "screenshots accepted if complete, legible and verifiable".
  - JCPenney: "photocopies and phone versions may be accepted".
- **Today:** Check `ProofFormatUnstated`, whose text says the policy doesn't say. That is slightly wrong.
- **Should:** a Check that gives the condition.
- **Change:** a `conditional` proof stance that carries the condition's words.

### 11. Online-only sellers (O'Reilly Auto Parts, Advance Auto Parts)

- **Words:**
  - O'Reilly: "online-only retailers".
  - Advance: "sellers that sell primarily or only online (e.g., Rock Auto, Amazon, Walmart Marketplace)".
- **Today:**
  - Amazon at O'Reilly is a Check (no list is published).
  - At Advance, RockAuto and Amazon are Won't match by name, but any other online-only seller is a Check.
- **Should:** Won't match for a retailer with no stores.
- **Change:** an "unnamed, with stores" target that reads the registry's `has_stores`. `any_with_stores` means any store at all, not the unnamed ones.

### 12. Competitors by kind of store (PetSmart, Lowe's)

- **Words:**
  - PetSmart: "competitor is a direct seller in pet specialty, grocery, pharmacy or big-box retail (store or official website)", plus the exclusions "closeout or discount outlets" and "price aggregators".
  - Lowe's: "auction sites and closeout or discount sites".
- **Today:** PetSmart reads Check `CompetitorListUnpublished` for every store it doesn't exclude by name, closeout outlets included. Before local ads were resolved, a closeout outlet's local ad was Will match there. The registry can't name closeout outlets or price aggregators.
- **Should:**
  - Won't match for closeout or discount outlets and price aggregators.
  - Check or Will for the four kinds PetSmart names.
- **Change:** store kinds in the registry, and a competitor scope by kind.

### 13. A printed ad from a store listed for its online prices (Michaels)

- **Words:** "Michaels.com orders only" (in each listed retailer's conditions).
- **Today:** the engine doesn't compare the offer's channel with a named rule. A listed retailer's printed ad is read as that retailer's online price. On a Michaels.com order, the Check for unstated proof hides this.
- **Should:** Won't match. The list covers online prices only.
- **Change:** check the offer's channel (online price or local ad) against the named rule.

### 14. Member-tier conditions (Bass Pro Shops / Cabela's)

- **Words:** "CLUB members get a further 5% off matches of other retailers' prices when paying with a CLUB card, CLUB Points or gift cards".
- **Today:** a CLUB member's price to ask is 5% lower whatever the payment.
- **Should:** take the 5% only with those payments, and say so.
- **Change:** a condition on member tiers, shown with the price.

### 15. Recurring blackouts (Fred Meyer)

- **Words:** "items advertised from Thanksgiving week through the following week".
- **Today:** typed as fixed 2026 dates. An ad from Thanksgiving week 2027 is not refused. It is a Check only because the policy is unconfirmed (and, for a local ad, because the distance is unknown).
- **Should:** Won't match every year.
- **Change:** a blackout kind for Thanksgiving week through the following week.

## Windows

### 16. Windows by store side (Michaels)

- **Words:** "Michaels.com orders only, within 7 days of purchase".
- **Today:** `windows()` gives the 7-day competitor window for a store purchase too. `Purchase` has no channel.
- **Should:** that window only for Michaels.com orders.
- **Change:** a channel on `Purchase`, and on the windows that need one.

### 17. Windows by category (Micro Center, Best Buy)

- **Words:**
  - Micro Center: "30 calendar days for most products; 15 for computers, tablets, processors, motherboards, drones, cameras, projectors, phones, 3D printers and scanners".
  - Best Buy: "14 days for activatable devices (Verizon 30)".
- **Today:** one length for every item. A computer from Micro Center gets 30 days, and an activatable device from Best Buy gets 15. Both dates are too late.
- **Should:** 15 days and 14 days.
- **Change:** window lengths by category.

### 18. Windows from the shipment date (Nordstrom)

- **Words:** "within 10 days of in-store purchase or shipment date".
- **Today:** counted from the purchase date, so a shipped order's window closes early.
- **Should:** count from the shipment date for a shipped order.
- **Change:** a `shipment` window start.

### 19. What an own-price adjustment excludes (Kohl's, Apple, Newegg, Home Depot, Menards, REI, Meijer)

- **Words:**
  - Kohl's: "clearance markdowns, Kohl's Cares merchandise, BOGO items, blackout periods Kohl's may set".
  - Apple: "limited-time price reductions" and "special sales events such as Black Friday".
  - Newegg: "FantasTech Sale, Black Friday, Cyber Monday, Doorbusters and Shell Shocker prices".
  - Home Depot: "clearance, special orders and promotional-event purchases are excluded".
  - Menards: "end-of-season discounts, closeout items and special promotions".
  - REI: "REI Outlet items".
  - Meijer: "special event days, limited quantities, mail-in rebate offers, supplemental ads, Black Friday ads and gift card promotions".
- **Today:** `windows()` offers the adjustment whatever was bought and whatever the later price is.
- **Should:** say which purchases and which later prices don't count.
- **Change:** deal kinds and blackouts on the own window, shown as notes on the card and the reminder.

## Not modeled

### 20. Competitor coupons (Publix, CVS, Albertsons)

- **Words:**
  - Publix: "coupons from nearby competitors (a list of which are posted at each Publix store)".
  - CVS: "does accept competitor coupon and transfer offers".
  - Albertsons: "We will accept only coupons issued by Us or the manufacturer of the relevant product."
- **Today:** nothing. Coupons aren't offers, and all three read Check because their rows have no price-match statement.
- **Should:** tell the shopper that Publix and CVS take some competitors' coupons, and that Albertsons takes none.
- **Change:** a coupon section in the format, and a line on the card.

## Found while fixing local ads

### 21. Location-specific offers (Office Depot)

- **Words:** "special orders, location-specific offers, gift card offers" (excluded). The row also says local stores' ads qualify.
- **Today:** a listed competitor's local ad is a Check because the list is unpublished. Nothing marks an ad as location-specific.
- **Should:** Won't match for an offer that only one location has.
- **Change:** a `DealKind` for location-specific offers.

### 22. The nearest store (Micro Center)

- **Words:** "competitor has it in stock (store competitors: at the store nearest your Micro Center)".
- **Today:** a Check for other reasons (no list is published). Nothing says that only the nearest store counts.
- **Should:** a Check that asks whether this is the competitor's store nearest the Micro Center.
- **Change:** a "nearest store" condition on `local_ads`, read as a Check, like `miles`.

### 23. The seller of a local ad (every retailer whose rules have a seller term)

- **Words:** for example Lowe's "third-party marketplace sellers (including Lowe's Marketplace products)".
- **Today:** a local ad with an unknown seller is a Check (`SellerUnconfirmed`), though a store's printed ad is its own. The app doesn't build local-ad offers yet.
- **Should:** no seller question for a local ad.
- **Change:** take a local ad's seller to be the store whose ad it is.
