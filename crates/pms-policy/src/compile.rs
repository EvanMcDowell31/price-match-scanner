//! The compiler: research rows + registry + overlays → the policy table
//! (docs/PLAN.md 3.3), written as deterministic JSON.
//!
//! [`compile`] runs every check of [`crate::validate`] plus those that need
//! the registry and the overlay (competitor resolution, scopes, overlay rules)
//! and returns all failures together.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use pms_core::{Channel, DealKind, RetailerId};

use crate::engine::Category;
use crate::overlay::{self, CompetitorOverlay, Overlay, ScopeKind};
use crate::policy::{
    BOTH_CHANNELS, Blackout, CompetitorRule, LocalStores, MemberTier, OwnSiteRule, OwnWindow,
    Policy, Proof, Target, Tri,
};
use crate::raw::{self, Holiday2026};
use crate::registry::{self, Registry, normalize_domain};
use crate::table::Table;
use crate::validate::{self, Checker, Failure, Failures, RowFacts};

/// One input file: its name (no directories) and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
}

impl SourceFile {
    pub fn new(name: &str, text: &str) -> Self {
        Self {
            name: name.to_owned(),
            text: text.to_owned(),
        }
    }
}

/// Everything the table is built from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    /// `data/research/*.json`, sorted by name.
    pub research: Vec<SourceFile>,
    /// `data/retailers.toml`.
    pub registry: SourceFile,
    /// `data/overlay/*.toml`, sorted by name.
    pub overlays: Vec<SourceFile>,
}

/// Why the inputs could not be read.
#[derive(Debug, thiserror::Error)]
#[error("can't read {path}: {source}")]
pub struct ReadError {
    pub path: PathBuf,
    pub source: std::io::Error,
}

impl Sources {
    /// Reads the inputs under `data_dir` (the repo's `data/`).
    ///
    /// # Errors
    /// The first file or directory that can't be read.
    pub fn read(data_dir: &Path) -> Result<Self, ReadError> {
        Ok(Self {
            research: read_dir(&data_dir.join("research"), "json")?,
            registry: read_file(&data_dir.join("retailers.toml"))?,
            overlays: read_dir(&data_dir.join("overlay"), "toml")?,
        })
    }

    /// The overlay file for `id`, if there is one.
    pub fn overlay_mut(&mut self, id: &str) -> Option<&mut SourceFile> {
        let name = format!("{id}.toml");
        self.overlays.iter_mut().find(|f| f.name == name)
    }
}

fn read_file(path: &Path) -> Result<SourceFile, ReadError> {
    let error = |source| ReadError {
        path: path.to_owned(),
        source,
    };
    let text = std::fs::read_to_string(path).map_err(error)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(SourceFile { name, text })
}

fn read_dir(dir: &Path, extension: &str) -> Result<Vec<SourceFile>, ReadError> {
    let error = |source| ReadError {
        path: dir.to_owned(),
        source,
    };
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if path.extension().is_some_and(|e| e == extension) && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    paths.iter().map(|p| read_file(p)).collect()
}

