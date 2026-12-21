//! Phone widths and accessibility on every screen (T51a, T51b; docs/PLAN.md
//! A5, 7.4).
//!
//! Each test brings one screen state up, then calls [`Sweep::state`], which
//! runs every check at every viewport in the same tab (changing the
//! viewport with `Emulation.setDeviceMetricsOverride`, never relaunching).
//! Adding a screen state is a few lines:
//!
//! ```ignore
//! sweep.state(&tab, Spec::new("my-state")).await?;
//! ```
//!
//! Problems are collected, not raised at the first: [`Sweep::finish`] fails
//! once with all of them, so one run shows everything to fix.
//!
//! Our own CDP checks are the gate (A5). At each of seven viewports, in the
//! light scheme (and again in dark at 320 × 568 and 360 × 640):
//! - every control in the accessibility tree has a name;
//! - exactly one `h1`;
//! - inputs, selects and textareas have text of at least 16 px;
//! - tap targets are at least 44 × 44 px (a checkbox or radio by its label);
//! - text contrast is at least 4.5:1, from computed styles;
//! - the viewport meta has `viewport-fit=cover`, and with the safe-area
//!   insets of a notched phone set through CDP the header, the nav and the
//!   screen pad by them;
//! - nothing sticks out sideways and the page doesn't scroll sideways;
//! - the screen's primary things show without scrolling ([`Spec::primary`]);
//! - a date (`2026-12-19`) in [`Spec::dates`] sits on one line;
//! - a verdict is a word and an icon, and every live region is polite.
//!
//! axe-core (vendored, `vendor/axe-core/`) then runs on the whole document
//! at each viewport in light and at 360 × 640 in dark: a serious or critical
//! violation fails the test, moderate and minor ones are printed and saved
//! as `axe-notes.txt` beside the screenshots. Once per state, at 320 × 568
//! and 390 × 844, the page also fits at 200% text and honours
//! `prefers-reduced-motion`.
//!
//! The card states and the product screen offline need a `--features
//! test-clock` build and are skipped (with a message) in a production build.
//! Every other product state is answered by fixtures in any build.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use chromiumoxide::cdp::browser_protocol::accessibility::GetFullAxTreeParams;
use chromiumoxide::cdp::browser_protocol::dom::DescribeNodeParams;
use chromiumoxide::cdp::browser_protocol::emulation::{
    MediaFeature, SafeAreaInsets, SetDeviceMetricsOverrideParams, SetEmulatedMediaParams,
    SetSafeAreaInsetsOverrideParams,
};
use chromiumoxide::cdp::browser_protocol::network::OverrideNetworkStateParams;
use jiff::{SignedDuration, Timestamp};
use pms_e2e::{BASE, Fixture, Launch, Result, StaticServer, Tab};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::purchases::{fill, record_purchase};
use crate::shell::{assert_only_static_server, wait_for_screen};
use crate::support::{TempDir, assert_static_or_fixture, fit_problems, pick_store, text_size};

/// The vendored axe-core 4.14.1, injected by the test only.
const AXE: &str = include_str!("../../vendor/axe-core/axe.min.js");

/// Viewports (plan 7.4, A5): width × height in CSS px, on a mobile screen
/// with a 3× pixel ratio.
const VIEWPORTS: [(i64, i64); 7] = [
    (320, 568),
    (360, 640),
    (375, 667),
    (390, 844),
    (430, 932),
    (600, 520),
    (844, 390),
];

/// The viewports that are also checked in the dark scheme.
const DARK: [(i64, i64); 2] = [(320, 568), (360, 640)];

/// The viewport axe also runs on in dark.
const DARK_AXE: (i64, i64) = (360, 640);

/// The viewports for the 200% text and reduced-motion checks.
const ONCE: [(i64, i64); 2] = [(320, 568), (390, 844)];

/// Where the tab rests between sweeps, for clicks and typing.
const REST: (i64, i64) = (390, 844);

/// The axe rule sets (A5 allows axe; it is on top of our own checks).
const AXE_TAGS: &str = r#"["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "best-practice"]"#;

const TODAY: &str = "2026-12-20";

/// One screen state to sweep.
struct Spec {
    /// The state's name, in messages and screenshot names.
    name: &'static str,
    /// Selectors that must show, whole, without scrolling.
    primary: &'static [&'static str],
    /// Selectors with a smallest computed font size in px.
    big: &'static [(&'static str, f64)],
    /// Selectors whose dates (`YYYY-MM-DD`) must each sit on one line.
    dates: &'static [&'static str],
}

impl Spec {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            primary: &[],
            big: &[],
            dates: &[],
        }
    }

    /// What the screen's user needs first: visible without scrolling.
    const fn primary(mut self, selectors: &'static [&'static str]) -> Self {
        self.primary = selectors;
        self
    }

    /// Elements that must be at least this size (px) as computed.
    const fn big(mut self, sizes: &'static [(&'static str, f64)]) -> Self {
        self.big = sizes;
        self
    }

    /// Elements whose dates must not break across lines.
    const fn dates(mut self, selectors: &'static [&'static str]) -> Self {
        self.dates = selectors;
        self
    }
}

/// Everything the checks found in one test.
#[derive(Default)]
struct Sweep {
    started: Option<Instant>,
    /// What was found, with where: "state: problem" → viewports.
    problems: BTreeMap<String, Vec<String>>,
    /// axe's moderate and minor findings: "impact rule: help" → where.
    notes: BTreeMap<String, BTreeSet<String>>,
    /// Sweeps run, for the time per state.
    states: usize,
}

impl Sweep {
    fn new() -> Self {
        Self {
            started: Some(Instant::now()),
            ..Self::default()
        }
    }

