//! `cargo xtask serve`: serves `dist/` at `/price-match-scanner/` on loopback,
//! as GitHub Pages would, for trying the built site by hand.
//!
//! It only listens; it never opens a browser.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;
use tokio::net::TcpListener;
use tower_http::services::ServeDir;

const USAGE: &str = "usage: cargo xtask serve [--dir PATH] [--port N] [--host ADDRESS]

  --dir PATH      the site to serve (default: dist/ in the workspace)
  --port N        the port (default 8080; 0 picks a free one)
  --host ADDRESS  a loopback address, 127.0.0.1 or ::1 (default 127.0.0.1);
                  anything else is refused";

/// Where the site is mounted, as on GitHub Pages.
const MOUNT: &str = "/price-match-scanner";

const DEFAULT_PORT: u16 = 8080;

#[derive(Debug, PartialEq)]
struct Options {
    dir: PathBuf,
    host: IpAddr,
    port: u16,
}

/// Runs the command with the arguments after its name.
pub fn run(args: &[String]) -> ExitCode {
    let options = match parse_args(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("xtask serve: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match serve(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask serve: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `Ok(None)` asks for the usage text.
fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut dir = None;
    let mut host = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut port = DEFAULT_PORT;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "-h" | "--help" => return Ok(None),
            "--dir" | "--port" | "--host" => {
                let value = match inline {
                    Some(value) => value,
                    None => rest
                        .next()
                        .cloned()
                        .ok_or_else(|| format!("{flag} needs a value"))?,
                };
                match flag {
                    "--dir" => dir = Some(PathBuf::from(value)),
                    "--port" => {
                        port = value.parse().map_err(|_| {
                            format!("--port takes a number up to 65535, not {value:?}")
                        })?;
                    }
                    _ => host = loopback(&value)?,
                }
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let dir = dir.unwrap_or_else(|| workspace_root().join("dist"));
    Ok(Some(Options { dir, host, port }))
}

/// `address` as an IP, only if it is a loopback one.
fn loopback(address: &str) -> Result<IpAddr, String> {
    let ip: IpAddr = address
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .map_err(|_| {
            format!("--host takes a loopback address such as 127.0.0.1, not {address:?}")
        })?;
    if ip.is_loopback() {
        Ok(ip)
    } else {
        Err(format!(
            "refusing to listen on {ip}: only a loopback address (127.0.0.1 or ::1) is allowed"
        ))
    }
}

fn workspace_root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
}

/// The site at the mount; anything else is a 404.
fn app(dir: &Path) -> Router {
    Router::new()
        .nest_service(MOUNT, ServeDir::new(dir))
        .layer(map_response(no_cache))
}

/// Every response says `no-cache`, so the browser always revalidates.
async fn no_cache(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

/// Listens on `host:port` (the port may be 0) and returns the listener.
async fn bind(host: IpAddr, port: u16) -> Result<TcpListener, String> {
    TcpListener::bind(SocketAddr::new(host, port))
        .await
        .map_err(|err| format!("can't listen on {host}:{port}: {err}"))
}

/// The address the site is at, for the terminal.
fn url(addr: SocketAddr) -> String {
    format!("http://{addr}{MOUNT}/")
}

fn serve(options: &Options) -> Result<(), String> {
    if !options.dir.join("index.html").is_file() {
        return Err(format!(
            "{} holds no site (no index.html); run `cargo xtask dist` first",
            options.dir.display()
        ));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("starting the runtime: {err}"))?;
    runtime.block_on(async {
        let listener = bind(options.host, options.port).await?;
        let addr = listener.local_addr().map_err(|err| err.to_string())?;
        println!(
            "serving {} at {} (stop with Ctrl-C)",
            options.dir.display(),
            url(addr)
        );
        axum::serve(listener, app(&options.dir))
            .await
            .map_err(|err| format!("serving: {err}"))
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpStream;

    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn defaults() {
        let options = parse_args(&[]).unwrap().unwrap();
        assert_eq!(options.dir, workspace_root().join("dist"));
        assert_eq!(options.host, IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(options.port, 8080);
    }

    #[test]
    fn flags_take_separate_or_inline_values() {
        let options = parse_args(&args(&["--dir", "site", "--port=0", "--host", "::1"]))
            .unwrap()
            .unwrap();
        assert_eq!(options.dir, PathBuf::from("site"));
        assert_eq!(options.port, 0);
        assert_eq!(options.host, "::1".parse::<IpAddr>().unwrap());
        assert!(parse_args(&args(&["--help"])).unwrap().is_none());
    }

    #[test]
    fn only_a_loopback_address_is_accepted() {
        for ok in ["127.0.0.1", "127.0.0.2", "::1", "[::1]"] {
            assert!(parse_args(&args(&["--host", ok])).is_ok(), "{ok}");
        }
        for bad in [
            "0.0.0.0",
            "::",
            "192.168.1.5",
            "10.0.0.1",
            "8.8.8.8",
            "localhost",
            "",
        ] {
            assert!(parse_args(&args(&["--host", bad])).is_err(), "{bad}");
        }
        let err = parse_args(&args(&["--host", "0.0.0.0"])).unwrap_err();
        assert!(err.contains("refusing to listen on 0.0.0.0"), "{err}");
    }

    #[test]
    fn bad_arguments_are_refused() {
        for bad in [
            &["--port"][..],
            &["--port", "99999"],
            &["--port", "x"],
            &["--open"],
            &["site"],
        ] {
            assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
        }
    }

    /// One GET over a plain socket: status, content type and body.
    fn get(addr: SocketAddr, path: &str) -> (u16, Option<String>, Vec<u8>) {
        let mut stream = TcpStream::connect(addr).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        let content_type = head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-type")
                .then(|| value.trim().to_owned())
        });
        (status, content_type, raw[end + 4..].to_vec())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn serves_files_under_the_mount_with_their_types() {
        let dir = std::env::temp_dir().join(format!("xtask-serve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), "<h1>index</h1>").unwrap();
        std::fs::write(dir.join("a.wasm"), b"\0asm").unwrap();
        std::fs::write(dir.join("a.png"), b"png").unwrap();
        std::fs::write(dir.join("manifest.webmanifest"), "{}").unwrap();

        let listener = bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0).await.unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(addr.ip().is_loopback());
        assert_ne!(addr.port(), 0);
        assert_eq!(
            url(addr),
            format!("http://127.0.0.1:{}/price-match-scanner/", addr.port())
        );
        let site = dir.clone();
        tokio::spawn(async move { axum::serve(listener, app(&site)).await });

        let (status, kind, body) = get(addr, "/price-match-scanner/");
        assert_eq!((status, body.as_slice()), (200, &b"<h1>index</h1>"[..]));
        assert_eq!(kind.as_deref(), Some("text/html"));
        let (status, kind, body) = get(addr, "/price-match-scanner/a.wasm");
        assert_eq!((status, body.as_slice()), (200, &b"\0asm"[..]));
        assert_eq!(kind.as_deref(), Some("application/wasm"));
        let (_, kind, _) = get(addr, "/price-match-scanner/a.png");
        assert_eq!(kind.as_deref(), Some("image/png"));
        let (_, kind, _) = get(addr, "/price-match-scanner/manifest.webmanifest");
        assert!(
            kind.as_deref().is_some_and(|kind| kind.contains("json")),
            "{kind:?}"
        );
        assert_eq!(get(addr, "/price-match-scanner/missing.js").0, 404);
        assert_eq!(get(addr, "/index.html").0, 404);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_without_a_site_is_refused() {
        let dir = std::env::temp_dir().join(format!("xtask-serve-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let options = Options {
            dir: dir.clone(),
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
        };
        let err = serve(&options).unwrap_err();
        assert!(err.contains("holds no site"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
