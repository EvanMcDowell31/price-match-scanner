//! The product's identity (docs/PLAN.md 1.3 step 4): what each source says
//! about the item, merged into one `Product` with `field_sources`.
//!
//! For each field the first source in [`ORDER`] with a usable value (not
//! blank) wins: what the user typed, then Open Food Facts, Open Products
//! Facts, Open Beauty Facts, UPCitemdb and Best Buy. A value the user typed
//! is never overwritten by a lookup.

use pms_core::{Gtin14, Product, ProductField, SourceId};

use crate::store::Covered;

/// Who wins a field, first to last.
pub(crate) const ORDER: [SourceId; 6] = [
    SourceId::Typed,
    SourceId::OpenFoodFacts,
    SourceId::OpenProductsFacts,
    SourceId::OpenBeautyFacts,
    SourceId::UpcItemDb,
    SourceId::BestBuy,
];

/// Every field, in the order `field_sources` lists them.
const FIELDS: [ProductField; 6] = [
    ProductField::Name,
    ProductField::Brand,
    ProductField::Model,
    ProductField::Size,
    ProductField::Color,
    ProductField::Category,
];

/// A source's place in [`ORDER`]; sources not in it come last.
fn rank(source: SourceId) -> usize {
    ORDER
        .iter()
        .position(|s| *s == source)
        .unwrap_or(ORDER.len())
}

fn value(product: &Product, field: ProductField) -> Option<&str> {
    match field {
        ProductField::Name => product.name.as_deref(),
        ProductField::Brand => product.brand.as_deref(),
        ProductField::Model => product.model.as_deref(),
        ProductField::Size => product.size.as_deref(),
        ProductField::Color => product.color.as_deref(),
        ProductField::Category => product.category.as_deref(),
    }
}

fn slot(product: &mut Product, field: ProductField) -> &mut Option<String> {
    match field {
        ProductField::Name => &mut product.name,
        ProductField::Brand => &mut product.brand,
        ProductField::Model => &mut product.model,
        ProductField::Size => &mut product.size,
        ProductField::Color => &mut product.color,
        ProductField::Category => &mut product.category,
    }
}

/// A value worth showing: trimmed, and not blank.
fn usable(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// One source's say about the product.
pub(crate) type Part = (SourceId, Product);

/// Merges `parts`: each field takes the first usable value by [`ORDER`]
/// (parts of the same rank keep their order), and `field_sources` names
/// that value's source, one entry per field that is set.
pub(crate) fn merge(gtin: &Gtin14, parts: &[Part]) -> Product {
    let mut ordered: Vec<&Part> = parts.iter().collect();
    ordered.sort_by_key(|(source, _)| rank(*source));
    let mut product = Product::bare(gtin.clone());
    for field in FIELDS {
        let winner = ordered
            .iter()
            .find_map(|(source, part)| usable(value(part, field)).map(|text| (*source, text)));
        if let Some((source, text)) = winner {
            *slot(&mut product, field) = Some(text.to_owned());
            product.field_sources.push((field, source));
        }
    }
    product
}

/// Splits a saved product into one part per source its `field_sources`
/// name. A field listed under several sources belongs to the first by
/// [`ORDER`]; a field listed under none is dropped, since nobody can say
/// where it came from.
pub(crate) fn parts_of(product: &Product) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for field in FIELDS {
        let Some(text) = value(product, field) else {
            continue;
        };
        let Some(source) = product
            .field_sources
            .iter()
            .filter(|(f, _)| *f == field)
            .map(|(_, source)| *source)
            .min_by_key(|source| rank(*source))
        else {
            continue;
        };
        let at = match parts.iter().position(|(s, _)| *s == source) {
            Some(at) => at,
            None => {
                parts.push((source, Product::bare(product.gtin14.clone())));
                parts.len() - 1
            }
        };
        if let Some((_, part)) = parts.get_mut(at) {
            *slot(part, field) = Some(text.to_owned());
            part.field_sources.push((field, source));
        }
    }
    parts
}

/// The product to show: the saved product's parts, with each source that
/// answered in this lookup replacing its own part ([`answered`]).
pub(crate) fn identity(
    gtin: &Gtin14,
    saved: Option<&Product>,
    answers: &[(SourceId, Option<Product>)],
) -> Product {
    merge(
        gtin,
        &answered(saved.map(parts_of).unwrap_or_default(), answers),
    )
}