    /// Runs every check on the state the tab shows now.
    async fn state(&mut self, tab: &Tab, spec: Spec) -> Result<()> {
        let began = Instant::now();
        self.states += 1;
        for (w, h) in VIEWPORTS {
            self.look(tab, &spec, w, h, false, true).await?;
        }
        set_media(tab, true, false).await?;
        for (w, h) in DARK {
            self.look(tab, &spec, w, h, true, (w, h) == DARK_AXE)
                .await?;
        }
        set_media(tab, false, false).await?;

        for (w, h) in ONCE {
            if let Some(problem) = viewport(tab, w, h).await? {
                self.add(&spec, w, h, "200% text", problem);
            }
            text_size(tab, 32).await?;
            for problem in fit_problems(tab).await? {
                self.add(&spec, w, h, "200% text", problem);
            }
            text_size(tab, 16).await?;
        }
        set_media(tab, false, true).await?;
        for (w, h) in ONCE {
            if let Some(problem) = viewport(tab, w, h).await? {
                self.add(&spec, w, h, "reduced motion", problem);
            }
            for problem in motion_problems(tab).await? {
                self.add(&spec, w, h, "reduced motion", problem);
            }
        }
        set_media(tab, false, false).await?;
        if let Some(problem) = viewport(tab, REST.0, REST.1).await? {
            self.add(&spec, REST.0, REST.1, "resting", problem);
        }
        eprintln!(
            "widths: {} swept in {:.1} s",
            spec.name,
            began.elapsed().as_secs_f64()
        );
        Ok(())
    }

    /// One viewport and scheme: our checks, the safe areas, axe, and a
    /// screenshot.
    async fn look(
        &mut self,
        tab: &Tab,
        spec: &Spec,
        w: i64,
        h: i64,
        dark: bool,
        with_axe: bool,
    ) -> Result<()> {
        let scheme = if dark { "dark" } else { "light" };
        if let Some(problem) = viewport(tab, w, h).await? {
            self.add(spec, w, h, scheme, problem);
        }
        for problem in page_problems(tab, spec).await? {
            self.add(spec, w, h, scheme, problem);
        }
        for problem in fit_problems(tab).await? {
            self.add(spec, w, h, scheme, problem);
        }
        for problem in nameless_controls(tab).await? {
            self.add(spec, w, h, scheme, problem);
        }
        for problem in safe_area_problems(tab, w, h).await? {
            self.add(spec, w, h, scheme, problem);
        }
        if with_axe {
            let run = run_axe(tab).await?;
            // An axe that ran nothing would pass everything.
            if run.rules < 15 {
                self.add(
                    spec,
                    w,
                    h,
                    scheme,
                    format!("axe ran only {} rules", run.rules),
                );
            }
            for finding in run.violations {
                let serious = matches!(finding.impact.as_str(), "serious" | "critical");
                let nodes: Vec<String> = finding
                    .nodes
                    .iter()
                    .map(|node| format!("{} {}", node.target, node.html))
                    .collect();
                if serious {
                    self.add(
                        spec,
                        w,
                        h,
                        scheme,
                        format!(
                            "axe {} {}: {} ({})",
                            finding.impact,
                            finding.id,
                            finding.help,
                            nodes.join("; ")
                        ),
                    );
                } else {
                    self.notes
                        .entry(format!(
                            "{} {}: {}",
                            finding.impact, finding.id, finding.help
                        ))
                        .or_default()
                        .extend(
                            nodes
                                .iter()
                                .map(|node| format!("{} @ {w}x{h} {scheme}: {node}", spec.name)),
                        );
                }
            }
        }
        let suffix = if dark { "-dark" } else { "" };
        tab.screenshot(&format!("{}-{w}x{h}{suffix}", spec.name))
            .await?;
        Ok(())
    }

    fn add(&mut self, spec: &Spec, w: i64, h: i64, what: &str, problem: String) {
        self.problems
            .entry(format!("{}: {problem}", spec.name))
            .or_default()
            .push(format!("{w}x{h} {what}"));
    }

    /// Prints and saves axe's lesser findings, and fails with every problem.
    fn finish(self) -> Result<()> {
        let secs = self.started.map_or(0.0, |at| at.elapsed().as_secs_f64());
        eprintln!(
            "widths: {} states swept in {secs:.1} s, {} problems",
            self.states,
            self.problems.len()
        );
        if !self.notes.is_empty() {
            let mut text = String::new();
            for (finding, places) in &self.notes {
                text.push_str(&format!("{finding}\n"));
                for place in places.iter().take(6) {
                    text.push_str(&format!("    {place}\n"));
                }
                if places.len() > 6 {
                    text.push_str(&format!("    … and {} more\n", places.len() - 6));
                }
            }
            eprintln!("axe moderate and minor findings:\n{text}");
            let dir = pms_e2e::test_output_dir();
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("axe-notes.txt"), text)?;
        }
        if self.problems.is_empty() {
            Ok(())
        } else {
            let list: Vec<String> = self
                .problems
                .iter()
                .map(|(problem, places)| format!("{problem}\n      at {}", places.join(", ")))
                .collect();
            Err(pms_e2e::Error::new(format!(
                "{} problems:\n  {}",
                list.len(),
                list.join("\n  ")
            )))
        }
    }
}