/// Builds the table, or lists every reason it can't be built. `today` is the
/// build date: no row may have been checked after it.
///
/// # Errors
/// [`Failures`], one per problem, in input order.
pub fn compile(sources: &Sources, today: Date) -> Result<Table, Failures> {
    let mut failures = Vec::new();

    let mut rows = Vec::new();
    for file in &sources.research {
        match raw::parse(&file.text) {
            Ok(parsed) => rows.extend(parsed),
            Err(e) => failures.push(Failure::new(&file.name, "-", e.to_string())),
        }
    }

    let (registry, registry_failures) = registry::import::load(&sources.registry.text);
    failures.extend(registry_failures);

    let mut overlays: BTreeMap<String, Overlay> = BTreeMap::new();
    for file in &sources.overlays {
        let stem = file.name.strip_suffix(".toml").unwrap_or(&file.name);
        match overlay::parse(&file.text) {
            Ok(o) if o.id != stem => failures.push(Failure::new(
                stem,
                "id",
                format!("overlay {} says id = {:?}", file.name, o.id),
            )),
            Ok(o) => {
                overlays.insert(o.id.clone(), o);
            }
            Err(e) => failures.push(Failure::new(
                stem,
                "-",
                format!(
                    "overlay {}: {}",
                    file.name,
                    e.to_string().trim_end().replace('\n', "\n    ")
                ),
            )),
        }
    }

    let mut seen = BTreeSet::new();
    let mut policies = Vec::new();
    for row in &rows {
        if !seen.insert(row.id.as_str()) {
            failures.push(Failure::new(&row.id, "id", "appears in more than one row"));
            continue;
        }
        let facts = validate::check_row(row, today, &mut failures);
        let (Some(registry), Ok(id)) = (&registry, RetailerId::new(&row.id)) else {
            continue;
        };
        if registry.get(&id).is_none() {
            failures.push(Failure::new(
                &row.id,
                "id",
                "no such id in data/retailers.toml",
            ));
        }
        let Some(overlay) = overlays.get(&row.id) else {
            failures.push(Failure::new(
                &row.id,
                "overlay",
                format!("data/overlay/{}.toml is missing", row.id),
            ));
            continue;
        };
        validate::check_pins(row, overlay, &mut failures);
        let mut c = Checker::new(&row.id, &mut failures);
        if let Some(policy) = build_policy(&mut c, row, &facts, overlay, registry, id) {
            policies.push(policy);
        }
    }
    for id in overlays.keys() {
        if !seen.contains(id.as_str()) {
            failures.push(Failure::new(id, "overlay", "no research row has this id"));
        }
    }

    match registry {
        Some(registry) if failures.is_empty() => {
            let mut retailers = registry.retailers().to_vec();
            retailers.sort_by(|a, b| a.id.cmp(&b.id));
            policies.sort_by(|a, b| a.id.cmp(&b.id));
            Ok(Table::new(retailers, policies))
        }
        _ => Err(Failures(failures)),
    }
}

/// The table as written to `data/policies.compiled.json`: pretty JSON with
/// sorted keys, policies and retailers in id order, and a final newline. The
/// same table always gives the same bytes.
///
/// # Errors
/// Only if serde_json can't represent a value, which these types rule out.
pub fn to_json(table: &Table) -> Result<String, serde_json::Error> {
    let value = sort_keys(serde_json::to_value(table.data())?);
    let mut text = serde_json::to_string_pretty(&value)?;
    text.push('\n');
    Ok(text)
}

/// [`compile`] then [`to_json`].
///
/// # Errors
/// Every failure, as for [`compile`].
pub fn build(sources: &Sources, today: Date) -> Result<String, Failures> {
    let table = compile(sources, today)?;
    to_json(&table).map_err(|e| {
        Failures(vec![Failure::new(
            "policies.compiled.json",
            "-",
            e.to_string(),
        )])
    })
}

fn sort_keys(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, sort_keys(v)))
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(sort_keys).collect()),
        other => other,
    }
}

