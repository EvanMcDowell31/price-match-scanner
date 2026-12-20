//! What the report says about the machine and the decoder build: the CPU
//! model, and rxing's version and features. Nothing else.

use std::process::Command;

/// rxing's version in Cargo.lock (a test pins it).
pub const RXING_VERSION: &str = "0.9.4";
/// rxing's features in the decoder: the workspace's set plus pms-decoder's
/// `wasm_support` (a test pins both against the manifests).
pub const RXING_FEATURES: [&str; 4] = ["oned", "decoders", "encoding_rs", "wasm_support"];
/// Also on in the native bench build, through pms-e2e (the card's QR round
/// trip). The decoder's UPC/EAN reader never reaches it.
pub const RXING_NATIVE_EXTRA_FEATURES: [&str; 1] = ["qrcode"];

/// The CPU model: `sysctl -n machdep.cpu.brand_string` on macOS, the first
/// `model name` in /proc/cpuinfo on Linux, else "unknown".
pub fn cpu_model() -> String {
    let sysctl = Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());
    if let Some(s) = sysctl {
        return s;
    }
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_owned())
        })
        .unwrap_or_else(|| "unknown".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = include_str!("../../../Cargo.lock");
    const WORKSPACE: &str = include_str!("../../../Cargo.toml");
    const DECODER: &str = include_str!("../../pms-decoder/Cargo.toml");
    const E2E: &str = include_str!("../../pms-e2e/Cargo.toml");

    #[test]
    fn rxing_version_matches_the_lock() {
        let entry = format!("name = \"rxing\"\nversion = \"{RXING_VERSION}\"");
        assert!(LOCK.contains(&entry), "Cargo.lock has another rxing");
        let pin = format!("rxing = {{ version = \"={RXING_VERSION}\"");
        assert!(WORKSPACE.contains(&pin));
    }

    #[test]
    fn rxing_features_match_the_manifests() {
        let line = WORKSPACE
            .lines()
            .find(|l| l.starts_with("rxing = "))
            .unwrap();
        let declared: Vec<&str> = line
            .split("features = [")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .split(',')
            .map(|f| f.trim().trim_matches('"'))
            .collect();
        assert_eq!(declared, RXING_FEATURES[..3]);
        assert!(DECODER.contains("rxing = { workspace = true, features = [\"wasm_support\"] }"));
        assert!(E2E.contains("rxing = { workspace = true, features = [\"qrcode\"] }"));
    }

    #[test]
    fn cpu_model_is_one_line() {
        let cpu = cpu_model();
        assert!(!cpu.is_empty() && !cpu.contains('\n'), "{cpu:?}");
    }
}
