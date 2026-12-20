# data/

## retailers.toml: the retailer registry

Every store or competitor the app can name: the 51 retailers that have a researched policy row, plus the competitors those rows name (57 more, including four named stores with no web site, eBay, which appears in exclusions, and RockAuto and Temu, which Advance and PetSmart refuse by name), 108 in all. The loader and resolver live in `pms-policy`.

Each `[[retailer]]` has:

| Key | Meaning |
| --- | --- |
| `id` | Lower-case words joined by hyphens, unique. For the 51 policy retailers it is the research row's own `id`. |
| `name` | Display name. |
| `domains` | Lower case, no scheme, no `www.`. The first is primary. Empty for a store with no site. |
| `aliases` | Other spellings, written naturally; the resolver normalises both sides. |
| `has_stores` | Sells this kind of merchandise in US stores a shopper can walk into. False for online-first retailers whose stores are a side format (Amazon), so a policy that matches only competitors with stores doesn't count them. |
| `wholesale_club` | Membership-price club (Costco, Sam's Club, BJ's). |
| `search` | Optional. `text` is an `https://` check-live link with one `{q}`, on one of the retailer's own domains. `upc` may hold a separate UPC search. |

A competitor entry resolves by its domain first (parent domains too), then by its normalised name against `name` and `aliases`. Two retailers may not share a domain or a normalised alias.

### Search templates are unverified

Every `search.text` is a URL format written from memory of each site's public search. **No template has been opened or checked.** All carry `verified = false` until the owner taps each one on a phone and confirms it lands on a search page. Where no format was known, `search` is left out. Nothing in this repo loads a retailer page.