/// Sets the viewport (mobile, 3× pixels), scrolls to the top and waits two
/// frames. Returns a problem if the page's width isn't the viewport's.
async fn viewport(tab: &Tab, w: i64, h: i64) -> Result<Option<String>> {
    tab.page()
        .execute(SetDeviceMetricsOverrideParams::new(w, h, 3.0, true))
        .await?;
    let (width, height): (i64, i64) = tab
        .eval(
            r"new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => {
  scrollTo(0, 0);
  resolve([document.documentElement.clientWidth, document.documentElement.clientHeight]);
})))",
        )
        .await?;
    Ok((width != w || height != h)
        .then(|| format!("the page is {width} x {height} px in a {w} x {h} px viewport")))
}

/// Emulates the colour scheme and, if asked, reduced motion.
async fn set_media(tab: &Tab, dark: bool, reduce: bool) -> Result<()> {
    let scheme = if dark { "dark" } else { "light" };
    let motion = if reduce { "reduce" } else { "no-preference" };
    let media = SetEmulatedMediaParams::builder()
        .feature(MediaFeature::new("prefers-color-scheme", scheme))
        .feature(MediaFeature::new("prefers-reduced-motion", motion))
        .build();
    tab.page().execute(media).await?;
    Ok(())
}

/// The checks that read computed styles and the DOM (one script; see the
/// module docs for the list).
async fn page_problems(tab: &Tab, spec: &Spec) -> Result<Vec<String>> {
    let primary = serde_json::to_string(spec.primary).unwrap_or_default();
    let big = serde_json::to_string(spec.big).unwrap_or_default();
    let dates = serde_json::to_string(spec.dates).unwrap_or_default();
    tab.eval(&format!(
        "({PAGE_CHECKS})({{ primary: {primary}, big: {big}, dates: {dates} }})"
    ))
    .await
}

const PAGE_CHECKS: &str = r##"(spec) => {
  const found = [];
  const name = (el) => el.tagName.toLowerCase() + (el.id ? "#" + el.id : "")
    + [...el.classList].map((c) => "." + c).join("");
  const width = document.documentElement.clientWidth;
  const height = document.documentElement.clientHeight;
  // Behind a modal dialog the page is inert: check what the user can reach.
  const scope = document.querySelector("dialog[open]") ?? document.body;
  const shown = (el) => {
    if (el.closest(".visually-hidden")) return false;
    const style = getComputedStyle(el);
    if (style.display === "none" || style.visibility === "hidden") return false;
    const box = el.getBoundingClientRect();
    return box.width > 0 && box.height > 0;
  };

  // One h1.
  const headings = document.querySelectorAll("h1").length;
  if (headings !== 1) found.push(`${headings} h1 elements, not one`);

  // The viewport meta.
  const meta = document.querySelector("meta[name=viewport]")?.content ?? "";
  if (!meta.includes("viewport-fit=cover")) found.push(`the viewport meta is ${JSON.stringify(meta)}, with no viewport-fit=cover`);

  // Fields: text of at least 16 px.
  for (const el of scope.querySelectorAll("input, select, textarea")) {
    if (el.type === "hidden" || !shown(el)) continue;
    const size = parseFloat(getComputedStyle(el).fontSize);
    if (size < 16) found.push(`${name(el)} has text of ${size} px, under 16 px`);
  }

  // Tap targets: 44 x 44 px.
  const tap = (el, what) => {
    const box = el.getBoundingClientRect();
    if (box.width < 43.5 || box.height < 43.5) {
      const words = (el.getAttribute("aria-label") ?? el.textContent).trim().replace(/\s+/g, " ").slice(0, 28);
      found.push(`${what} "${words}" is ${Math.round(box.width * 10) / 10} x ${Math.round(box.height * 10) / 10} px, under 44 x 44`);
    }
  };
  const targets = "button, a[href], select, textarea, summary, "
    + "input:not([type=checkbox]):not([type=radio]):not([type=hidden]):not([type=range])";
  for (const el of scope.querySelectorAll(targets)) {
    if (shown(el)) tap(el, name(el));
  }
  for (const el of scope.querySelectorAll("input[type=checkbox], input[type=radio]")) {
    if (!shown(el)) continue;
    const labels = [...el.labels].filter(shown);
    if (labels.length === 0) tap(el, name(el) + " (no label)");
    else tap(labels[0], "the label of " + name(el));
  }

  // Contrast: 4.5:1, text colour over the first opaque background up the tree.
  const parse = (text) => {
    let m = text.match(/^rgba?\(([^)]+)\)$/);
    if (m) {
      const p = m[1].split(/[\s,/]+/).filter(Boolean).map(Number);
      return p.some(Number.isNaN) ? null : [p[0], p[1], p[2], p.length > 3 ? p[3] : 1];
    }
    m = text.match(/^color\(srgb ([^)]+)\)$/);
    if (m) {
      const p = m[1].split(/[\s/]+/).filter(Boolean).map(Number);
      return p.some(Number.isNaN) ? null : [p[0] * 255, p[1] * 255, p[2] * 255, p.length > 3 ? p[3] : 1];
    }
    return null;
  };
  const lum = (c) => {
    const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  };
  const over = (top, bottom) => [0, 1, 2].map((i) => top[i] * top[3] + bottom[i] * (1 - top[3])).concat([1]);
  const background = (el) => {
    const layers = [];
    for (let n = el; n; n = n.parentElement) {
      const style = getComputedStyle(n);
      if (style.backgroundImage !== "none") return null;
      const c = parse(style.backgroundColor);
      if (!c) return null;
      if (c[3] > 0) {
        layers.push(c);
        if (c[3] >= 1) break;
      }
    }
    let base = [255, 255, 255, 1];
    if (layers.length && layers[layers.length - 1][3] >= 1) base = layers.pop();
    while (layers.length) base = over(layers.pop(), base);
    return base;
  };
  const opacity = (el) => {
    let o = 1;
    for (let n = el; n; n = n.parentElement) o *= Number(getComputedStyle(n).opacity);
    return o;
  };
  const field = "input:not([type=hidden]):not([type=checkbox]):not([type=radio]):not([type=range]), textarea, select";
  for (const el of scope.querySelectorAll("*")) {
    if (el.matches("script, style, option, svg, svg *")) continue;
    const text = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent.trim()).join(" ").trim();
    const hasText = text !== "" || (el.matches(field) && el.value !== "");
    if (!hasText || !shown(el) || el.matches(":disabled")) continue;
    const fg = parse(getComputedStyle(el).color);
    const bg = background(el);
    if (!fg || !bg) continue;
    const top = over([fg[0], fg[1], fg[2], fg[3] * opacity(el)], bg);
    const a = lum(top);
    const b = lum(bg);
    const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    if (ratio < 4.5) {
      const hex = (c) => "#" + c.slice(0, 3).map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");
      found.push(`contrast ${ratio.toFixed(2)}:1 (${hex(top)} on ${hex(bg)}) in ${name(el)} "${text.slice(0, 30)}"`);
    }
  }

  // Primary things show without scrolling, and not under the nav.
  const nav = document.querySelector(".app-nav");
  for (const selector of spec.primary) {
    const el = document.querySelector(selector);
    if (!el || !shown(el)) { found.push(`${selector} isn't shown`); continue; }
    const box = el.getBoundingClientRect();
    if (box.top < -0.5 || box.bottom > height + 0.5 || box.left < -0.5 || box.right > width + 0.5) {
      found.push(`${selector} isn't in view without scrolling (${Math.round(box.top)} to ${Math.round(box.bottom)} px of ${height})`);
    } else if (nav) {
      const n = nav.getBoundingClientRect();
      if (box.bottom > n.top && box.top < n.bottom && box.right > n.left && box.left < n.right) {
        found.push(`${selector} is under the nav`);
      }
    }
  }
  for (const [selector, least] of spec.big) {
    const el = document.querySelector(selector);
    if (!el) { found.push(`${selector} isn't on the page`); continue; }
    const size = parseFloat(getComputedStyle(el).fontSize);
    if (size < least) found.push(`${selector} has text of ${size} px, under ${least} px`);
  }
  // A date reads as one: it never breaks across lines.
  for (const selector of spec.dates) {
    const el = document.querySelector(selector);
    if (!el) { found.push(`${selector} isn't on the page`); continue; }
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const node = walker.currentNode;
      for (const match of node.data.matchAll(/\d{4}-\d{2}-\d{2}/g)) {
        const range = document.createRange();
        range.setStart(node, match.index);
        range.setEnd(node, match.index + match[0].length);
        const lines = new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
        if (lines > 1) found.push(`${selector}: the date ${match[0]} breaks over ${lines} lines`);
      }
    }
  }

  // A verdict is a word and an icon.
  for (const verdict of document.querySelectorAll(".verdict")) {
    const label = verdict.querySelector(".verdict-label");
    const word = label?.textContent.trim();
    if (!label || !shown(label) || !["Will match", "Check first", "Won't match"].includes(word)) {
      found.push(`a verdict says ${JSON.stringify(word)}, not one of the three words`);
    }
    if (!verdict.querySelector("svg.verdict-icon")) found.push("a verdict has no icon");
  }

  // Live regions are polite.
  const live = [...document.querySelectorAll("[aria-live], [role=status], [role=alert], [role=log]")];
  if (live.length === 0) found.push("the page has no live region");
  for (const el of live) {
    if (el.getAttribute("aria-live") !== "polite") found.push(`${name(el)} is a live region that isn't polite`);
  }
  return found;
}"##;

