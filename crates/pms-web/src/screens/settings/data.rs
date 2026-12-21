//! The "Your data" section: a backup file to export and import, how much
//! the app stores, and whether the browser keeps it (docs/PLAN.md 1.4).
//! The text each action shows is built by plain functions, tested natively;
//! the browser parts (the download, the file read, `storage.persisted()`)
//! sit in [`browser`].

use jiff::Timestamp;
use leptos::html::Input;
use leptos::prelude::*;

use super::keys::{Held, load_held};
use crate::state::{AppState, load_settings, use_app_state};
use crate::store::export::{self, ImportReport};
use crate::store::{Kind, SizeEstimate, use_store};

/// The backup file's name for `today` (a `YYYY-MM-DD` date).
pub fn backup_name(today: impl std::fmt::Display) -> String {
    format!("price-match-scanner-backup-{today}.json")
}

/// A size in plain units: bytes, then KB and MB with one decimal.
pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    let tenths = |unit: u64| bytes.saturating_mul(10) / unit;
    if bytes < KB {
        format!("{bytes} bytes")
    } else if bytes < MB {
        format!("{}.{} KB", tenths(KB) / 10, tenths(KB) % 10)
    } else {
        format!("{}.{} MB", tenths(MB) / 10, tenths(MB) % 10)
    }
}

/// How much the app stores, and what the browser says it uses.
pub fn describe_estimate(estimate: &SizeEstimate) -> String {
    let records = estimate.records();
    let mut text = format!(
        "The app has {records} saved {} using about {}.",
        if records == 1 { "record" } else { "records" },
        format_bytes(estimate.bytes())
    );
    if let Some(browser) = &estimate.browser
        && let Some(usage) = browser.usage
    {
        text.push_str(&format!(
            " The browser counts {} used by this site",
            format_bytes(usage)
        ));
        match browser.quota {
            Some(quota) => text.push_str(&format!(" of about {} it allows.", format_bytes(quota))),
            None => text.push('.'),
        }
    }
    text
}

/// Whether the browser promised to keep the data, in words.
pub fn describe_persisted(persisted: Option<bool>) -> &'static str {
    match persisted {
        Some(true) => "The browser has agreed to keep this data.",
        Some(false) => {
            "The browser hasn't promised to keep this data: it may clear it if the device runs low on space. Saving a purchase asks it to keep the data."
        }
        None => "This browser doesn't say whether it keeps the data.",
    }
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Settings => "settings",
        Kind::Keys => "keys",
        Kind::Products => "products",
        Kind::Offers => "price lists",
        Kind::TypedPrices => "typed prices",
        Kind::Purchases => "purchases",
        Kind::Scans => "scans",
    }
}

/// What an import did, in a sentence or two.
pub fn describe_import(report: &ImportReport) -> String {
    let total = report.total();
    let mut text = if total.added + total.replaced == 0 {
        "Nothing in the file was new.".to_owned()
    } else {
        let parts: Vec<String> = Kind::ALL
            .into_iter()
            .filter_map(|kind| {
                let counts = report.get(kind);
                (counts.added + counts.replaced > 0).then(|| {
                    format!(
                        "{} {} ({} added, {} replaced)",
                        counts.added + counts.replaced,
                        kind_label(kind),
                        counts.added,
                        counts.replaced
                    )
                })
            })
            .collect();
        format!(
            "Imported {} added and {} replaced: {}.",
            total.added,
            total.replaced,
            parts.join(", ")
        )
    };
    if report.keys_skipped > 0 {
        text.push_str(&format!(
            " {} {} in the file {} left out, as you didn't ask for keys.",
            report.keys_skipped,
            if report.keys_skipped == 1 {
                "key"
            } else {
                "keys"
            },
            if report.keys_skipped == 1 {
                "was"
            } else {
                "were"
            }
        ));
    }
    if report.dropped > 0 {
        text.push_str(&format!(
            " {} old {} past what the app keeps {} left out.",
            report.dropped,
            if report.dropped == 1 {
                "record"
            } else {
                "records"
            },
            if report.dropped == 1 { "was" } else { "were" }
        ));
    }
    text
}

/// Reads the store's size and the browser's promise again.
async fn refresh(state: AppState, estimate: RwSignal<String>, persisted: RwSignal<Option<bool>>) {
    match use_store().estimate().await {
        Ok(found) => estimate.set(describe_estimate(&found)),
        Err(err) => state.notify(format!("The app's storage could not be measured: {err}")),
    }
    persisted.set(browser::persisted().await);
}

