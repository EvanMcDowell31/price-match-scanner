# Third-party response fixtures

Real responses recorded on 2026-12-20 from the bench, for the parser tests in
`crates/pms-sources`. The bench lives outside this repo. Nothing here is
fetched again by the tests.

Test products (UPC-A, with the EAN-13 form being the same digits with a leading 0):

| Product | UPC-A | EAN-13 |
|---|---|---|
| Nutella hazelnut spread 13 oz | 009800895007 | 0009800895007 |
| Apple AirPods Pro 3 | 195950543698 | 0195950543698 |
| LEGO Botanicals Mini Orchid 10343 | 673419404235 | 0673419404235 |
| Crayola crayons 24 ct | 071662000240 | 0071662000240 |

## Files

| Files | What |
|---|---|
| `openfoodfacts-v2-<upc>.json` | Open Food Facts v2 `/api/v2/product/<gtin13>.json`, whole product (no `fields=` list). Found for Nutella and Crayola; `status: 0` "product not found" for the other two |
| `openfoodfacts-v3-009800895007.json` | The v3 shape for Nutella (`result.id`, `warnings`). The app uses v2; kept for comparison |
| `openproductsfacts-v2-<upc>.json` | Open Products Facts, same path. HTTP 404 with `status: 0`; for Crayola the text says "product found with a different product type: food" |
| `openprices-<upc>.json` | Open Prices `/api/v1/prices?product_code=<gtin13>`: 20 prices for Nutella, 1 for Crayola, none for the other two |
| `openprices-009800895007-12digit-query.json` | The same query with the 12-digit code: `total: 0`. Why the app never sends that form |
| `upcitemdb-<code>.json` | UPCitemdb trial `/prod/trial/lookup?upc=<code>`. Nutella was asked with 12, 13 and 14 digits (`009800895007`, `0009800895007`, `00009800895007`); the 12-digit response is the one the app sends |
| `*.headers.txt` | The response headers for the file of the same name (status line included) |

## Licence and attribution

Open Food Facts, Open Products Facts and Open Prices data is under the Open
Database Licence (ODbL) 1.0, with contributor-supplied content under the
Database Contents Licence. Credit: "Product data © Open Food Facts
contributors, ODbL" and "Prices: Open Prices (Open Food Facts), ODbL". Contributor user names are replaced by `contributor` (see below).

UPCitemdb responses are kept only as test inputs for the parser.

## What was changed

- **Open Food Facts family and Open Prices `.json`**: copies in which every
  contributor user name is replaced by `contributor`: the values of `creator`,
  `last_editor`, `last_modified_by`, `owner`, `editors` and the `editors_tags`,
  `informers_tags`, `photographers_tags`, `checkers_tags` and `correctors_tags`
  lists, each image's `uploader`, and the same names inside `teams`,
  `teams_tags` and the `data_sources` app labels. The rest of each body is
  byte-equal to the bench copy, and the JSON is still valid.
- **`*.headers.txt`**: copies without the `x-request-id` line. Nothing else was
  edited. No IP addresses, tokens or cookies appear in any header or body.
- **`upcitemdb-*.json` were trimmed** to the fields the parser reads (`ean`,
  `upc`, `title`, `brand`, `model`, `color`, `size`, `category`, `currency`,
  and per offer `merchant`, `domain`, `currency`, `list_price`, `price`,
  `shipping`, `condition`, `availability`, `updated_t`), dropping descriptions,
  image lists, dimensions, weights and recorded price ranges. Each offer's
  `link`, which was an UPCitemdb redirect with tracking ids, is replaced by
  `https://example.com/offer/<n>`. Values are otherwise as served, odd ones
  included (a `domain` that is a company name, `price: 0`, HTML entities in a
  merchant name, offers in CAD and GBP).
- **Not copied**: the CORS test results, the USDA FoodData Central calls (all
  returned 400), the Open Prices statistics and location listings, and the
  saved web pages.