/// Roles of controls: each needs an accessible name.
const CONTROL_ROLES: [&str; 15] = [
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "checkbox",
    "radio",
    "switch",
    "slider",
    "spinbutton",
    "menuitem",
    "tab",
    "DisclosureTriangle",
    "date",
    "InputTime",
];

/// Controls with no name in the accessibility tree
/// (`Accessibility.getFullAXTree`).
async fn nameless_controls(tab: &Tab) -> Result<Vec<String>> {
    let tree = tab.page().execute(GetFullAxTreeParams::default()).await?;
    let mut found = Vec::new();
    for node in &tree.result.nodes {
        if node.ignored {
            continue;
        }
        let role = node
            .role
            .as_ref()
            .and_then(|role| role.value.as_ref())
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !CONTROL_ROLES.contains(&role) {
            continue;
        }
        let name = node
            .name
            .as_ref()
            .and_then(|name| name.value.as_ref())
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !name.trim().is_empty() {
            continue;
        }
        let mut what = format!("a {role} has no accessible name");
        if let Some(id) = &node.backend_dom_node_id
            && let Ok(described) = tab
                .page()
                .execute(DescribeNodeParams::builder().backend_node_id(*id).build())
                .await
        {
            let attributes = described
                .result
                .node
                .attributes
                .as_deref()
                .unwrap_or_default()
                .chunks(2)
                .map(|pair| pair.join("="))
                .collect::<Vec<_>>()
                .join(" ");
            what.push_str(&format!(
                ": <{} {attributes}>",
                described.result.node.node_name.to_lowercase()
            ));
        }
        found.push(what);
    }
    Ok(found)
}

