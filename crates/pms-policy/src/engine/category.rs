//! Rule 8's closed category vocabulary, and a cautious reader for the
//! category text the sources give (docs/PLAN.md 4.1).
//!
//! A competitor rule names the classes it matches by [`Category::name`]. A
//! product's class comes from its source's category text: a path such as
//! "Electronics > Televisions & Video > Televisions" (UPCitemdb, Best Buy)
//! or a single phrase such as "breakfast cereals" (Open Food Facts). The
//! reader names a class only when the words leave no doubt, and gives `None`
//! otherwise: the engine then asks for a check rather than refusing.

use serde::{Deserialize, Serialize};

/// A class of goods a competitor rule can limit matching to. The kinds of
/// home electronics sit inside [`Category::HomeElectronics`]; the other
/// classes stand alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    HomeElectronics,
    Tv,
    Audio,
    Computers,
    Phones,
    Cameras,
    VideoGames,
    Home,
    Apparel,
    Grocery,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::HomeElectronics,
        Category::Tv,
        Category::Audio,
        Category::Computers,
        Category::Phones,
        Category::Cameras,
        Category::VideoGames,
        Category::Home,
        Category::Apparel,
        Category::Grocery,
    ];

    /// The name overlays use, and serde's.
    pub fn name(self) -> &'static str {
        match self {
            Category::HomeElectronics => "home_electronics",
            Category::Tv => "tv",
            Category::Audio => "audio",
            Category::Computers => "computers",
            Category::Phones => "phones",
            Category::Cameras => "cameras",
            Category::VideoGames => "video_games",
            Category::Home => "home",
            Category::Apparel => "apparel",
            Category::Grocery => "grocery",
        }
    }

    /// The class with exactly this name.
    pub fn from_name(name: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The class as reasons name it.
    pub fn label(self) -> &'static str {
        match self {
            Category::HomeElectronics => "home electronics",
            Category::Tv => "TVs",
            Category::Audio => "audio",
            Category::Computers => "computers",
            Category::Phones => "phones",
            Category::Cameras => "cameras",
            Category::VideoGames => "video games",
            Category::Home => "home goods",
            Category::Apparel => "apparel",
            Category::Grocery => "groceries",
        }
    }

    /// The broader class this one is part of.
    pub fn parent(self) -> Option<Category> {
        match self {
            Category::Tv
            | Category::Audio
            | Category::Computers
            | Category::Phones
            | Category::Cameras
            | Category::VideoGames => Some(Category::HomeElectronics),
            Category::HomeElectronics | Category::Home | Category::Apparel | Category::Grocery => {
                None
            }
        }
    }

    /// True when every item of this class is of `other` too.
    pub fn within(self, other: Category) -> bool {
        self == other || self.parent() == Some(other)
    }

    /// The class a source's category text puts an item in, or `None` when
    /// its words leave doubt. A path's segments run from broad to specific,
    /// split at `>`.
    ///
    /// The most specific segment that says anything decides. A segment for
    /// an accessory, a part or a service, or one naming classes with nothing
    /// in common, decides `None`. A deciding segment above the last one is a
    /// department, so it gives only the broadest class ("TV & Home Theater"
    /// holds sound bars too). A broader segment naming one class of another
    /// kind, or any segment naming a department outside the vocabulary
    /// (pets, toys, health and beauty), also gives `None`.
    pub fn classify(text: &str) -> Option<Category> {
        let segments: Vec<Segment> = text
            .split(['>', '›', '»'])
            .filter(|s| !s.trim().is_empty())
            .map(Segment::read)
            .collect();
        if segments.iter().any(|s| s.outside) {
            return None;
        }
        let (at, decider) = segments
            .iter()
            .enumerate()
            .rev()
            .find(|(_, s)| s.not || !s.classes.is_empty())?;
        if decider.not {
            return None;
        }
        let class = union(&decider.classes)?;
        let class = if at + 1 == segments.len() {
            class
        } else {
            class.root()
        };
        let agrees = segments[..at]
            .iter()
            .filter(|s| !s.not)
            .filter_map(|s| union(&s.classes))
            .all(|c| c.root() == class.root());
        agrees.then_some(class)
    }

    /// The broadest class this one is part of: itself when it has no parent.
    fn root(self) -> Category {
        self.parent().unwrap_or(self)
    }
}

