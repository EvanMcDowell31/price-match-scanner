//! The app shell from `dist/`, as a user would load it.

use pms_e2e::{Launch, Result, StaticServer};

use crate::shell::{assert_only_static_server, wait_for_screen};

#[tokio::test]
async fn the_shell_loads_offline_ready_on_its_own_origin() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new().start(&server).await?;
    let tab = session.open(&server.url("")).await?;

    wait_for_screen(&tab, "Scan").await?;
    tab.wait_for_selector("nav a[href='#/scan'][aria-current='page']")
        .await?;
    tab.wait_for_text(".store-button", "Pick your store")
        .await?;

    let worker = tab.service_worker().await?;
    assert_eq!(worker.scope, server.url(""));
    assert_eq!(worker.script, server.url("sw.js"));
    tab.assert_clean().await?;

    let log = session.close().await?;
    let requests = assert_only_static_server(&log, &server);
    // The log sees the page and the service worker: only the precache asks
    // for index.html by name (the page loads the folder's URL), and for the
    // decoder, which the shell itself never starts.
    for file in ["/pms_web_bg.", "/pms_decoder_bg.", "/sw.js", "/index.html"] {
        assert!(
            requests.iter().any(|request| request.url.contains(file)),
            "no request for {file}: {requests:#?}"
        );
    }
    Ok(())
}