/// The header, the bottom bar or side rail, the banners and the screen pad
/// by `env(safe-area-inset-*)`: set insets like a notched phone's through
/// `Emulation.setSafeAreaInsetsOverride` (a headless shell has no notch of
/// its own) and read the computed padding of what touches each edge.
async fn safe_area_problems(tab: &Tab, w: i64, h: i64) -> Result<Vec<String>> {
    // Portrait: a notch and a home bar. Landscape: the sides and a home bar.
    let (top, right, bottom, left) = if h >= w {
        (47, 0, 34, 0)
    } else {
        (0, 47, 21, 47)
    };
    let insets = SafeAreaInsets {
        top: Some(top),
        right: Some(right),
        bottom: Some(bottom),
        left: Some(left),
        ..SafeAreaInsets::default()
    };
    tab.page()
        .execute(SetSafeAreaInsetsOverrideParams::new(insets))
        .await?;
    let found = tab
        .eval::<Vec<String>>(&format!(
            r#"new Promise((resolve) => requestAnimationFrame(() => {{
  const inset = {{ top: {top}, right: {right}, bottom: {bottom}, left: {left} }};
  const width = document.documentElement.clientWidth;
  const found = [];
  const pads = (selector, always) => {{
    for (const el of document.querySelectorAll(selector)) {{
      const style = getComputedStyle(el);
      const box = el.getBoundingClientRect();
      if (box.width === 0) continue;
      const touches = {{
        top: box.top < 1,
        left: box.left < 1,
        right: box.right > width - 1,
        bottom: always.includes("bottom"),
      }};
      for (const side of ["top", "right", "bottom", "left"]) {{
        const pad = parseFloat(style["padding" + side[0].toUpperCase() + side.slice(1)]);
        if (touches[side] && inset[side] > 0 && pad < inset[side] - 0.5) {{
          found.push(`${{selector}} pads ${{side}} by ${{pad}} px, under the ${{inset[side]}} px safe area`);
        }}
      }}
    }}
  }};
  pads(".app-header", []);
  pads(".app-nav", ["bottom"]);
  pads(".banner", []);
  pads(".app-main", []);
  resolve(found);
}}))"#
        ))
        .await?;
    tab.page()
        .execute(SetSafeAreaInsetsOverrideParams::new(
            SafeAreaInsets::default(),
        ))
        .await?;
    Ok(found)
}

/// Every element's computed transition and animation duration, under
/// `prefers-reduced-motion: reduce`, is at most 0.01 ms.
async fn motion_problems(tab: &Tab) -> Result<Vec<String>> {
    tab.eval(
        r#"(() => {
  const found = [];
  const ms = (list) => list.split(",").map((v) => v.trim()).map((v) => (v.endsWith("ms") ? parseFloat(v) : parseFloat(v) * 1000));
  const name = (el) => el.tagName.toLowerCase() + [...el.classList].map((c) => "." + c).join("");
  for (const el of document.querySelectorAll("*")) {
    for (const pseudo of [null, "::before", "::after"]) {
      const style = getComputedStyle(el, pseudo);
      for (const prop of ["transitionDuration", "animationDuration"]) {
        if (ms(style[prop]).some((v) => v > 0.0100001)) {
          found.push(`${name(el)}${pseudo ?? ""} has ${prop} ${style[prop]}`);
        }
      }
    }
  }
  return found;
})()"#,
    )
    .await
}

/// What axe found on one run, and how many rules it ran.
#[derive(Deserialize)]
struct AxeRun {
    rules: usize,
    violations: Vec<Finding>,
}

/// One axe finding.
#[derive(Deserialize)]
struct Finding {
    id: String,
    impact: String,
    help: String,
    nodes: Vec<FoundNode>,
}

#[derive(Deserialize)]
struct FoundNode {
    target: String,
    html: String,
}

/// Injects axe-core if the document doesn't have it yet, and runs it on the
/// whole document with the rule sets in [`AXE_TAGS`].
async fn run_axe(tab: &Tab) -> Result<AxeRun> {
    let loaded: bool = tab.eval(r#"typeof globalThis.axe === "object""#).await?;
    if !loaded {
        tab.run(AXE).await?;
    }
    tab.eval(&format!(
        r#"axe.run(document, {{ runOnly: {{ type: "tag", values: {AXE_TAGS} }}, resultTypes: ["violations", "passes"] }})
  .then((result) => ({{
    rules: result.passes.length + result.violations.length,
    violations: result.violations.map((v) => ({{
      id: v.id,
      impact: v.impact ?? "minor",
      help: v.help,
      nodes: v.nodes.slice(0, 4).map((n) => ({{ target: n.target.join(" "), html: n.html.slice(0, 100) }})),
    }})),
  }}))"#
    ))
    .await
}

/// Changes the hash as typing it into the address bar would.
async fn type_hash(tab: &Tab, hash: &str) -> Result<()> {
    tab.run(&format!(
        "location.hash = {}",
        serde_json::Value::String(hash.to_owned())
    ))
    .await
}

#[test]
fn the_vendored_axe_is_the_pinned_file() {
    // The README beside it has the SHA-256; this crate has no hash crate and
    // the lock may not change, so check the length and the first line.
    assert_eq!(AXE.len(), 653_780);
    assert_eq!(AXE.lines().next(), Some("/*! axe v4.14.1"));
}

/// Scan with the camera off and the typed entry, the 8-digit question, the
/// store picker, the offline banner and the notice.
#[tokio::test]
async fn the_scan_screen_and_its_banners_fit_every_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    let mut sweep = Sweep::new();

    sweep
        .state(
            &tab,
            Spec::new("scan").primary(&[".scan-toggle", "#scan-code"]),
        )
        .await?;

    // A valid 8-digit code: UPC-E or EAN-8? The question opens.
    tab.page()
        .find_element("#scan-code")
        .await?
        .click()
        .await?
        .type_str("04252614")
        .await?;
    tab.click(".scan-typed-row button").await?;
    tab.wait_for("document.querySelector('.scan-eight')")
        .await?;
    sweep
        .state(
            &tab,
            Spec::new("scan-eight-digits").primary(&[".scan-toggle"]),
        )
        .await?;

    // The store picker, over the page.
    tab.click(".store-button").await?;
    tab.wait_for("document.querySelector('dialog.picker').open")
        .await?;
    sweep.state(&tab, Spec::new("store-picker")).await?;
    tab.click(".picker-head button").await?;
    tab.wait_for("!document.querySelector('dialog.picker').open")
        .await?;

    // Offline.
    tab.page()
        .execute(OverrideNetworkStateParams::new(true, 0.0, -1.0, -1.0))
        .await?;
    tab.wait_for_selector(".banner-offline p").await?;
    sweep.state(&tab, Spec::new("offline")).await?;
    tab.page()
        .execute(OverrideNetworkStateParams::new(false, 0.0, -1.0, -1.0))
        .await?;
    tab.wait_for("!document.querySelector('.banner-offline')")
        .await?;

    // The shell's longest notice.
    type_hash(&tab, "#/p/00012345678906").await?;
    tab.wait_for_selector(".banner-notice p").await?;
    sweep.state(&tab, Spec::new("notice")).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    sweep.finish()
}