/// One policy: the row's facts plus the overlay's rules. `None` only when a
/// failure has been recorded.
fn build_policy(
    c: &mut Checker<'_>,
    row: &raw::Retailer,
    facts: &RowFacts,
    o: &Overlay,
    registry: &Registry,
    id: RetailerId,
) -> Option<Policy> {
    let local_ads = o.local_ads.as_ref();
    let local_ad_stores = local_ads.map(|l| l.stores);
    let mut competitors = competitor_rules(c, row, o, registry);
    let mut local_store_rule = match local_ad_stores {
        Some(LocalStores::Any) => Some(rule_for(Target::Any)),
        Some(LocalStores::Unnamed) => Some(rule_for(Target::Unnamed)),
        Some(LocalStores::Listed) | None => None,
    };
    apply_competitor_overlays(c, o, registry, &mut competitors, local_store_rule.as_mut());

    let quote_source = o
        .quote_source
        .as_ref()
        .and_then(|q| c.https("quote_source", &q.url).then(|| q.url.clone()));
    let beat_bp = o
        .beat
        .as_ref()
        .and_then(|b| c.basis_points("beat", b.bp))
        .unwrap_or(0);
    let window = o.window.as_ref();
    let own_window = OwnWindow {
        days: facts.own_days,
        kind: window.and_then(|w| w.kind).unwrap_or_default(),
        starts_from: window.and_then(|w| w.starts_from).unwrap_or_default(),
        credit: window.and_then(|w| w.credit).unwrap_or_default(),
    };
    let exclude_deals = deal_kinds(
        c,
        "exclude_deals",
        o.exclude_deals.as_ref().map(|d| d.kinds.as_slice()),
    );
    let exclude_retailers = excluded_retailers(c, o, registry);

    match (local_ads, row.local_competitor_ads) {
        (Some(_), Some(true)) | (None, Some(false) | None) => {}
        (Some(_), _) => c.fail(
            "local_ads",
            "the research row doesn't say local ads qualify (localCompetitorAds)",
        ),
        (None, Some(true)) => c.fail(
            "local_ads",
            "the research row says local stores' ads qualify (localCompetitorAds: true): local_ads.stores must say whose, from the words",
        ),
    }
    if local_ad_stores == Some(LocalStores::Listed) && competitors.is_empty() {
        c.fail(
            "local_ads.stores",
            "\"listed\" needs a competitor list or a generic scope",
        );
    }
    let local_ad_miles = local_ads
        .and_then(|l| l.miles)
        .and_then(|m| c.miles("local_ads.miles", m));
    let local_ad_channels = channels(
        c,
        "local_ads.channels",
        local_ads.and_then(|l| l.channels.as_deref()),
    );
    let local_ad_proof = local_ads
        .and_then(|l| l.proof.as_ref())
        .map(overlay::ProofSetRule::to_set);

    let refuses_competitors = match &o.refuses_competitors {
        Some(rule) => {
            if row.matches_competitors != Some(false) {
                c.fail(
                    "refuses_competitors",
                    "the research row doesn't say the store refuses competitors (matchesCompetitors: false)",
                );
            }
            let sides = [
                (Channel::InStore, "inStore", row.in_store),
                (Channel::Online, "online", row.online),
            ];
            for (side, key, known) in sides {
                if let Some(value) = known
                    && rule.channels.contains(&side)
                {
                    c.fail(
                        "refuses_competitors.channels",
                        format!("the research row already decides this side ({key}: {value})"),
                    );
                }
            }
            channels(c, "refuses_competitors.channels", Some(&rule.channels))
        }
        None => Vec::new(),
    };
    let own_site = own_site(c, row, o);
    let proof = Proof {
        in_store: o
            .proof
            .in_store
            .as_ref()
            .map(overlay::ProofSetRule::to_set)
            .unwrap_or_default(),
        online: o
            .proof
            .online
            .as_ref()
            .map(overlay::ProofSetRule::to_set)
            .unwrap_or_default(),
    };
    let member_tiers = member_tiers(c, o);
    let blackouts = blackouts(c, o);
    let competitor_window_note = competitor_window_note(c, o);

    let holiday_note = match &row.holiday2026 {
        Some(Holiday2026::Note(note)) => Some(note.clone()),
        _ => None,
    };
    let policy_url_off_site = row.policy_url.as_deref().is_some_and(|url| {
        let host = validate::https_host(url).and_then(normalize_domain);
        let own = registry
            .get(&id)
            .map(|r| r.domains.as_slice())
            .unwrap_or_default();
        !host.is_some_and(|host| own.iter().any(|d| on_domain(&host, d)))
    });

    Some(Policy {
        id,
        name: row.name.clone(),
        categories: row.categories.clone(),
        matches_competitors: Tri::from(row.matches_competitors),
        matches_own_online: Tri::from(row.matches_own_online),
        in_store: Tri::from(row.in_store),
        online: Tri::from(row.online),
        refuses_competitors,
        competitors,
        local_ads: Tri::from(row.local_competitor_ads),
        local_ad_stores,
        local_ad_miles,
        local_ad_channels,
        local_ad_proof,
        local_store_rule,
        own_site,
        exclude_retailers,
        exclude_deals,
        identity: o.identity.as_ref().map(|r| r.rule).unwrap_or_default(),
        proof,
        shipping: o.shipping.as_ref().map(|r| r.rule).unwrap_or_default(),
        beat_bp,
        own_window,
        competitor_window_days: facts.competitor_days,
        competitor_window_note,
        member_tiers,
        holiday: facts.holiday,
        holiday_note,
        blackouts,
        limits: row.limits.clone(),
        how_to_request: row.how_to_request.clone(),
        policy_url: row.policy_url.clone(),
        policy_url_off_site,
        policy_updated: facts.policy_updated,
        checked: facts.checked?,
        status: o.status.as_ref().map(|s| s.rule).unwrap_or_default(),
        quote: row.quote.clone(),
        quote_source,
        requirements: row.requirements.clone().unwrap_or_default(),
        excluded: row.excluded.clone().unwrap_or_default(),
    })
}