/// `parts` with each source that answered replacing its own part (`None`:
/// it doesn't know the item, so what it said before goes). What the user
/// typed stays.
pub(crate) fn answered(mut parts: Vec<Part>, answers: &[(SourceId, Option<Product>)]) -> Vec<Part> {
    for (source, answer) in answers {
        if *source == SourceId::Typed {
            continue;
        }
        parts.retain(|(s, _)| s != source);
        if let Some(answer) = answer {
            parts.push((*source, answer.clone()));
        }
    }
    parts
}

/// A saved record's parts: its product's ([`parts_of`]), with what the
/// sources said under the user's fields (`covered`) back in their parts.
pub(crate) fn record_parts(product: &Product, covered: &[Covered]) -> Vec<Part> {
    let mut parts = parts_of(product);
    for covered in covered {
        if covered.source == SourceId::Typed {
            continue;
        }
        if !parts.iter().any(|(s, _)| *s == covered.source) {
            parts.push((covered.source, Product::bare(product.gtin14.clone())));
        }
        let Some((_, part)) = parts.iter_mut().find(|(s, _)| *s == covered.source) else {
            continue;
        };
        let slot = slot(part, covered.field);
        if slot.is_none() {
            *slot = Some(covered.value.clone());
            part.field_sources.push((covered.field, covered.source));
        }
    }
    parts
}

/// What a record keeps of `parts`: the merged product, and what each
/// source said under every field the user typed, so that clearing the
/// user's value shows the sources' again.
pub(crate) fn kept(gtin: &Gtin14, parts: &[Part]) -> (Product, Vec<Covered>) {
    let product = merge(gtin, parts);
    let mut ordered: Vec<&Part> = parts.iter().collect();
    ordered.sort_by_key(|(source, _)| rank(*source));
    let mut covered = Vec::new();
    for (field, winner) in &product.field_sources {
        if *winner != SourceId::Typed {
            continue;
        }
        for (source, part) in &ordered {
            if let Some(text) = usable(value(part, *field))
                && *source != SourceId::Typed
            {
                covered.push(Covered {
                    field: *field,
                    source: *source,
                    value: text.to_owned(),
                });
            }
        }
    }
    (product, covered)
}

/// A saved record's product and covered values once the user's own values
/// are those `typed` carries ([`SourceId::Typed`] in its `field_sources`):
/// under a field the user no longer types, the sources' value is back.
pub(crate) fn retyped(
    product: &Product,
    covered: &[Covered],
    typed: &Product,
) -> (Product, Vec<Covered>) {
    let mut parts = record_parts(product, covered);
    parts.retain(|(source, _)| *source != SourceId::Typed);
    parts.extend(
        parts_of(typed)
            .into_iter()
            .filter(|(source, _)| *source == SourceId::Typed),
    );
    kept(&product.gtin14, &parts)
}