/// "Update ready", with a second build of the site waiting.
#[tokio::test]
async fn the_update_banner_fits_every_phone() -> Result<()> {
    let site = TempDir::new("widths-update");
    for entry in std::fs::read_dir(pms_e2e::dist_dir())? {
        let entry = entry?;
        std::fs::copy(entry.path(), site.path().join(entry.file_name()))?;
    }
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    tab.service_worker().await?;
    let worker = site.path().join("sw.js");
    let mut script = std::fs::read_to_string(&worker)?;
    script.push_str("\n// the next build\n");
    std::fs::write(&worker, script)?;
    tab.run(
        "navigator.serviceWorker.getRegistration().then((registration) => registration.update())",
    )
    .await?;
    tab.wait_for_text(".banner-update p", "Update ready")
        .await?;

    let mut sweep = Sweep::new();
    sweep.state(&tab, Spec::new("update-ready")).await?;
    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    sweep.finish()
}

/// Purchases (empty), then, in a test-clock build, the card, the "I bought
/// it" form, Purchases with one purchase and the delete question.
#[tokio::test]
async fn the_card_and_purchases_fit_every_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session
        .open(&server.url(&format!("?today={TODAY}#/purchases")))
        .await?;
    wait_for_screen(&tab, "Purchases").await?;
    let mut sweep = Sweep::new();
    sweep.state(&tab, Spec::new("purchases-empty")).await?;

    let test_build: bool = tab
        .eval("document.documentElement.hasAttribute('data-today')")
        .await?;
    if !test_build {
        eprintln!(
            "skipped the card states: this build has no fixed offers (--features test-clock)"
        );
        tab.assert_clean().await?;
        session.close().await?;
        return sweep.finish();
    }

    type_hash(&tab, "#/card/test-fixture-card").await?;
    wait_for_screen(&tab, "Cashier card").await?;
    sweep
        .state(
            &tab,
            Spec::new("card")
                .primary(&[".card-model", ".verdict-word"])
                .big(&[(".card-model", 28.0)]),
        )
        .await?;

    tab.click(".bought-open").await?;
    tab.wait_for("!document.querySelector('#bought-form').hidden")
        .await?;
    sweep.state(&tab, Spec::new("bought-form")).await?;

    // Fill and save: the purchase opens in the list.
    record_purchase(&tab, TODAY, "2026-12-22").await?;
    tab.wait_for_selector(".purchase").await?;
    sweep.state(&tab, Spec::new("purchases-one")).await?;

    tab.click(".purchase-delete").await?;
    tab.wait_for("!document.querySelector('.purchase-confirm').hidden")
        .await?;
    sweep.state(&tab, Spec::new("purchases-delete")).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    sweep.finish()
}

/// Settings: the whole page, with a key saved, and with the crate list open.
#[tokio::test]
async fn settings_fits_every_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("#/settings")).await?;
    wait_for_screen(&tab, "Settings").await?;
    tab.wait_for_selector("[data-settings-ready=true]").await?;
    let mut sweep = Sweep::new();
    sweep.state(&tab, Spec::new("settings")).await?;

    // A key saved: its form shows the masked key.
    fill(&tab, "#key-search_api", "SENTINEL-KEY-123").await?;
    tab.click("button[aria-label='Save the SearchApi key']")
        .await?;
    tab.wait_for("document.body.innerText.includes('Saved: ••••-123')")
        .await?;
    sweep.state(&tab, Spec::new("settings-keys-saved")).await?;

    // "Forget all keys" asks first.
    tab.click("#forget-keys").await?;
    tab.wait_for_selector("#forget-question").await?;
    sweep
        .state(&tab, Spec::new("settings-forget-question"))
        .await?;

    // The crate list.
    tab.click(".settings-section summary").await?;
    tab.wait_for_selector(".packages li").await?;
    sweep.state(&tab, Spec::new("settings-about-open")).await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    sweep.finish()
}

/// A valid UPC-A as GTIN-14, and its GTIN-13: Open Food Facts knows it.
const GADGET: &str = "00012345678905";
const GADGET_13: &str = "0012345678905";
/// An ISBN, a coupon and a valid code no source knows, as GTIN-14.
const BOOK: &str = "09780306406157";
const COUPON: &str = "09912345678909";
const UNKNOWN: &str = "00009800895007";

