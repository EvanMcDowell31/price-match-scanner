//! wasm-bindgen's library and the `wasm-bindgen` crate must be one release.
//!
//! The glue generator and the macros that wrote the wasm share a schema. When
//! the two differ, `Bindgen` fails with a schema error after the whole build;
//! reading Cargo.lock first turns that into a clear message up front.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::Result;

#[derive(Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
}

/// The one version Cargo.lock pins for both `wasm-bindgen` and
/// `wasm-bindgen-cli-support`.
pub fn bindgen_version(lock_text: &str) -> Result<String> {
    let lock: Lock = toml::from_str(lock_text).map_err(|err| format!("Cargo.lock: {err}"))?;
    let library = only_version(&lock, "wasm-bindgen-cli-support")?;
    let macros = only_version(&lock, "wasm-bindgen")?;
    if library != macros {
        return Err(format!(
            "Cargo.lock has wasm-bindgen {macros} but wasm-bindgen-cli-support {library}. \
             They must be the same release, or the generated glue won't match the wasm: \
             pin both to one version in the root Cargo.toml."
        ));
    }
    Ok(library.to_owned())
}

fn only_version<'a>(lock: &'a Lock, name: &str) -> Result<&'a str> {
    let versions: BTreeSet<&str> = lock
        .package
        .iter()
        .filter(|package| package.name == name)
        .map(|package| package.version.as_str())
        .collect();
    let mut found = versions.iter();
    match (found.next(), found.next()) {
        (Some(version), None) => Ok(version),
        (None, _) => Err(format!("Cargo.lock has no {name}")),
        (Some(_), Some(_)) => Err(format!(
            "Cargo.lock has several releases of {name} ({}); dist needs exactly one",
            versions.into_iter().collect::<Vec<_>>().join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::bindgen_version;

    fn lock(packages: &[(&str, &str)]) -> String {
        let mut text = String::from("version = 4\n");
        for (name, version) in packages {
            text.push_str(&format!(
                "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n"
            ));
        }
        text
    }

    #[test]
    fn the_workspace_lock_matches() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock");
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(bindgen_version(&text).unwrap(), "0.2.130");
    }

    #[test]
    fn matching_versions_pass() {
        let text = lock(&[
            ("wasm-bindgen", "0.2.130"),
            ("wasm-bindgen-cli-support", "0.2.130"),
            ("serde", "1.0.228"),
        ]);
        assert_eq!(bindgen_version(&text).unwrap(), "0.2.130");
    }

    #[test]
    fn a_tampered_lock_is_refused() {
        let text = lock(&[
            ("wasm-bindgen", "0.2.130"),
            ("wasm-bindgen-cli-support", "0.2.129"),
        ]);
        let err = bindgen_version(&text).unwrap_err();
        assert!(err.contains("wasm-bindgen 0.2.130"), "{err}");
        assert!(err.contains("wasm-bindgen-cli-support 0.2.129"), "{err}");
    }

    #[test]
    fn a_missing_or_doubled_crate_is_refused() {
        let missing = lock(&[("wasm-bindgen", "0.2.130")]);
        assert!(
            bindgen_version(&missing)
                .unwrap_err()
                .contains("no wasm-bindgen-cli-support")
        );
        let doubled = lock(&[
            ("wasm-bindgen", "0.2.130"),
            ("wasm-bindgen", "0.2.129"),
            ("wasm-bindgen-cli-support", "0.2.130"),
        ]);
        assert!(
            bindgen_version(&doubled)
                .unwrap_err()
                .contains("several releases")
        );
    }
}
