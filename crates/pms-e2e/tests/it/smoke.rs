//! The hello app from `dist/`, as a user would load it.

use pms_e2e::{Answer, Launch, Result, StaticServer};

#[tokio::test]
async fn the_hello_app_loads_offline_ready_and_reaches_the_decoder() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let mut tab = session.open(&server.url("")).await?;

    tab.wait_for_text("h1", "Price Match Scanner").await?;
    tab.click("button").await?;
    tab.wait_for_text("#decoder-reply", "The decoder worker replied: ping")
        .await?;

    let worker = tab.service_worker().await?;
    assert_eq!(worker.scope, server.url(""));
    assert_eq!(worker.script, server.url("sw.js"));
    tab.assert_clean().await?;

    let log = session.close().await?;
    let requests = log.requests();
    let elsewhere: Vec<_> = requests
        .iter()
        .filter(|request| {
            request.answer != Answer::Server
                || !request.url.starts_with(&format!("{}/", server.origin()))
        })
        .collect();
    assert!(
        elsewhere.is_empty(),
        "requests beyond the static server: {elsewhere:#?}"
    );
    // The log sees the page and the service worker: only the precache asks
    // for index.html by name (the page loads the folder's URL).
    for file in ["/pms_web_bg.", "/pms_decoder_bg.", "/sw.js", "/index.html"] {
        assert!(
            requests.iter().any(|request| request.url.contains(file)),
            "no request for {file}: {requests:#?}"
        );
    }
    Ok(())
}