/// The product screen's primaries (A5): the lead line and its verdict.
const LEAD: &[&str] = &[".product-lead-text", ".product-lead .verdict-word"];

/// Open Food Facts knows `GADGET`, and Open Prices has three prices for it:
/// Walmart's (Staples says check first), Lowe's (Staples won't match) and a
/// shop with no policy on file. Every other code is unknown everywhere.
fn product_fixtures() -> Launch {
    let day = (Timestamp::now() - SignedDuration::from_hours(24)).to_string()[..10].to_owned();
    let price = |price: f64, location: Value| {
        json!({ "price": price, "currency": "USD", "date": day, "price_per": "UNIT",
                "location": location })
    };
    let prices = json!({ "items": [
        price(19.49, json!({ "osm_brand": "Walmart" })),
        price(20.49, json!({ "osm_brand": "Lowe's" })),
        price(17.99, json!({ "osm_name": "Corner Shop" })),
    ]});
    let found = json!({
        "status": 1,
        "product": { "product_name": "Example Gadget", "brands": "Example Brand", "quantity": "1 unit" },
    });
    Launch::new()
        .fixture(Fixture::bytes(
            &format!("https://world.openfoodfacts.org/api/v2/product/{GADGET_13}.json*"),
            "application/json",
            found.to_string(),
        ))
        .fixture(Fixture::bytes(
            &format!("https://prices.openfoodfacts.org/api/v1/prices?product_code={GADGET_13}&*"),
            "application/json",
            prices.to_string(),
        ))
        .open_sources_not_found()
}

/// Opens `code`'s product screen from wherever the tab is.
async fn open_product(tab: &Tab, code: &str) -> Result<()> {
    type_hash(tab, &format!("#/p/{code}")).await?;
    wait_for_screen(tab, "Product").await
}

/// Waits until the first `selector` says `words`, among others.
async fn says(tab: &Tab, selector: &str, words: &str) -> Result<()> {
    tab.wait_for(&format!(
        "document.querySelector({})?.textContent.includes({})",
        Value::String(selector.to_owned()),
        Value::String(words.to_owned())
    ))
    .await
}

/// GADGET's three source offers and the shop with no policy are listed.
async fn gadget_listed(tab: &Tab) -> Result<()> {
    tab.wait_for(
        "document.querySelectorAll('section[aria-labelledby=product-offers-heading] .product-offer').length >= 2 \
         && document.querySelector('.product-unknown')",
    )
    .await
}

/// The product screen (T51b): GADGET with no store picked; at Staples with a
/// verdict of each kind and the sellers with no policy on file; the price
/// form with a field error; the Edit form; a book; a coupon; a code nobody
/// knows; and, in a test-clock build, offline with stale saved prices.
#[tokio::test]
async fn the_product_screen_fits_every_phone() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = product_fixtures().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    let mut sweep = Sweep::new();

    // No store picked: the lead asks for one.
    open_product(&tab, GADGET).await?;
    gadget_listed(&tab).await?;
    tab.wait_for_text(
        ".product-lead-text",
        "Pick the store you're at to see which prices it may match.",
    )
    .await?;
    sweep
        .state(
            &tab,
            Spec::new("product-no-store").primary(&[".product-lead-text"]),
        )
        .await?;

    // At Staples, with a typed Office Depot price: one verdict of each kind.
    pick_store(&tab, "staples", "Staples").await?;
    fill(&tab, "#product-competitor-filter", "office depot").await?;
    fill(&tab, "#product-price", "18.99").await?;
    tab.click("section[aria-labelledby=product-add-heading] button[type=submit]")
        .await?;
    tab.wait_for_text(".product-lead-text", "Ask for $18.99 at Staples")
        .await?;
    let words: BTreeSet<String> = tab
        .eval("[...document.querySelectorAll('.product-offer .verdict-label')].map((el) => el.textContent.trim())")
        .await?;
    assert_eq!(
        words,
        BTreeSet::from(["Will match", "Check first", "Won't match"].map(str::to_owned)),
        "the found state should show each verdict"
    );
    sweep
        .state(&tab, Spec::new("product-found").primary(LEAD))
        .await?;

    // The typed price's "Remove", asking first.
    tab.click(".product-remove button").await?;
    tab.wait_for_selector(".product-confirm").await?;
    sweep
        .state(&tab, Spec::new("product-remove").primary(LEAD))
        .await?;
    tab.click(".product-confirm button:last-of-type").await?;
    tab.wait_for("!document.querySelector('.product-confirm')")
        .await?;

    // A price the form refuses, in words.
    fill(&tab, "#product-price", "abc").await?;
    tab.click("section[aria-labelledby=product-add-heading] button[type=submit]")
        .await?;
    says(&tab, ".product-error", "Price:").await?;
    sweep
        .state(&tab, Spec::new("product-add-error").primary(LEAD))
        .await?;

    // Edit: brand, model number and size.
    tab.click(".product-edit-button").await?;
    tab.wait_for_selector("#product-edit-model").await?;
    sweep
        .state(&tab, Spec::new("product-edit").primary(LEAD))
        .await?;

    // A book, a coupon and a code nobody knows.
    open_product(&tab, BOOK).await?;
    says(&tab, ".product-note", "Book, not looked up").await?;
    sweep
        .state(&tab, Spec::new("product-book").primary(&[".product-note"]))
        .await?;
    open_product(&tab, COUPON).await?;
    says(&tab, "main", "This is a coupon, not a product.").await?;
    sweep.state(&tab, Spec::new("product-coupon")).await?;
    open_product(&tab, UNKNOWN).await?;
    says(
        &tab,
        ".product-lead-text",
        "No offer here looks like one Staples may match",
    )
    .await?;
    sweep
        .state(
            &tab,
            Spec::new("product-not-found").primary(&[".product-lead-text"]),
        )
        .await?;

    // Offline, a day later as far as the saved prices know.
    let test_build: bool = tab
        .eval("typeof globalThis.__pmsTestOnlyStore === 'object'")
        .await?;
    if test_build {
        tab.service_worker().await?;
        open_product(&tab, GADGET).await?;
        gadget_listed(&tab).await?;
        let aged: u64 = tab
            .eval(
                r#"(async () => {
  const store = globalThis.__pmsTestOnlyStore;
  const lists = JSON.parse(await store.list("offers"));
  for (const list of lists) {
    const fetched = Date.parse(list.fetched_at) - 26 * 3600 * 1000;
    list.fetched_at = new Date(fetched).toISOString();
    list.expires_at = new Date(fetched + 3600 * 1000).toISOString();
    await store.put("offers", JSON.stringify(list));
  }
  return lists.length;
})()"#,
            )
            .await?;
        assert!(aged >= 1, "no saved prices to age");
        tab.page()
            .execute(OverrideNetworkStateParams::new(true, 0.0, -1.0, -1.0))
            .await?;
        tab.page().reload().await?;
        wait_for_screen(&tab, "Product").await?;
        says(
            &tab,
            ".banner-offline p",
            "Offline — showing saved data from",
        )
        .await?;
        says(&tab, "main", "may be out of date").await?;
        sweep
            .state(
                &tab,
                Spec::new("product-offline")
                    .primary(LEAD)
                    .dates(&[".banner-offline p"]),
            )
            .await?;
        tab.page()
            .execute(OverrideNetworkStateParams::new(false, 0.0, -1.0, -1.0))
            .await?;
    } else {
        eprintln!(
            "skipped the offline product state: this build has no store hook (--features test-clock)"
        );
    }

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_static_or_fixture(&log, &server);
    sweep.finish()
}

