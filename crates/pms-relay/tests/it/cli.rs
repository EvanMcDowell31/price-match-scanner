//! The binary: `mint-token --label`, `--version`, and bad arguments.

use std::process::Command;

use pms_relay::auth::{TokenSet, hash_token, hex};

use crate::support::*;

fn relay() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pms-relay"))
}

#[tokio::test]
async fn mint_token_prints_a_token_once_and_its_hash_line() {
    let out = relay()
        .args(["mint-token", "--label", "owner-phone"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let token = lines
        .iter()
        .find(|l| {
            l.len() == 64
                && l.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .unwrap_or_else(|| panic!("no token in {text}"));
    let hash_line = lines
        .iter()
        .find(|l| l.starts_with("owner-phone:"))
        .unwrap_or_else(|| panic!("no hash line in {text}"));
    assert_eq!(
        *hash_line,
        format!("owner-phone:{}", hex(&hash_token(token)))
    );
    assert_eq!(text.matches(token).count(), 1, "the token is printed once");

    // The hash line admits the token, and only it.
    let set = TokenSet::parse(hash_line).unwrap();
    assert_eq!(set.check(token).unwrap().label, "owner-phone");
    let app = app(
        config_with(&[("RELAY_TOKEN_SHA256", hash_line)]),
        Scripted::fixtures(),
    );
    let got = send(
        &app,
        axum::extract::Request::builder()
            .uri(format!("{KEEPA}?gtin={}", example()))
            .header("origin", ORIGIN)
            .header("authorization", format!("Bearer {token}")),
    )
    .await;
    assert_eq!(got.status, 200, "{}", got.body);

    // A second run makes a different token.
    let again = relay()
        .args(["mint-token", "--label", "owner-phone"])
        .output()
        .unwrap();
    assert!(!String::from_utf8(again.stdout).unwrap().contains(token));
}

#[test]
fn bad_labels_and_arguments_exit_2() {
    for args in [
        &["mint-token", "--label", "has space"][..],
        &["mint-token", "--label", "a:b"],
        &["mint-token", "--label", ""],
        &["mint-token"],
        &["mint-token", "owner-phone"],
        &["serve", "now"],
        &["--nope"],
    ] {
        let out = relay().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn version() {
    let out = relay().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("pms-relay {}\n", pms_relay::VERSION)
    );
}

#[test]
fn a_bad_config_stops_at_startup() {
    let out = relay()
        .env("BIND_ADDR", "not-an-address")
        .env("KEEPA_KEY", SENTINEL)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("BIND_ADDR"), "{err}");
    assert!(!err.contains(SENTINEL), "{err}");
}
