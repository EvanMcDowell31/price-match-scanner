//! When something breaks: the panic page, and the fallback of the error
//! boundary around the routed screen. Both say "Something went wrong.
//! Reload the page to start again." with a Reload button, and neither ever
//! reloads by itself.

use leptos::error::Errors;
use leptos::prelude::*;

use crate::ui::ScreenHeading;

/// The heading of both failure views.
pub const FAILED: &str = "Something went wrong.";

/// What the user can do about it.
pub const RELOAD_ADVICE: &str = "Reload the page to start again.";

/// Logs panics to the console (`console_error_panic_hook`) and replaces the
/// page with [`FAILED`], [`RELOAD_ADVICE`] and a Reload button. The app
/// stops at a panic (`panic = "abort"`), so the page is built with plain DOM
/// calls and its button reloads through JavaScript alone.
#[cfg(target_arch = "wasm32")]
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        console_error_panic_hook::hook(info);
        // A failure here leaves the page as it is; the console has the panic.
        let _ = show_panic_page();
    }));
}

#[cfg(target_arch = "wasm32")]
fn show_panic_page() -> Option<()> {
    use wasm_bindgen::JsCast;

    let window = web_sys::window()?;
    let document = window.document()?;
    let body = document.body()?;
    let element = |tag: &str, text: Option<&str>| {
        let element = document.create_element(tag).ok()?;
        element.set_text_content(text);
        Some(element)
    };
    let page = element("main", None)?;
    page.set_class_name("failure panic-page");
    let heading = element("h1", Some(FAILED))?;
    heading.set_class_name("screen-heading");
    heading.set_attribute("tabindex", "-1").ok()?;
    let advice = element("p", Some(RELOAD_ADVICE))?;
    let button = element("button", Some("Reload"))?;
    button.set_attribute("type", "button").ok()?;
    // `location.reload` bound to `location`: the click needs no wasm, which
    // has stopped by the time anyone taps it.
    let location = window.location();
    let reload: js_sys::Function = js_sys::Reflect::get(&location, &"reload".into())
        .ok()?
        .dyn_into()
        .ok()?;
    button
        .add_event_listener_with_callback("click", &reload.bind0(&location))
        .ok()?;
    page.append_with_node_3(&heading, &advice, &button).ok()?;
    body.replace_children_with_node_1(&page);
    heading
        .dyn_into::<web_sys::HtmlElement>()
        .ok()?
        .focus()
        .ok()
}

/// Reloads the page; only ever called from a tap on a Reload button.
pub fn reload() {
    #[cfg(target_arch = "wasm32")]
    if let Some(window) = web_sys::window()
        && let Err(err) = window.location().reload()
    {
        web_sys::console::error_1(&err);
    }
}

/// The error boundary's fallback: logs each error to the console and shows
/// [`FAILED`] in place of the screen. Moving to another screen clears the
/// errors, and the boundary shows that screen again.
pub fn boundary_fallback(errors: ArcRwSignal<Errors>) -> impl IntoView {
    errors.with_untracked(|errors| {
        for (_, error) in errors.iter() {
            leptos::logging::error!("the screen failed: {error}");
        }
    });
    view! {
        <section class="failure">
            <ScreenHeading>{FAILED}</ScreenHeading>
            <p>{RELOAD_ADVICE}</p>
            <button type="button" on:click=|_| reload()>
                "Reload"
            </button>
        </section>
    }
}
