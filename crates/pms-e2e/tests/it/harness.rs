//! The harness itself, in the browser, on a page of its own.

use std::path::Path;
use std::time::Duration;

use pms_e2e::{Answer, BASE, Fixture, Launch, Result, StaticServer};

use crate::support::{API, TempDir, saved_text, take_output, y4m};

fn product_fixture() -> Result<Fixture> {
    Fixture::file(
        &format!("{API}/products/*"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/harness-product.json"),
    )
}

#[tokio::test]
async fn fixtures_answer_external_requests() -> Result<()> {
    let site = TempDir::site();
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new()
        .fixture(product_fixture()?)
        .start(&server)
        .await?;
    let tab = session.open(&server.url("")).await?;

    let product: serde_json::Value = tab
        .eval(&format!(
            "fetch('{API}/products/0001').then((response) => response.json())"
        ))
        .await?;
    assert_eq!(product["product"]["product_name"], "Harness fixture");
    // A header outside the CORS safelist sends a preflight first.
    let status: u16 = tab
        .eval(&format!(
            "fetch('{API}/products/0002', {{ headers: {{ 'x-api-key': 'test' }} }})
               .then((response) => response.status)"
        ))
        .await?;
    assert_eq!(status, 200);
    // Workers' requests are paused and answered too.
    let from_worker: String = tab
        .eval(
            r#"new Promise((resolve) => {
  const worker = new Worker("./worker.js");
  worker.onmessage = (event) => { resolve(event.data); worker.terminate(); };
})"#,
        )
        .await?;
    assert_eq!(from_worker, "Harness fixture");
    tab.assert_clean().await?;

    let log = session.close().await?;
    let answered: Vec<(Answer, String)> = log
        .requests()
        .into_iter()
        .filter(|request| request.url.starts_with(API))
        .map(|request| {
            (
                request.answer,
                format!("{} {}", request.method, request.url),
            )
        })
        .collect();
    assert_eq!(
        answered,
        [
            (Answer::Fixture, format!("GET {API}/products/0001")),
            (Answer::Preflight, format!("OPTIONS {API}/products/0002")),
            (Answer::Fixture, format!("GET {API}/products/0002")),
            (Answer::Fixture, format!("GET {API}/products/0004")),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn an_unanswered_external_request_fails_the_session() -> Result<()> {
    let site = TempDir::site();
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;

    let outcome: String = tab
        .eval(&format!(
            "fetch('{API}/products/0003').then(() => 'answered', (error) => error.name)"
        ))
        .await?;
    assert_eq!(outcome, "TypeError");

    let err = session.close().await.unwrap_err().to_string();
    assert!(err.contains(&format!("GET {API}/products/0003")), "{err}");
    assert!(
        err.ends_with(&format!(
            "\n  saved: {}/network.txt",
            output("an_unanswered")
        )),
        "{err}"
    );
    let network = saved_text(&take_output(), "network.txt");
    assert!(
        network.contains(&format!("Blocked GET {API}/products/0003 [")),
        "{network}"
    );
    assert!(
        network.contains(&format!("Server GET {} [Document]", server.url(""))),
        "{network}"
    );
    Ok(())
}

/// Where this file's test `prefix…` saves its output, as errors show it.
fn output(prefix: &str) -> String {
    let dir = pms_e2e::test_output_dir();
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    assert!(name.starts_with(&format!("harness.{prefix}")), "{name}");
    format!("target/pms-e2e/{name}")
}

#[tokio::test]
async fn csp_violations_and_console_errors_are_collected() -> Result<()> {
    let site = TempDir::site();
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;
    assert!(tab.problems().await?.is_empty());

    let reported: bool = tab
        .eval(
            r#"new Promise((resolve) => {
  addEventListener("securitypolicyviolation", () => resolve(true), { once: true });
  fetch("https://blocked.invalid/x").catch(() => {});
})"#,
        )
        .await?;
    assert!(reported);
    tab.run(r#"console.error("harness check", 2)"#).await?;

    let problems = tab.problems().await?;
    assert_eq!(problems.csp_violations.len(), 1, "{problems}");
    assert!(
        problems.csp_violations[0].starts_with("connect-src blocked https://blocked.invalid/x"),
        "{problems}"
    );
    assert!(
        problems
            .console_errors
            .iter()
            .any(|error| error == "harness check 2"),
        "{problems}"
    );
    let err = tab.assert_clean().await.unwrap_err().to_string();
    assert!(
        err.starts_with("the page had problems:\n  CSP violation: connect-src"),
        "{err}"
    );
    assert!(
        err.contains(&format!("\n  saved: {}/failure-", output("csp_"))),
        "{err}"
    );

    // CSP stopped the fetch before it reached the network.
    let log = session.close().await?;
    assert!(
        log.requests()
            .iter()
            .all(|request| !request.url.contains("blocked.invalid")),
        "{:?}",
        log.requests()
    );

    let saved = take_output();
    let report = saved_text(&saved, ".txt");
    for line in [
        format!("page: {}", server.url("")),
        "  CSP violation: connect-src blocked https://blocked.invalid/x".to_owned(),
        "  console error: harness check 2".to_owned(),
        format!("  Server GET {} [Document]", server.url("")),
    ] {
        assert!(report.contains(&line), "{line:?} in\n{report}");
    }
    assert!(saved_text(&saved, ".html").contains("<h1>Harness</h1>"));
    assert_eq!(saved.len(), 3, "{:?}", saved.keys());
    Ok(())
}

#[tokio::test]
async fn waits_and_clicks_follow_the_page() -> Result<()> {
    let site = TempDir::site();
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;

    tab.run(
        r#"setTimeout(() => {
  const button = document.createElement("button");
  button.textContent = "Go";
  button.addEventListener("click", (event) => {
    if (event.isTrusted) document.querySelector("h1").textContent = " Clicked ";
  });
  document.body.append(button);
}, 50)"#,
    )
    .await?;
    tab.wait_for_selector("button").await?;
    tab.click("button").await?;
    tab.wait_for_text("h1", "Clicked").await?;

    let err = tab
        .wait_for_within(
            "document.querySelector('#never')",
            Duration::from_millis(200),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("waited 200 ms for"), "{err}");
    assert!(
        err.contains(&format!("\n  saved: {}/failure-", output("waits_"))),
        "{err}"
    );
    let err = tab
        .eval::<u32>("Promise.reject(new Error('nope'))")
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("nope"), "{err}");
    let shot = tab.screenshot("after the click").await?;
    assert!(shot.ends_with("after_the_click.png"), "{}", shot.display());

    tab.assert_clean().await?;
    session.close().await?;

    let saved = take_output();
    assert!(saved_text(&saved, ".html").contains("Clicked"));
    assert!(saved_text(&saved, ".txt").contains("no CSP violations or console errors"));
    let pngs: Vec<_> = saved
        .iter()
        .filter(|(name, _)| name.ends_with(".png"))
        .collect();
    assert_eq!(pngs.len(), 2, "{:?}", saved.keys());
    assert!(pngs.iter().all(|(_, png)| png.starts_with(b"\x89PNG")));
    Ok(())
}

#[tokio::test]
async fn the_fake_camera_plays_a_y4m_file() -> Result<()> {
    let site = TempDir::site();
    let clip = site.write("camera.y4m", y4m(64, 48, 3));
    let server = StaticServer::start(site.path(), BASE).await?;
    let session = Launch::new().fake_camera(&clip).start(&server).await?;
    let tab = session.open(&server.url("")).await?;

    let size: (u32, u32) = tab
        .eval(
            r#"navigator.mediaDevices.getUserMedia({ video: true }).then((stream) => {
  const track = stream.getVideoTracks()[0];
  const { width, height } = track.getSettings();
  track.stop();
  return [width, height];
})"#,
        )
        .await?;
    assert_eq!(size, (64, 48));

    tab.assert_clean().await?;
    session.close().await?;
    Ok(())
}
