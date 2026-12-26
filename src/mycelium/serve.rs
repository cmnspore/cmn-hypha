use std::path::{Component, Path, PathBuf};

use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

use crate::api::Output;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::site::Site;

/// Serve the public files of a site on the loopback interface until the process ends.
pub fn serve(out: &Output, site: &Site, port: u16) -> Result<serde_json::Value> {
    let entry = site.require_entry()?;
    let public =
        std::fs::canonicalize(&site.dir.public).map_err(|e| HyphaError::io(&site.dir.public, e))?;
    let server = Server::http(("127.0.0.1", port))
        .map_err(|e| HyphaError::new(ErrorCode::ServerFailed, e.to_string()))?;
    // Port 0 lets the system choose one.
    let base_url = format!("http://{}", server.server_addr());
    // The caller needs the address while the server runs, so it is data, not the result.
    out.data(
        "server_started",
        json!({
            "domain": site.domain,
            "public_path": public,
            "base_url": base_url,
            "cmn_json_url": format!("{base_url}/.well-known/cmn.json"),
            "serial": entry.serial(),
        }),
    );
    for request in server.incoming_requests() {
        let path = request.url().to_owned();
        let status = answer(&public, request);
        out.log_data(
            if status < 400 { "info" } else { "warn" },
            "http_request",
            "request served",
            json!({ "request_url": format!("{base_url}{path}"), "http_status": status }),
        );
    }
    Ok(json!({ "status": "stopped" }))
}

fn answer(public: &Path, request: Request) -> u16 {
    if !matches!(request.method(), Method::Get | Method::Head) {
        return refuse(request, 405);
    }
    let Some(path) = public_file(public, request.url()) else {
        return refuse(request, 404);
    };
    let Ok(file) = std::fs::File::open(&path) else {
        return refuse(request, 404);
    };
    let mut response = Response::from_file(file);
    for (name, value) in [
        ("Content-Type", content_type(&path)),
        ("X-Content-Type-Options", "nosniff"),
    ] {
        if let Ok(header) = Header::from_bytes(name, value) {
            response.add_header(header);
        }
    }
    // The other side may have gone away.
    let _ = request.respond(response);
    200
}

fn refuse(request: Request, status: u16) -> u16 {
    let _ = request.respond(Response::empty(status));
    status
}

/// The file a request means, if it is inside the public directory after following links.
fn public_file(public: &Path, url: &str) -> Option<PathBuf> {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let decoded = percent_decode(path.trim_start_matches('/'))?;
    let relative = Path::new(&decoded);
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let mut path = public.join(relative);
    if path.is_dir() {
        path.push("index.html");
    }
    let path = std::fs::canonicalize(path).ok()?;
    (path.starts_with(public) && path.is_file()).then_some(path)
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        if *first == b'%' {
            let digits = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(digits, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("json") => "application/json",
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_public_files_are_found() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        let public = root.join("public");
        std::fs::create_dir_all(public.join("a b")).unwrap();
        std::fs::write(public.join("a b/file"), "x").unwrap();
        std::fs::write(root.join("private.pem"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../private.pem", public.join("link")).unwrap();
        assert!(public_file(&public, "/a%20b/file?x").is_some());
        for url in [
            "/../private.pem",
            "/%2e%2e/private.pem",
            "/a%20b/..%2f..%2fprivate.pem",
            "/link",
            "/missing",
            "/%zz",
        ] {
            assert!(public_file(&public, url).is_none(), "{url}");
        }
    }
}