/// A rule's category as the overlay wrote it: a name, with spaces or
/// hyphens for underscores, or a label ("home electronics", "TVs").
pub(super) fn named(text: &str) -> Option<Category> {
    let text = text.trim();
    let snake: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c == ' ' || c == '-' { '_' } else { c })
        .collect();
    Category::from_name(&snake).or_else(|| {
        Category::ALL
            .into_iter()
            .find(|c| c.label().eq_ignore_ascii_case(text))
    })
}

/// The narrowest class holding all of `classes`, if they have one.
fn union(classes: &[Category]) -> Option<Category> {
    let (first, rest) = classes.split_first()?;
    rest.iter().try_fold(*first, |acc, &c| {
        if acc == c {
            Some(acc)
        } else if acc.root() == c.root() {
            Some(acc.root())
        } else {
            None
        }
    })
}

/// What a word or phrase says about the item.
#[derive(Clone, Copy, Debug)]
enum Hit {
    /// The item is of this class.
    Class(Category),
    /// The item goes with a class but isn't of it: an accessory, a part, a
    /// service, a container. Jewelry and garden goods, which share a
    /// department name with apparel and home goods, are read the same way.
    Not,
    /// A department outside the vocabulary.
    Outside,
}

/// What one segment of a category path says.
#[derive(Default)]
struct Segment {
    classes: Vec<Category>,
    not: bool,
    outside: bool,
}

impl Segment {
    /// Matches the longest phrase first, so "stand mixer" is home goods
    /// although "stand" alone is an accessory.
    fn read(text: &str) -> Segment {
        let words = words(text);
        let mut segment = Segment::default();
        let mut at = 0;
        while at < words.len() {
            let mut step = 1;
            for n in (1..=2.min(words.len() - at)).rev() {
                let phrase = words[at..at + n].join(" ");
                if let Some(&(_, hit)) = LEXICON.iter().find(|(p, _)| *p == phrase) {
                    match hit {
                        Hit::Class(c) => segment.classes.push(c),
                        Hit::Not => segment.not = true,
                        Hit::Outside => segment.outside = true,
                    }
                    step = n;
                    break;
                }
            }
            at += step;
        }
        segment
    }
}

/// Words that only join a segment's names.
const FILLERS: [&str; 6] = ["and", "amp", "the", "for", "of", "with"];

/// Lower-case singular words, without fillers.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| singular(&w.to_lowercase()))
        .filter(|w| !FILLERS.contains(&w.as_str()))
        .collect()
}

/// "TVs" and "televisions" read "tv"; "accessories" reads "accessory";
/// "boxes" reads "box"; "shoes" reads "shoe".
fn singular(word: &str) -> String {
    match word {
        "television" | "televisions" => return "tv".to_owned(),
        "movies" | "hoodies" => return word.trim_end_matches('s').to_owned(),
        "christmas" => return word.to_owned(),
        _ => {}
    }
    if let Some(stem) = word.strip_suffix("ies")
        && stem.len() >= 2
    {
        return format!("{stem}y");
    }
    for (ending, keep) in [("ches", "ch"), ("shes", "sh"), ("sses", "ss"), ("xes", "x")] {
        if let Some(stem) = word.strip_suffix(ending) {
            return format!("{stem}{keep}");
        }
    }
    if let Some(stem) = word.strip_suffix('s')
        && stem.len() >= 2
        && !stem.ends_with(['s', 'u', 'i'])
    {
        return stem.to_owned();
    }
    word.to_owned()
}