/// Whether the product says anything beyond its barcode.
pub(crate) fn is_known(product: &Product) -> bool {
    FIELDS
        .iter()
        .any(|field| usable(value(product, *field)).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProductField::{Brand, Category, Color, Model, Name, Size};
    use SourceId::{
        BestBuy, Keepa, OpenBeautyFacts, OpenFoodFacts, OpenProductsFacts, Typed, UpcItemDb,
    };

    fn gtin() -> Gtin14 {
        Gtin14::parse("00012345678905").unwrap()
    }

    fn part(source: SourceId, fields: &[(ProductField, &str)]) -> Part {
        let mut product = Product::bare(gtin());
        for (field, text) in fields {
            *slot(&mut product, *field) = Some((*text).to_owned());
            product.field_sources.push((*field, source));
        }
        (source, product)
    }

    /// What a merged product says: each set field, its value and source.
    fn said(product: &Product) -> Vec<(ProductField, String, SourceId)> {
        product
            .field_sources
            .iter()
            .map(|(field, source)| {
                (
                    *field,
                    value(product, *field).unwrap_or("<unset>").to_owned(),
                    *source,
                )
            })
            .collect()
    }

    fn want(rows: &[(ProductField, &str, SourceId)]) -> Vec<(ProductField, String, SourceId)> {
        rows.iter()
            .map(|(field, text, source)| (*field, (*text).to_owned(), *source))
            .collect()
    }

    #[test]
    fn each_field_takes_the_first_usable_value_in_order() {
        type Case<'a> = (&'a str, Vec<Part>, Vec<(ProductField, &'a str, SourceId)>);
        let cases: Vec<Case> = vec![
            ("nothing known", vec![], vec![]),
            (
                "name from Open Food Facts, model from Best Buy",
                vec![
                    part(
                        BestBuy,
                        &[
                            (Name, "Sony WH1000XM5 Headphones"),
                            (Model, "WH1000XM5/B"),
                            (Category, "Headphones"),
                        ],
                    ),
                    part(OpenFoodFacts, &[(Name, "Headphones"), (Brand, "Sony")]),
                ],
                vec![
                    (Name, "Headphones", OpenFoodFacts),
                    (Brand, "Sony", OpenFoodFacts),
                    (Model, "WH1000XM5/B", BestBuy),
                    (Category, "Headphones", BestBuy),
                ],
            ),
            (
                "the order is the plan's, whatever order the answers came in",
                vec![
                    part(BestBuy, &[(Size, "1 ct")]),
                    part(UpcItemDb, &[(Size, "1 each"), (Color, "Black")]),
                    part(OpenBeautyFacts, &[(Size, "50 ml")]),
                    part(OpenProductsFacts, &[(Size, "2 pack")]),
                ],
                vec![
                    (Size, "2 pack", OpenProductsFacts),
                    (Color, "Black", UpcItemDb),
                ],
            ),
            (
                "blank values are not usable",
                vec![
                    part(OpenFoodFacts, &[(Name, "   "), (Brand, "")]),
                    part(UpcItemDb, &[(Name, " Drill "), (Brand, "DeWalt")]),
                ],
                vec![(Name, "Drill", UpcItemDb), (Brand, "DeWalt", UpcItemDb)],
            ),
            (
                "what the user typed always wins",
                vec![
                    part(OpenFoodFacts, &[(Model, "ABC")]),
                    part(BestBuy, &[(Model, "ABC-1")]),
                    part(Typed, &[(Model, "ABC-123")]),
                ],
                vec![(Model, "ABC-123", Typed)],
            ),
            (
                "a typed blank does not hide the sources",
                vec![
                    part(Typed, &[(Brand, " ")]),
                    part(BestBuy, &[(Brand, "Sony")]),
                ],
                vec![(Brand, "Sony", BestBuy)],
            ),
            (
                "sources outside the order come last",
                vec![
                    part(Keepa, &[(Name, "From Keepa"), (Color, "Red")]),
                    part(BestBuy, &[(Name, "From Best Buy")]),
                ],
                vec![(Name, "From Best Buy", BestBuy), (Color, "Red", Keepa)],
            ),
        ];
        for (what, parts, rows) in cases {
            let merged = merge(&gtin(), &parts);
            assert_eq!(said(&merged), want(&rows), "{what}");
            assert_eq!(merged.gtin14, gtin(), "{what}");
        }
    }

    #[test]
    fn saved_products_split_by_their_field_sources() {
        let (_, saved) = part(OpenFoodFacts, &[(Name, "Headphones"), (Brand, "Sony")]);
        let mut saved = saved;
        saved.model = Some("WH-1000XM5".to_owned());
        saved.field_sources.push((Model, Typed));
        // A field with no source can't be placed, and a field listed twice
        // belongs to the first source in the order.
        saved.color = Some("Black".to_owned());
        saved.field_sources.push((Name, Typed));
        let parts = parts_of(&saved);
        let sources: Vec<SourceId> = parts.iter().map(|(s, _)| *s).collect();
        assert_eq!(sources, vec![Typed, OpenFoodFacts]);
        assert_eq!(
            said(&merge(&gtin(), &parts)),
            want(&[
                (Name, "Headphones", Typed),
                (Brand, "Sony", OpenFoodFacts),
                (Model, "WH-1000XM5", Typed),
            ])
        );
    }

    #[test]
    fn answers_replace_what_their_source_said_before_and_never_what_was_typed() {
        let saved = merge(
            &gtin(),
            &[
                part(OpenFoodFacts, &[(Name, "Old name")]),
                part(UpcItemDb, &[(Brand, "Old brand"), (Color, "Blue")]),
                part(BestBuy, &[(Model, "OLD-1")]),
                part(Typed, &[(Size, "12 oz")]),
            ],
        );
        type Case<'a> = (
            &'a str,
            Vec<(SourceId, Option<Product>)>,
            Vec<(ProductField, &'a str, SourceId)>,
        );
        let cases: Vec<Case> = vec![
            (
                "no answers: the saved product",
                vec![],
                vec![
                    (Name, "Old name", OpenFoodFacts),
                    (Brand, "Old brand", UpcItemDb),
                    (Model, "OLD-1", BestBuy),
                    (Size, "12 oz", Typed),
                    (Color, "Blue", UpcItemDb),
                ],
            ),
            (
                "a new answer replaces its source's old one",
                vec![(
                    UpcItemDb,
                    Some(part(UpcItemDb, &[(Brand, "New brand"), (Size, "16 oz")]).1),
                )],
                vec![
                    (Name, "Old name", OpenFoodFacts),
                    (Brand, "New brand", UpcItemDb),
                    (Model, "OLD-1", BestBuy),
                    (Size, "12 oz", Typed),
                ],
            ),
            (
                "a source that no longer knows the item takes its fields with it",
                vec![(BestBuy, None)],
                vec![
                    (Name, "Old name", OpenFoodFacts),
                    (Brand, "Old brand", UpcItemDb),
                    (Size, "12 oz", Typed),
                    (Color, "Blue", UpcItemDb),
                ],
            ),
            (
                "a lookup never types",
                vec![
                    (Typed, None),
                    (Typed, Some(part(Typed, &[(Size, "1 lb")]).1)),
                ],
                vec![
                    (Name, "Old name", OpenFoodFacts),
                    (Brand, "Old brand", UpcItemDb),
                    (Model, "OLD-1", BestBuy),
                    (Size, "12 oz", Typed),
                    (Color, "Blue", UpcItemDb),
                ],
            ),
        ];
        for (what, answers, rows) in cases {
            let product = identity(&gtin(), Some(&saved), &answers);
            assert_eq!(said(&product), want(&rows), "{what}");
        }
        let fresh = identity(
            &gtin(),
            None,
            &[(OpenFoodFacts, Some(part(OpenFoodFacts, &[(Name, "N")]).1))],
        );
        assert_eq!(said(&fresh), want(&[(Name, "N", OpenFoodFacts)]));
    }

    #[test]
    fn what_the_user_typed_over_stays_under_it_until_they_clear_it() {
        let brand = |source, text: &str| Covered {
            field: Brand,
            source,
            value: text.to_owned(),
        };
        let saved = merge(
            &gtin(),
            &[
                part(OpenFoodFacts, &[(Name, "Gadget"), (Brand, "Acme")]),
                part(UpcItemDb, &[(Model, "X-1")]),
            ],
        );
        let (typed, under) = retyped(&saved, &[], &part(Typed, &[(Brand, "Mine")]).1);
        assert_eq!(
            said(&typed),
            want(&[
                (Name, "Gadget", OpenFoodFacts),
                (Brand, "Mine", Typed),
                (Model, "X-1", UpcItemDb),
            ])
        );
        assert_eq!(under, vec![brand(OpenFoodFacts, "Acme")]);

        // A source that answers again says what lies under the user's
        // brand; one that no longer knows the item takes its value away.
        let upc = part(UpcItemDb, &[(Brand, "Acme Co"), (Model, "X-1")]).1;
        let parts = answered(record_parts(&typed, &under), &[(UpcItemDb, Some(upc))]);
        let (again, under) = kept(&gtin(), &parts);
        assert_eq!(again, typed);
        assert_eq!(
            under,
            vec![brand(OpenFoodFacts, "Acme"), brand(UpcItemDb, "Acme Co")]
        );
        let parts = answered(record_parts(&again, &under), &[(OpenFoodFacts, None)]);
        assert_eq!(kept(&gtin(), &parts).1, vec![brand(UpcItemDb, "Acme Co")]);

        // Cleared, the first source's brand is back, with nothing under it.
        let (cleared, under) = retyped(&again, &under, &Product::bare(gtin()));
        assert_eq!(cleared, saved);
        assert!(under.is_empty());
    }

    #[test]
    fn a_product_is_known_once_any_field_is_set() {
        assert!(!is_known(&Product::bare(gtin())));
        assert!(!is_known(&part(OpenFoodFacts, &[(Name, "  ")]).1));
        assert!(is_known(&part(OpenFoodFacts, &[(Category, "Snacks")]).1));
    }
}