/// The checks must catch what they check for: break a page on purpose and
/// see each one say so.
#[tokio::test]
async fn the_checks_catch_what_they_check_for() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    wait_for_screen(&tab, "Scan").await?;
    viewport(&tab, 360, 640).await?;
    let spec = Spec::new("broken")
        .primary(&["#missing", ".scan-toggle"])
        .big(&[(".scan-status", 99.0)])
        .dates(&["#narrow"]);
    let clean = page_problems(&tab, &spec).await?;
    assert_eq!(
        clean
            .iter()
            .filter(|p| {
                !p.contains("#missing") && !p.contains(".scan-status") && !p.contains("#narrow")
            })
            .count(),
        0,
        "the Scan screen has problems before it is broken: {clean:?}"
    );

    // Styles go through CSSOM (the CSP allows no inline style attributes).
    tab.run(
        r##"(() => {
  const add = (html) => document.querySelector("main").insertAdjacentHTML("beforeend", html);
  add('<h1 id="second">Another h1</h1>'
    + '<p id="grey">Pale text</p>'
    + '<a id="tiny" href="#/scan">tiny</a>'
    + '<input id="small" type="text" aria-label="small">'
    + '<button id="nameless" type="button"></button>'
    + '<section class="verdict"><p class="verdict-word"><span class="verdict-label">Great price</span></p></section>'
    + '<p id="live" aria-live="assertive">x</p>'
    + '<p id="narrow">Saved 2026-12-19</p>');
  document.getElementById("narrow").style.width = "4ch";
  const grey = document.getElementById("grey");
  grey.style.color = "#bbbbbb";
  grey.style.background = "#ffffff";
  document.getElementById("tiny").style.cssText = "display: inline-block; font-size: 12px";
  document.getElementById("small").style.fontSize = "11px";
  document.querySelector(".app-header").style.padding = "0";
  document.querySelector(".scan-toggle").style.transition = "color 2s";
})()"##,
    )
    .await?;
    let found = page_problems(&tab, &spec).await?.join("\n");
    for expected in [
        "2 h1 elements",
        "contrast",
        "\"tiny\" is",
        "has text of 11 px, under 16 px",
        "a verdict says \"Great price\"",
        "a verdict has no icon",
        "is a live region that isn't polite",
        "#missing isn't shown",
        ".scan-status has text of",
        "#narrow: the date 2026-12-19 breaks over",
    ] {
        assert!(
            found.contains(expected),
            "{expected} not found in:\n{found}"
        );
    }
    let nameless = nameless_controls(&tab).await?;
    assert!(
        nameless.iter().any(|what| what.contains("button")),
        "{nameless:?}"
    );
    let padding = safe_area_problems(&tab, 360, 640).await?;
    assert!(
        padding
            .iter()
            .any(|what| what.contains(".app-header pads top")),
        "{padding:?}"
    );
    set_media(&tab, false, true).await?;
    let motion = motion_problems(&tab).await?;
    // The shell's rule beats the transition set on the button above.
    assert!(motion.is_empty(), "{motion:?}");
    set_media(&tab, false, false).await?;
    let motion = motion_problems(&tab).await?;
    assert!(
        motion
            .iter()
            .any(|what| what.contains("transitionDuration")),
        "{motion:?}"
    );
    let run = run_axe(&tab).await?;
    assert!(
        run.violations
            .iter()
            .any(|finding| finding.id == "button-name" && finding.impact == "critical"),
        "{:?}",
        run.violations.iter().map(|f| &f.id).collect::<Vec<_>>()
    );
    // Our own markup made axe's and the checks' noise; the page itself is fine.
    drop(tab.problems().await?);
    session.close().await?;
    Ok(())
}