/// `host` is `domain` or one of its subdomains.
fn on_domain(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|sub| sub.ends_with('.'))
}

fn generic_target(kind: ScopeKind) -> Option<Target> {
    match kind {
        ScopeKind::Named => None,
        ScopeKind::Any => Some(Target::Any),
        ScopeKind::AnyWithStores => Some(Target::AnyWithStores),
        ScopeKind::Unnamed => Some(Target::Unnamed),
        ScopeKind::CaseByCase => Some(Target::CaseByCase),
        ScopeKind::ManufacturerDirect => Some(Target::ManufacturerDirect),
    }
}

fn rule_for(target: Target) -> CompetitorRule {
    CompetitorRule {
        target,
        names: Vec::new(),
        conditions: Vec::new(),
        channels: BOTH_CHANNELS.to_vec(),
        seller: Default::default(),
        stock: Default::default(),
        categories: Vec::new(),
        membership_price: Default::default(),
        proof_override: None,
    }
}

/// Resolves the research list (docs/PLAN.md 3.5): each entry by domain, then
/// by name; the overlay scope's `entries` are the generic ones. One rule per
/// target, in list order, then the generic rule.
fn competitor_rules(
    c: &mut Checker<'_>,
    row: &raw::Retailer,
    o: &Overlay,
    registry: &Registry,
) -> Vec<CompetitorRule> {
    let scope = o.scope.clone().unwrap_or_default();
    let generic = generic_target(scope.rule);
    let list = row.online_competitors.as_deref().unwrap_or_default();

    if generic.is_some() && row.matches_competitors != Some(true) {
        c.fail(
            "scope",
            format!(
                "{} needs matchesCompetitors: true in the research row",
                scope.rule.keyword()
            ),
        );
    }
    if generic.is_none() && !scope.entries.is_empty() {
        c.fail("scope.entries", "a named scope has no generic entries");
    }
    for name in &scope.entries {
        if !list.iter().any(|e| &e.name == name) {
            c.fail(
                "scope.entries",
                format!("{name:?} is not an entry of onlineCompetitors"),
            );
        }
    }
    if row.matches_competitors == Some(true)
        && list.is_empty()
        && row.local_competitor_ads != Some(true)
        && generic.is_none()
    {
        c.fail(
            "scope",
            "the row matches competitors but lists none and takes no local ads: the overlay needs a generic scope",
        );
    }

    let mut rules: Vec<CompetitorRule> = Vec::new();
    for entry in list {
        let resolved = registry.resolve(Some(&entry.name), entry.domain.as_deref());
        let target = if scope.entries.contains(&entry.name) {
            if let Some(id) = resolved {
                c.fail(
                    "scope.entries",
                    format!("{:?} resolves to {id}, so it isn't generic", entry.name),
                );
                continue;
            }
            match &generic {
                Some(target) => target.clone(),
                None => continue,
            }
        } else if let Some(id) = resolved {
            Target::Named(id)
        } else {
            c.fail(
                "onlineCompetitors",
                format!(
                    "{:?} ({}) resolves to no retailer in data/retailers.toml and isn't one of the overlay scope's generic entries",
                    entry.name,
                    entry.domain.as_deref().unwrap_or("no domain")
                ),
            );
            continue;
        };
        let index = match rules.iter().position(|r| r.target == target) {
            Some(i) => i,
            None => {
                rules.push(rule_for(target));
                rules.len() - 1
            }
        };
        let rule = &mut rules[index];
        if !rule.names.contains(&entry.name) {
            rule.names.push(entry.name.clone());
        }
        if let Some(cond) = &entry.conditions
            && !rule.conditions.contains(cond)
        {
            rule.conditions.push(cond.clone());
        }
    }
    if let Some(target) = generic
        && !rules.iter().any(|r| r.target == target)
    {
        rules.push(rule_for(target));
    }
    rules
}

