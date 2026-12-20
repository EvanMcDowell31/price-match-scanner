//! The wasm32 release build and wasm-bindgen, linked as a library.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;
use wasm_bindgen_cli_support::Bindgen;

use super::Result;

/// The raw `.wasm` files cargo built.
pub struct Built {
    pub app: PathBuf,
    pub decoder: PathBuf,
}

/// One module after wasm-bindgen: the glue and the wasm it loads.
pub struct Module {
    /// The output name before hashing, such as `pms_web`.
    pub stem: String,
    pub js: String,
    pub wasm: Vec<u8>,
}

/// One line of cargo's `--message-format=json` output; only artifacts matter.
#[derive(Deserialize)]
struct Message {
    reason: String,
    target: Option<Target>,
    #[serde(default)]
    filenames: Vec<String>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
}

/// Builds both wasm crates in one cargo process and finds their `.wasm` files.
/// `features` are pms-web's alone. Paths under `home` are rewritten to `~`
/// in the wasm (panic messages name the source files of dependencies, which
/// live in the cargo home).
pub fn build(root: &Path, home: Option<&str>, features: &[String]) -> Result<Built> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut command = Command::new(cargo);
    if let Some(home) = home {
        command.arg("--config").arg(remap_home(home));
    }
    command.current_dir(root).args([
        "build",
        "--release",
        "--locked",
        "--target",
        "wasm32-unknown-unknown",
        "-p",
        "pms-web",
        "-p",
        "pms-decoder",
        "--message-format=json-render-diagnostics",
    ]);
    if let Some(list) = web_features(features) {
        command.arg("--features").arg(list);
    }
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| format!("running cargo: {err}"))?;
    if !output.status.success() {
        return Err(format!("cargo build for wasm32 failed ({})", output.status));
    }
    let messages = String::from_utf8_lossy(&output.stdout);
    Ok(Built {
        app: artifact(&messages, "pms_web")?,
        decoder: artifact(&messages, "pms_decoder")?,
    })
}

/// A `--config` value adding `--remap-path-prefix=<home>=~` to the wasm32
/// rustflags. Config arrays merge, so rustflags from `.cargo/config.toml`
/// stay; a `RUSTFLAGS` variable replaces them all, which the dist check on
/// the home path then catches.
fn remap_home(home: &str) -> String {
    let flag = serde_json::Value::String(format!("--remap-path-prefix={home}=~"));
    format!("target.wasm32-unknown-unknown.rustflags=[{flag}]")
}

/// The `--features` value that turns `features` on in pms-web alone, if any.
fn web_features(features: &[String]) -> Option<String> {
    let list: Vec<String> = features
        .iter()
        .map(|name| format!("pms-web/{name}"))
        .collect();
    (!list.is_empty()).then(|| list.join(","))
}

/// The `.wasm` file cargo reported for the library target `lib`.
fn artifact(messages: &str, lib: &str) -> Result<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Message>(line).ok())
        .filter(|message| message.reason == "compiler-artifact")
        .filter(|message| {
            message
                .target
                .as_ref()
                .is_some_and(|target| target.name == lib)
        })
        .flat_map(|message| message.filenames)
        .find(|file| file.ends_with(".wasm"))
        .map(PathBuf::from)
        .ok_or_else(|| format!("cargo reported no {lib}.wasm"))
}

/// Runs wasm-bindgen for the browser (`--target web`), without TypeScript and
/// without the name and producers sections. It writes into a folder of its
/// own next to the input, in cargo's target dir, which is gone once the two
/// files are read; dist then names them by hash.
pub fn bindgen(path: &Path) -> Result<Module> {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("{} has no file name", path.display()))?
        .to_owned();
    let out = path.with_file_name(format!("pms-dist-bindgen-{stem}-{}", std::process::id()));
    if out.exists() {
        fs::remove_dir_all(&out).map_err(|err| format!("removing {}: {err}", out.display()))?;
    }
    let failed =
        |err: &dyn std::fmt::Display| format!("wasm-bindgen on {}: {err:#}", path.display());
    Bindgen::new()
        .input_path(path)
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .web(true)
        .map_err(|err| failed(&err))?
        .generate(&out)
        .map_err(|err| failed(&err))?;

    // Every file needs a hashed name, and dist knows only these two; snippets
    // or a separate start file would need more.
    let (js_name, wasm_name) = (format!("{stem}.js"), format!("{stem}_bg.wasm"));
    let entries = fs::read_dir(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    for entry in entries {
        let name = entry
            .map_err(|err| format!("{}: {err}", out.display()))?
            .file_name();
        if name != js_name.as_str() && name != wasm_name.as_str() {
            return Err(format!(
                "wasm-bindgen wrote {} for {stem}, which dist doesn't hash or copy yet",
                name.to_string_lossy()
            ));
        }
    }
    let read = |name: &str| {
        let file = out.join(name);
        fs::read(&file).map_err(|err| format!("reading {}: {err}", file.display()))
    };
    let js = String::from_utf8(read(&js_name)?)
        .map_err(|_| format!("{js_name} from wasm-bindgen is not UTF-8"))?;
    let wasm = read(&wasm_name)?;
    fs::remove_dir_all(&out).map_err(|err| format!("removing {}: {err}", out.display()))?;
    Ok(Module { stem, js, wasm })
}

#[cfg(test)]
mod tests {
    use super::{artifact, remap_home, web_features};

    #[test]
    fn features_go_to_pms_web_alone() {
        assert_eq!(web_features(&[]), None);
        assert_eq!(
            web_features(&["test-clock".to_owned(), "x".to_owned()]).as_deref(),
            Some("pms-web/test-clock,pms-web/x")
        );
    }

    #[test]
    fn the_home_folder_is_remapped_with_a_toml_string() {
        assert_eq!(
            remap_home(r#"/home/a "b"\c"#),
            r#"target.wasm32-unknown-unknown.rustflags=["--remap-path-prefix=/home/a \"b\"\\c=~"]"#
        );
    }

    #[test]
    fn finds_the_wasm_artifact_of_a_library() {
        let messages = r#"{"reason":"compiler-artifact","target":{"name":"pms_core"},"filenames":["/t/libpms_core.rlib"]}
{"reason":"build-script-executed","package_id":"x"}
{"reason":"compiler-artifact","target":{"name":"pms_web"},"filenames":["/t/libpms_web.rlib","/t/pms_web.wasm"]}
not json
{"reason":"build-finished","success":true}"#;
        assert_eq!(
            artifact(messages, "pms_web").unwrap().to_str(),
            Some("/t/pms_web.wasm")
        );
        assert!(artifact(messages, "pms_core").is_err());
        assert!(artifact(messages, "pms_decoder").is_err());
    }
}