/// The "Your data" section.
#[component]
pub fn YourData(held: RwSignal<Held>) -> impl IntoView {
    let state = use_app_state();
    let estimate = RwSignal::new(String::new());
    let persisted = RwSignal::new(None::<bool>);
    leptos::task::spawn_local(refresh(state, estimate, persisted));

    let include_keys = RwSignal::new(false);
    let export_message = RwSignal::new(String::new());
    let export_now = move |_| {
        let with_keys = include_keys.get_untracked();
        let name = backup_name(state.today.get_untracked());
        leptos::task::spawn_local(async move {
            let store = use_store();
            match export::export(&*store, with_keys, Timestamp::now()).await {
                Ok(text) => match browser::download(&name, &text) {
                    Ok(()) => {
                        let what = if with_keys {
                            "with your keys in it"
                        } else {
                            "without your keys"
                        };
                        export_message.set(format!("Saved {name}, {what}."));
                        state.announce("Backup saved.");
                    }
                    Err(why) => export_message.set(format!("The backup could not be saved: {why}")),
                },
                Err(err) => export_message.set(format!("The backup could not be made: {err}")),
            }
        });
    };

    let file = NodeRef::<Input>::new();
    let import_keys = RwSignal::new(false);
    let import_message = RwSignal::new(String::new());
    let import_now = move |_| {
        let with_keys = import_keys.get_untracked();
        if !state.settings_ready.get_untracked() {
            return;
        }
        let Some(input) = file.get_untracked() else {
            return;
        };
        leptos::task::spawn_local(async move {
            let text = match browser::read_file(&input).await {
                Ok(Some(text)) => text,
                Ok(None) => {
                    import_message.set("Choose a backup file first.".to_owned());
                    return;
                }
                Err(why) => {
                    import_message.set(format!("The file could not be read: {why}"));
                    return;
                }
            };
            let store = use_store();
            match export::import(&*store, &text, with_keys, Timestamp::now()).await {
                Ok(report) => {
                    let said = describe_import(&report);
                    if let Ok(settings) = load_settings().await {
                        state.settings.set(settings);
                    }
                    load_held(held, state).await;
                    refresh(state, estimate, persisted).await;
                    state.announce(said.clone());
                    import_message.set(said);
                }
                Err(err) => import_message.set(format!("Nothing was changed. {err}")),
            }
        });
    };

    view! {
        <section class="settings-section" aria-labelledby="data-title">
            <h2 id="data-title">"Your data"</h2>
            <p>
                "Your purchases, typed prices, scans and settings are saved in this browser, on this device only."
            </p>
            <p class="storage-line">{move || estimate.get()}</p>
            <p class="storage-line">{move || describe_persisted(persisted.get())}</p>

            <h3>"Back up"</h3>
            <label class="switch">
                <input
                    id="include-keys"
                    type="checkbox"
                    prop:checked=move || include_keys.get()
                    on:change=move |event| include_keys.set(event_target_checked(&event))
                />
                <span>"Include keys"</span>
            </label>
            <p class="warning" hidden=move || !include_keys.get()>
                "The file will hold your keys and your relay token as plain text. Anyone who gets the file can use them. Keep it somewhere only you can open."
            </p>
            <div class="actions">
                <button id="export-backup" type="button" on:click=export_now>
                    "Export a backup"
                </button>
            </div>
            <p class="hint" hidden=move || export_message.with(String::is_empty)>
                {move || export_message.get()}
            </p>

            <h3>"Restore"</h3>
            <div class="field">
                <label for="import-file">"Backup file"</label>
                <input id="import-file" type="file" accept=".json,application/json" node_ref=file />
            </div>
            <label class="switch">
                <input
                    id="import-keys"
                    type="checkbox"
                    prop:checked=move || import_keys.get()
                    on:change=move |event| import_keys.set(event_target_checked(&event))
                />
                <span>"Also bring in the keys in the file"</span>
            </label>
            <div class="actions">
                <button
                    id="import-backup"
                    type="button"
                    disabled=move || !state.settings_ready.get()
                    on:click=import_now
                >
                    "Import the backup"
                </button>
            </div>
            <p class="hint" hidden=move || import_message.with(String::is_empty)>
                {move || import_message.get()}
            </p>
        </section>
    }
}

/// The browser's side: a download, a file read, `storage.persisted()`.
#[cfg(target_arch = "wasm32")]
mod browser {
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    fn why(err: JsValue) -> String {
        err.as_string()
            .unwrap_or_else(|| "the browser said no".to_owned())
    }