/// A retailer named in an overlay: a registry id, a domain or a name.
fn resolve_reference(registry: &Registry, reference: &str) -> Option<RetailerId> {
    if let Ok(id) = RetailerId::new(reference)
        && registry.get(&id).is_some()
    {
        return Some(id);
    }
    if reference.contains('.')
        && !reference.contains(char::is_whitespace)
        && let Some(r) = registry.by_domain(reference)
    {
        return Some(r.id.clone());
    }
    registry.by_name(reference).map(|r| r.id.clone())
}

/// Applies `[[competitor]]` entries: `"*"` first, as defaults, then the
/// specific ones. A rule may be claimed by one specific entry only. `"*"`
/// also reaches `local`, the rule for local stores off the list.
fn apply_competitor_overlays(
    c: &mut Checker<'_>,
    o: &Overlay,
    registry: &Registry,
    rules: &mut [CompetitorRule],
    mut local: Option<&mut CompetitorRule>,
) {
    let is_star = |e: &CompetitorOverlay| e.matches.0.iter().any(|m| m == "*");
    let stars = o.competitor.iter().filter(|e| is_star(e));
    let specific = o.competitor.iter().filter(|e| !is_star(e));
    let mut claimed: BTreeMap<usize, String> = BTreeMap::new();
    let mut star_seen = false;
    for entry in stars.chain(specific) {
        let field = validate::competitor_field(&entry.matches.0);
        if entry.matches.0.is_empty() {
            c.fail(&field, "match is empty");
            continue;
        }
        let mut hits = Vec::new();
        if is_star(entry) {
            if entry.matches.0.len() > 1 {
                c.fail(&field, "\"*\" must stand alone");
                continue;
            }
            if star_seen {
                c.fail(&field, "only one [[competitor]] may match \"*\"");
                continue;
            }
            star_seen = true;
            hits.extend(0..rules.len());
        } else {
            for reference in &entry.matches.0 {
                let target = match ScopeKind::generic(reference) {
                    Some(kind) => generic_target(kind),
                    None => resolve_reference(registry, reference).map(Target::Named),
                };
                let Some(target) = target else {
                    c.fail(
                        &field,
                        format!("{reference:?} is no retailer in data/retailers.toml"),
                    );
                    continue;
                };
                let Some(i) = rules.iter().position(|r| r.target == target) else {
                    c.fail(
                        &field,
                        format!("{reference:?} is not on this retailer's competitor list"),
                    );
                    continue;
                };
                if let Some(other) = claimed.insert(i, field.clone()) {
                    c.fail(&field, format!("{reference:?} is also matched by {other}"));
                    continue;
                }
                hits.push(i);
            }
        }
        let entry_channels = entry
            .channels
            .as_deref()
            .map(|list| channels(c, &format!("{field}.channels"), Some(list)));
        let categories = entry.categories.as_ref().map(|list| {
            let mut out: Vec<String> = Vec::new();
            for cat in list {
                if Category::from_name(cat).is_none() {
                    let names = Category::ALL.map(Category::name).join(", ");
                    c.fail(
                        &format!("{field}.categories"),
                        format!("{cat:?} is not a category name (one of {names})"),
                    );
                } else if out.contains(cat) {
                    c.fail(
                        &format!("{field}.categories"),
                        format!("{cat:?} is repeated"),
                    );
                } else {
                    out.push(cat.clone());
                }
            }
            out
        });
        for i in hits {
            set_terms(
                &mut rules[i],
                entry,
                entry_channels.as_deref(),
                categories.as_deref(),
            );
        }
        if is_star(entry)
            && let Some(rule) = local.as_deref_mut()
        {
            set_terms(
                rule,
                entry,
                entry_channels.as_deref(),
                categories.as_deref(),
            );
        }
    }
}