/// Words and phrases as [`words`] reads them. Only words that leave no
/// doubt name a class: "tablet" (pills too), "coffee" (makers too),
/// "monitor" (baby monitors too) and plain "home" name none.
const LEXICON: &[(&str, Hit)] = &[
    // Home electronics, the department.
    ("electronic", Hit::Class(Category::HomeElectronics)),
    ("home theater", Hit::Class(Category::HomeElectronics)),
    ("home theatre", Hit::Class(Category::HomeElectronics)),
    ("tv", Hit::Class(Category::Tv)),
    ("hdtv", Hit::Class(Category::Tv)),
    ("audio", Hit::Class(Category::Audio)),
    ("headphone", Hit::Class(Category::Audio)),
    ("earbud", Hit::Class(Category::Audio)),
    ("earphone", Hit::Class(Category::Audio)),
    ("speaker", Hit::Class(Category::Audio)),
    ("sound bar", Hit::Class(Category::Audio)),
    ("soundbar", Hit::Class(Category::Audio)),
    ("stereo", Hit::Class(Category::Audio)),
    ("turntable", Hit::Class(Category::Audio)),
    ("record player", Hit::Class(Category::Audio)),
    ("subwoofer", Hit::Class(Category::Audio)),
    ("computer", Hit::Class(Category::Computers)),
    ("laptop", Hit::Class(Category::Computers)),
    ("desktop", Hit::Class(Category::Computers)),
    ("chromebook", Hit::Class(Category::Computers)),
    ("macbook", Hit::Class(Category::Computers)),
    ("ipad", Hit::Class(Category::Computers)),
    ("pc", Hit::Class(Category::Computers)),
    ("printer", Hit::Class(Category::Computers)),
    ("phone", Hit::Class(Category::Phones)),
    ("smartphone", Hit::Class(Category::Phones)),
    ("cellphone", Hit::Class(Category::Phones)),
    ("iphone", Hit::Class(Category::Phones)),
    ("camera", Hit::Class(Category::Cameras)),
    ("camcorder", Hit::Class(Category::Cameras)),
    ("video game", Hit::Class(Category::VideoGames)),
    ("videogame", Hit::Class(Category::VideoGames)),
    ("gaming", Hit::Class(Category::VideoGames)),
    ("playstation", Hit::Class(Category::VideoGames)),
    ("xbox", Hit::Class(Category::VideoGames)),
    ("nintendo", Hit::Class(Category::VideoGames)),
    // Home goods.
    ("kitchen", Hit::Class(Category::Home)),
    ("dining", Hit::Class(Category::Home)),
    ("cookware", Hit::Class(Category::Home)),
    ("bakeware", Hit::Class(Category::Home)),
    ("dinnerware", Hit::Class(Category::Home)),
    ("drinkware", Hit::Class(Category::Home)),
    ("flatware", Hit::Class(Category::Home)),
    ("kitchenware", Hit::Class(Category::Home)),
    ("cutlery", Hit::Class(Category::Home)),
    ("utensil", Hit::Class(Category::Home)),
    ("houseware", Hit::Class(Category::Home)),
    ("home decor", Hit::Class(Category::Home)),
    ("home décor", Hit::Class(Category::Home)),
    ("decor", Hit::Class(Category::Home)),
    ("décor", Hit::Class(Category::Home)),
    ("home good", Hit::Class(Category::Home)),
    ("living room", Hit::Class(Category::Home)),
    ("furniture", Hit::Class(Category::Home)),
    ("bedding", Hit::Class(Category::Home)),
    ("mattress", Hit::Class(Category::Home)),
    ("pillow", Hit::Class(Category::Home)),
    ("blanket", Hit::Class(Category::Home)),
    ("comforter", Hit::Class(Category::Home)),
    ("duvet", Hit::Class(Category::Home)),
    ("bath", Hit::Class(Category::Home)),
    ("towel", Hit::Class(Category::Home)),
    ("curtain", Hit::Class(Category::Home)),
    ("rug", Hit::Class(Category::Home)),
    ("lamp", Hit::Class(Category::Home)),
    ("lighting", Hit::Class(Category::Home)),
    ("vacuum", Hit::Class(Category::Home)),
    ("small appliance", Hit::Class(Category::Home)),
    ("blender", Hit::Class(Category::Home)),
    ("toaster", Hit::Class(Category::Home)),
    ("microwave", Hit::Class(Category::Home)),
    ("kettle", Hit::Class(Category::Home)),
    ("fryer", Hit::Class(Category::Home)),
    ("cooker", Hit::Class(Category::Home)),
    ("coffeemaker", Hit::Class(Category::Home)),
    ("coffee maker", Hit::Class(Category::Home)),
    ("espresso maker", Hit::Class(Category::Home)),
    ("espresso machine", Hit::Class(Category::Home)),
    ("soda maker", Hit::Class(Category::Home)),
    ("stand mixer", Hit::Class(Category::Home)),
    ("hand mixer", Hit::Class(Category::Home)),
    ("food processor", Hit::Class(Category::Home)),
    ("food storage", Hit::Class(Category::Home)),
    // Apparel.
    ("apparel", Hit::Class(Category::Apparel)),
    ("clothing", Hit::Class(Category::Apparel)),
    ("clothe", Hit::Class(Category::Apparel)),
    ("shirt", Hit::Class(Category::Apparel)),
    ("tshirt", Hit::Class(Category::Apparel)),
    ("blouse", Hit::Class(Category::Apparel)),
    ("pant", Hit::Class(Category::Apparel)),
    ("jean", Hit::Class(Category::Apparel)),
    ("legging", Hit::Class(Category::Apparel)),
    ("skirt", Hit::Class(Category::Apparel)),
    ("dress", Hit::Class(Category::Apparel)),
    ("suit", Hit::Class(Category::Apparel)),
    ("jacket", Hit::Class(Category::Apparel)),
    ("sweater", Hit::Class(Category::Apparel)),
    ("sweatshirt", Hit::Class(Category::Apparel)),
    ("hoodie", Hit::Class(Category::Apparel)),
    ("sock", Hit::Class(Category::Apparel)),
    ("underwear", Hit::Class(Category::Apparel)),
    ("bra", Hit::Class(Category::Apparel)),
    ("lingerie", Hit::Class(Category::Apparel)),
    ("pajama", Hit::Class(Category::Apparel)),
    ("pyjama", Hit::Class(Category::Apparel)),
    ("sleepwear", Hit::Class(Category::Apparel)),
    ("outerwear", Hit::Class(Category::Apparel)),
    ("activewear", Hit::Class(Category::Apparel)),
    ("swimwear", Hit::Class(Category::Apparel)),
    ("swimsuit", Hit::Class(Category::Apparel)),
    ("shoe", Hit::Class(Category::Apparel)),
    ("boot", Hit::Class(Category::Apparel)),
    ("sneaker", Hit::Class(Category::Apparel)),
    ("sandal", Hit::Class(Category::Apparel)),
    ("slipper", Hit::Class(Category::Apparel)),
    ("footwear", Hit::Class(Category::Apparel)),
    // Groceries.
    ("grocery", Hit::Class(Category::Grocery)),
    ("food", Hit::Class(Category::Grocery)),
    ("beverage", Hit::Class(Category::Grocery)),
    ("drink", Hit::Class(Category::Grocery)),
    ("snack", Hit::Class(Category::Grocery)),
    ("cereal", Hit::Class(Category::Grocery)),
    ("candy", Hit::Class(Category::Grocery)),
    ("chocolate", Hit::Class(Category::Grocery)),
    ("confectionery", Hit::Class(Category::Grocery)),
    ("juice", Hit::Class(Category::Grocery)),
    ("soda", Hit::Class(Category::Grocery)),
    ("dairy", Hit::Class(Category::Grocery)),
    ("cheese", Hit::Class(Category::Grocery)),
    ("yogurt", Hit::Class(Category::Grocery)),
    ("yoghurt", Hit::Class(Category::Grocery)),
    ("condiment", Hit::Class(Category::Grocery)),
    ("cracker", Hit::Class(Category::Grocery)),
    ("sweetener", Hit::Class(Category::Grocery)),
    ("seasoning", Hit::Class(Category::Grocery)),
    // Goes with a class but isn't of it.
    ("accessory", Hit::Not),
    ("mount", Hit::Not),
    ("bracket", Hit::Not),
    ("stand", Hit::Not),
    ("cable", Hit::Not),
    ("cord", Hit::Not),
    ("antenna", Hit::Not),
    ("remote", Hit::Not),
    ("adapter", Hit::Not),
    ("charger", Hit::Not),
    ("case", Hit::Not),
    ("cover", Hit::Not),
    ("protector", Hit::Not),
    ("skin", Hit::Not),
    ("part", Hit::Not),
    ("replacement", Hit::Not),
    ("filter", Hit::Not),
    ("battery", Hit::Not),
    ("warranty", Hit::Not),
    ("protection", Hit::Not),
    ("subscription", Hit::Not),
    ("service", Hit::Not),
    ("gift", Hit::Not),
    ("card", Hit::Not),
    ("tray", Hit::Not),
    ("cart", Hit::Not),
    ("bag", Hit::Not),
    ("rack", Hit::Not),
    ("holder", Hit::Not),
    ("organizer", Hit::Not),
    ("container", Hit::Not),
    ("dispenser", Hit::Not),
    ("maker", Hit::Not),
    ("machine", Hit::Not),
    ("scale", Hit::Not),
    ("thermometer", Hit::Not),
    ("warmer", Hit::Not),
    ("dehydrator", Hit::Not),
    ("coaster", Hit::Not),
    ("bowl", Hit::Not),
    ("paper", Hit::Not),
    ("major appliance", Hit::Not),
    ("jewelry", Hit::Not),
    ("jewellery", Hit::Not),
    ("watch", Hit::Not),
    ("garden", Hit::Not),
    ("gardening", Hit::Not),
    ("outdoor", Hit::Not),
    ("tobacco", Hit::Not),
    ("cigarette", Hit::Not),
    // Departments outside the vocabulary.
    ("pet", Hit::Outside),
    ("dog", Hit::Outside),
    ("cat", Hit::Outside),
    ("animal", Hit::Outside),
    ("toy", Hit::Outside),
    ("costume", Hit::Outside),
    ("seasonal", Hit::Outside),
    ("christmas", Hit::Outside),
    ("halloween", Hit::Outside),
    ("holiday", Hit::Outside),
    ("patio", Hit::Outside),
    ("improvement", Hit::Outside),
    ("household", Hit::Outside),
    ("office", Hit::Outside),
    ("car", Hit::Outside),
    ("automotive", Hit::Outside),
    ("vehicle", Hit::Outside),
    ("beauty", Hit::Outside),
    ("cosmetic", Hit::Outside),
    ("makeup", Hit::Outside),
    ("nail", Hit::Outside),
    ("hair", Hit::Outside),
    ("body", Hit::Outside),
    ("personal care", Hit::Outside),
    ("health", Hit::Outside),
    ("pharmacy", Hit::Outside),
    ("vitamin", Hit::Outside),
    ("supplement", Hit::Outside),
    ("medical", Hit::Outside),
    ("movie", Hit::Outside),
    ("music", Hit::Outside),
    ("musical", Hit::Outside),
    ("book", Hit::Outside),
    ("software", Hit::Outside),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every word of the lexicon is one [`words`] can produce, and no phrase
    /// is listed twice.
    #[test]
    fn the_lexicon_is_in_reading_form() {
        let mut seen = std::collections::BTreeSet::new();
        for (phrase, _) in LEXICON {
            assert!(seen.insert(*phrase), "{phrase} listed twice");
            let parts: Vec<&str> = phrase.split(' ').collect();
            assert!(parts.len() <= 2, "{phrase}: phrases are one or two words");
            assert_eq!(words(phrase), parts, "{phrase}");
        }
    }

    #[test]
    fn singular_forms() {
        for (plural, one) in [
            ("tvs", "tv"),
            ("televisions", "tv"),
            ("accessories", "accessory"),
            ("boxes", "box"),
            ("watches", "watch"),
            ("glasses", "glass"),
            ("mattresses", "mattress"),
            ("shoes", "shoe"),
            ("dress", "dress"),
            ("electronics", "electronic"),
            ("hoodies", "hoodie"),
            ("movies", "movie"),
        ] {
            assert_eq!(singular(plural), one);
        }
    }
}