    /// Hands `text` to the user as a file called `name`.
    pub fn download(name: &str, text: &str) -> Result<(), String> {
        let parts = js_sys::Array::of1(&JsValue::from_str(text));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("application/json");
        let blob =
            web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).map_err(why)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(why)?;
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("there is no page")?;
        let body = document.body().ok_or("there is no page")?;
        let link: web_sys::HtmlAnchorElement = document
            .create_element("a")
            .map_err(why)?
            .dyn_into()
            .map_err(|_| "no link")?;
        link.set_href(&url);
        link.set_download(name);
        body.append_child(&link).map_err(why)?;
        link.click();
        link.remove();
        // The browser needs the address a moment longer than the click.
        let revoke = wasm_bindgen::closure::Closure::once_into_js(move || {
            let _ = web_sys::Url::revoke_object_url(&url);
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                revoke.unchecked_ref(),
                60_000,
            );
        }
        Ok(())
    }

    /// The text of the file chosen in `input`, if one is.
    pub async fn read_file(input: &web_sys::HtmlInputElement) -> Result<Option<String>, String> {
        let Some(file) = input.files().and_then(|files| files.get(0)) else {
            return Ok(None);
        };
        let text = JsFuture::from(file.text()).await.map_err(why)?;
        Ok(text.as_string())
    }

    /// Whether the browser has promised to keep the app's data.
    pub async fn persisted() -> Option<bool> {
        let storage = web_sys::window()?.navigator().storage();
        let answer = JsFuture::from(storage.persisted().ok()?).await.ok()?;
        answer.as_bool()
    }

    /// Taps the header's "I'm at" button, which opens the one store picker.
    pub fn open_store_picker() {
        let button = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.query_selector(".store-button").ok().flatten())
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(button) = button {
            button.click();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod browser {
    pub fn download(_name: &str, _text: &str) -> Result<(), String> {
        Err("there is no browser".to_owned())
    }

    pub async fn read_file(_input: &web_sys::HtmlInputElement) -> Result<Option<String>, String> {
        Err("there is no browser".to_owned())
    }

    pub async fn persisted() -> Option<bool> {
        None
    }

    pub fn open_store_picker() {}
}

pub(super) use browser::open_store_picker;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::export::Counts;
    use crate::store::{BrowserEstimate, KindSize};

    #[test]
    fn sizes_read_in_plain_units() {
        assert_eq!(format_bytes(0), "0 bytes");
        assert_eq!(format_bytes(1023), "1023 bytes");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024 - 1), "1023.9 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(5 * 1024 * 1024 + 512 * 1024), "5.5 MB");
        assert!(format_bytes(u64::MAX).ends_with(" MB"));
    }

    #[test]
    fn the_estimate_reads_as_a_sentence() {
        let kinds = vec![
            KindSize {
                kind: Kind::Purchases,
                records: 3,
                bytes: 2000,
            },
            KindSize {
                kind: Kind::Scans,
                records: 1,
                bytes: 100,
            },
        ];
        let mut estimate = SizeEstimate {
            kinds,
            browser: None,
        };
        assert_eq!(
            describe_estimate(&estimate),
            "The app has 4 saved records using about 2.0 KB."
        );
        estimate.browser = Some(BrowserEstimate {
            usage: Some(3 * 1024 * 1024),
            quota: Some(1024 * 1024 * 1024),
        });
        assert_eq!(
            describe_estimate(&estimate),
            "The app has 4 saved records using about 2.0 KB. The browser counts 3.0 MB used by this site of about 1024.0 MB it allows."
        );
        estimate.kinds.clear();
        estimate.browser = Some(BrowserEstimate {
            usage: None,
            quota: Some(5),
        });
        assert_eq!(
            describe_estimate(&estimate),
            "The app has 0 saved records using about 0 bytes."
        );
    }

    #[test]
    fn what_the_browser_promised_is_said_plainly() {
        assert!(describe_persisted(Some(true)).contains("agreed to keep"));
        assert!(describe_persisted(Some(false)).contains("hasn't promised"));
        assert!(describe_persisted(None).contains("doesn't say"));
    }

    #[test]
    fn the_backup_is_named_for_the_day() {
        assert_eq!(
            backup_name("2026-12-20"),
            "price-match-scanner-backup-2026-12-20.json"
        );
    }

    #[test]
    fn an_import_says_what_it_added_and_replaced() {
        let nothing = ImportReport::default();
        assert_eq!(describe_import(&nothing), "Nothing in the file was new.");
        let report = ImportReport {
            purchases: Counts {
                added: 2,
                replaced: 1,
            },
            settings: Counts {
                added: 0,
                replaced: 1,
            },
            keys_skipped: 2,
            dropped: 1,
            ..ImportReport::default()
        };
        assert_eq!(
            describe_import(&report),
            "Imported 2 added and 2 replaced: 1 settings (0 added, 1 replaced), 3 purchases (2 added, 1 replaced). 2 keys in the file were left out, as you didn't ask for keys. 1 old record past what the app keeps was left out."
        );
        let one_key = ImportReport {
            keys_skipped: 1,
            ..ImportReport::default()
        };
        assert_eq!(
            describe_import(&one_key),
            "Nothing in the file was new. 1 key in the file was left out, as you didn't ask for keys."
        );
    }
}