/// One `[[competitor]]` entry's terms on one rule.
fn set_terms(
    rule: &mut CompetitorRule,
    entry: &CompetitorOverlay,
    channels: Option<&[Channel]>,
    categories: Option<&[String]>,
) {
    if let Some(list) = channels {
        rule.channels = list.to_vec();
    }
    if let Some(seller) = entry.seller {
        rule.seller = seller;
    }
    if let Some(stock) = entry.stock {
        rule.stock = stock;
    }
    if let Some(categories) = categories {
        rule.categories = categories.to_vec();
    }
    if let Some(price) = entry.membership_price {
        rule.membership_price = price;
    }
    if let Some(proof) = &entry.proof {
        rule.proof_override = Some(proof.to_set());
    }
}

/// A channel list: not empty, no repeats. Both sides when absent.
fn channels(c: &mut Checker<'_>, field: &str, list: Option<&[Channel]>) -> Vec<Channel> {
    let Some(list) = list else {
        return BOTH_CHANNELS.to_vec();
    };
    if list.is_empty() {
        c.fail(field, "lists no channel");
    }
    let mut out: Vec<Channel> = Vec::new();
    for &channel in list {
        if out.contains(&channel) {
            c.fail(field, format!("{channel:?} is repeated"));
        } else {
            out.push(channel);
        }
    }
    out
}

/// Deal kinds, sorted, without repeats.
fn deal_kinds(c: &mut Checker<'_>, field: &str, kinds: Option<&[DealKind]>) -> Vec<DealKind> {
    let Some(kinds) = kinds else {
        return Vec::new();
    };
    if kinds.is_empty() {
        c.fail(field, "lists no deal kind");
    }
    let set: BTreeSet<DealKind> = kinds.iter().copied().collect();
    if set.len() != kinds.len() {
        c.fail(field, "a deal kind is repeated");
    }
    set.into_iter().collect()
}

fn excluded_retailers(c: &mut Checker<'_>, o: &Overlay, registry: &Registry) -> Vec<RetailerId> {
    let Some(rule) = &o.exclude_retailers else {
        return Vec::new();
    };
    if rule.retailers.is_empty() {
        c.fail("exclude_retailers", "lists no retailer");
    }
    let mut out: Vec<RetailerId> = Vec::new();
    for reference in &rule.retailers {
        match resolve_reference(registry, reference) {
            Some(id) if out.contains(&id) => {
                c.fail("exclude_retailers", format!("{reference:?} is repeated"));
            }
            Some(id) => out.push(id),
            None => c.fail(
                "exclude_retailers",
                format!("{reference:?} is no retailer in data/retailers.toml"),
            ),
        }
    }
    out
}

