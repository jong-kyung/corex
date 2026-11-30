//! A web server on localhost that answers with the files a test gives it, as a stand-in
//! for GitHub's releases.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub struct Server {
    pub url: String,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// Every path asked for, in order.
    pub asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let (served, logged) = (files.clone(), asked.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut request).is_err() {
                    continue;
                }
                // The headers, which nothing here needs.
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    line.clear();
                }
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                logged.lock().unwrap().push(path.clone());
                let body = served.lock().unwrap().get(&path).cloned();
                let (status, body) = match body {
                    Some(body) => ("200 OK", body),
                    None => ("404 Not Found", b"not found".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        Self { url, files, asked }
    }

    pub fn serve(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_owned(), body.into());
    }
}

/// The name of this machine's release archive, as rexview looks for it.
pub fn archive_name() -> String {
    let system = match std::env::consts::OS {
        "macos" => "apple-darwin",
        _ => "unknown-linux-musl",
    };
    format!("rexview-{}-{system}.tar.gz", std::env::consts::ARCH)
}

/// Serves release `version` of rexview under `/releases`, as the latest one when `latest`
/// is set, with an archive whose rexview is a script that prints the version, and the
/// archive's checksum, or `checksum` in its place.
pub fn serve_release(server: &Server, version: &str, latest: bool, checksum: Option<&str>) {
    serve_release_reporting(server, version, version, latest, checksum);
}

/// Like [`serve_release`], with a rexview that says it is `reports`.
pub fn serve_release_reporting(
    server: &Server,
    version: &str,
    reports: &str,
    latest: bool,
    checksum: Option<&str>,
) {
    let dir = tempfile::TempDir::new().unwrap();
    let rexview = dir.path().join("rexview");
    std::fs::write(&rexview, format!("#!/bin/sh\necho rexview {reports}\n")).unwrap();
    std::fs::set_permissions(
        &rexview,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let packed = std::process::Command::new("tar")
        .args(["-czf", "archive.tar.gz", "rexview"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(packed.success());
    let archive = std::fs::read(dir.path().join("archive.tar.gz")).unwrap();
    let sum = std::process::Command::new("sh")
        .arg("-c")
        .arg("sha256sum archive.tar.gz 2>/dev/null || shasum -a 256 archive.tar.gz")
        .current_dir(dir.path())
        .output()
        .unwrap();
    let sum = String::from_utf8(sum.stdout).unwrap();
    let sum = checksum.unwrap_or(sum.split_whitespace().next().unwrap());

    let name = archive_name();
    let at = |file: &str| format!("/downloads/{version}/{file}");
    server.serve(&at(&name), archive);
    server.serve(&at(&format!("{name}.sha256")), format!("{sum}  {name}\n"));
    let release = serde_json::json!({
        "tag_name": format!("v{version}"),
        "assets": [
            { "name": name, "browser_download_url": format!("{}{}", server.url, at(&name)) },
            {
                "name": format!("{name}.sha256"),
                "browser_download_url": format!("{}{}", server.url, at(&format!("{name}.sha256"))),
            },
        ],
    });
    server.serve(&format!("/releases/tags/v{version}"), release.to_string());
    if latest {
        server.serve("/releases/latest", release.to_string());
    }
}
