//! The static server, without a browser.

use pms_e2e::{BASE, StaticServer};

use crate::support::{TempDir, get};

#[tokio::test]
async fn files_are_served_under_the_mount_with_their_types() {
    let dir = TempDir::new("served");
    dir.write("index.html", "<h1>index</h1>");
    dir.write("404.html", "<h1>missing</h1>");
    for name in [
        "a.wasm",
        "a.js",
        "a.css",
        "manifest.webmanifest",
        "a.svg",
        "a.png",
    ] {
        dir.write(name, name);
    }
    let server = StaticServer::start(dir.path(), BASE).await.unwrap();
    let origin = server.origin().to_owned();
    assert_eq!(server.url(""), format!("{origin}/price-match-scanner/"));
    assert_eq!(
        server.url("/sw.js"),
        format!("{origin}/price-match-scanner/sw.js")
    );

    let index = get(&origin, "/price-match-scanner/").await;
    assert_eq!(index.status, 200);
    assert_eq!(index.body, b"<h1>index</h1>");
    assert_eq!(index.header("content-type"), Some("text/html"));
    assert_eq!(index.header("cache-control"), Some("no-cache"));

    for (name, content_type) in [
        ("a.wasm", "application/wasm"),
        ("a.js", "text/javascript"),
        ("a.css", "text/css"),
        ("manifest.webmanifest", "application/manifest+json"),
        ("a.svg", "image/svg+xml"),
        ("a.png", "image/png"),
    ] {
        let response = get(&origin, &format!("/price-match-scanner/{name}?v=1")).await;
        assert_eq!(response.status, 200, "{name}");
        assert_eq!(
            response.header("content-type"),
            Some(content_type),
            "{name}"
        );
        assert_eq!(response.body, name.as_bytes());
    }
}

#[tokio::test]
async fn everything_else_is_missing_or_redirected() {
    let dir = TempDir::new("missing");
    dir.write("index.html", "<h1>index</h1>");
    dir.write("404.html", "<h1>missing</h1>");
    let secret = TempDir::new("outside");
    secret.write("secret.txt", "secret");
    let server = StaticServer::start(dir.path(), BASE).await.unwrap();
    let origin = server.origin();

    let bare = get(origin, "/price-match-scanner").await;
    assert_eq!(bare.status, 308);
    assert_eq!(bare.header("location"), Some("/price-match-scanner/"));

    let missing = get(origin, "/price-match-scanner/missing.js").await;
    assert_eq!(missing.status, 404);
    assert_eq!(missing.body, b"<h1>missing</h1>");
    assert_eq!(missing.header("cache-control"), Some("no-cache"));

    assert_eq!(get(origin, "/").await.status, 404);
    assert_eq!(get(origin, "/index.html").await.status, 404);
    assert_eq!(get(origin, "/price-match-scannerx/").await.status, 404);
    let name = secret.path().file_name().unwrap().to_str().unwrap();
    for escape in [
        format!("/price-match-scanner/../{name}/secret.txt"),
        format!("/price-match-scanner/%2e%2e/{name}/secret.txt"),
        format!("/price-match-scanner/..%2f{name}%2fsecret.txt"),
    ] {
        let response = get(origin, &escape).await;
        assert_ne!(response.body, b"secret", "{escape}");
    }
}

#[tokio::test]
async fn the_root_mount_serves_everything() {
    let dir = TempDir::new("root");
    dir.write("index.html", "<h1>index</h1>");
    let server = StaticServer::start(dir.path(), "/").await.unwrap();
    assert_eq!(server.url("x.js"), format!("{}/x.js", server.origin()));
    let index = get(server.origin(), "/").await;
    assert_eq!(index.status, 200);
    assert_eq!(index.body, b"<h1>index</h1>");
    assert!(StaticServer::start(dir.path(), "/no-slash").await.is_err());
}