/// `competitor_window.note`: shown as written, so it must have words and
/// never say "lowest" or "guarantee(d)".
fn competitor_window_note(c: &mut Checker<'_>, o: &Overlay) -> Option<String> {
    let note = o.competitor_window.as_ref()?.note.trim();
    let lower = note.to_lowercase();
    if note.is_empty() {
        c.fail("competitor_window.note", "is empty");
        return None;
    }
    if lower.contains("lowest") || lower.contains("guarante") {
        c.fail(
            "competitor_window.note",
            "says \"lowest\" or \"guarantee\", which the app never does",
        );
        return None;
    }
    Some(note.to_owned())
}

fn own_site(c: &mut Checker<'_>, row: &raw::Retailer, o: &Overlay) -> OwnSiteRule {
    let Some(site) = &o.own_site else {
        return OwnSiteRule::default();
    };
    if row.matches_own_online == Some(false) {
        c.fail(
            "own_site",
            "the research row says the store doesn't match its own site (matchesOwnOnline: false)",
        );
    }
    OwnSiteRule {
        channels: channels(c, "own_site.channels", site.channels.as_deref()),
        seller: site.seller.unwrap_or_default(),
        stock: site.stock.unwrap_or_default(),
        exclude_deals: deal_kinds(c, "own_site.exclude_deals", site.exclude_deals.as_deref()),
        proof_override: site.proof.as_ref().map(overlay::ProofSetRule::to_set),
    }
}

fn member_tiers(c: &mut Checker<'_>, o: &Overlay) -> Vec<MemberTier> {
    let mut tiers = Vec::new();
    for tier in &o.member_tiers {
        let field = format!("member_tiers[{}]", tier.name);
        if tier.name.trim().is_empty() {
            c.fail(&field, "the tier has no name");
        }
        if tier.own_window_days.is_none() && tier.beat_bp.is_none() {
            c.fail(&field, "sets neither own_window_days nor beat_bp");
        }
        let own_window_days = c.days(&format!("{field}.own_window_days"), tier.own_window_days);
        let beat_bp = tier
            .beat_bp
            .and_then(|bp| c.basis_points(&format!("{field}.beat_bp"), bp));
        tiers.push(MemberTier {
            name: tier.name.clone(),
            own_window_days,
            beat_bp,
        });
    }
    tiers
}

fn blackouts(c: &mut Checker<'_>, o: &Overlay) -> Vec<Blackout> {
    let mut out = Vec::new();
    for (i, rule) in o.blackouts.iter().enumerate() {
        let field = format!("blackouts[{i}]");
        let dated = rule.from.is_some() || rule.to.is_some();
        let blackout = match rule.kind {
            overlay::BlackoutKind::Dates => {
                let from = rule.from.as_ref().and_then(|d| c.date(&field, &d.0));
                let to = rule.to.as_ref().and_then(|d| c.date(&field, &d.0));
                match (from, to) {
                    (Some(from), Some(to)) if from <= to => Some(Blackout::Dates { from, to }),
                    (Some(from), Some(to)) => {
                        c.fail(&field, format!("from {from} is after to {to}"));
                        None
                    }
                    _ => {
                        if rule.from.is_none() || rule.to.is_none() {
                            c.fail(&field, "kind = \"dates\" needs from and to");
                        }
                        None
                    }
                }
            }
            _ if dated => {
                c.fail(&field, "only kind = \"dates\" takes from and to");
                None
            }
            overlay::BlackoutKind::ThanksgivingThuBeforeToMonAfter => {
                Some(Blackout::ThanksgivingThuBeforeToMonAfter)
            }
            overlay::BlackoutKind::BlackFriday => Some(Blackout::BlackFriday),
            overlay::BlackoutKind::CyberMonday => Some(Blackout::CyberMonday),
        };
        out.extend(blackout);
    }
    out
}
