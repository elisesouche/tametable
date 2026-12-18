//! What keeps the server private to this machine, on top of binding to
//! 127.0.0.1: requests must name a loopback host and, when a browser sends
//! them, come from a loopback page. And with no vault open, only what opens
//! one is served.

use crate::{ApiError, AppState};
use axum::{
    extract::{Request, State},
    http::{
        HeaderMap, StatusCode,
        header::{HOST, ORIGIN},
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;

/// The host part of `host[:port]` or `[v6]:port`.
fn host_name(authority: &str) -> &str {
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// An `Origin` header of a page served from this machine.
pub(crate) fn loopback_origin(origin: &str) -> bool {
    origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .is_some_and(|rest| is_loopback(host_name(rest)))
}

/// Why a request does not come from this machine, if it does not.
///
/// - `Host` must be a loopback name. Otherwise a site could point its own
///   domain at 127.0.0.1 (DNS rebinding) and read or write the vault as if
///   it were same-origin.
/// - `Origin`, which browsers send on cross-site requests, form posts and
///   WebSocket upgrades, must be a loopback page. Otherwise any site could
///   post to the API (`no-cors` requests reach the server even though the
///   page cannot read the answer) or listen on `/ws`.
///
/// Requests without these headers (curl, tests, the MCP clients) pass:
/// they do not come from a web page.
pub(crate) fn foreign(headers: &HeaderMap) -> Option<&'static str> {
    let text = |h| headers.get(h).map(|v| v.to_str().unwrap_or(""));
    if let Some(host) = text(HOST)
        && !is_loopback(host_name(host))
    {
        return Some("foreign host");
    }
    if let Some(origin) = text(ORIGIN)
        && !loopback_origin(origin)
    {
        return Some("foreign origin");
    }
    None
}

/// Middleware: refuse with 403 what [`foreign`] refuses.
pub(crate) async fn local_only(req: Request, next: Next) -> Response {
    match foreign(req.headers()) {
        Some(why) => ApiError::new(StatusCode::FORBIDDEN, why).into_response(),
        None => next.run(req).await,
    }
}

/// With no vault open (`Vault::empty`), only what lets the UI open one is served:
/// everything else is a 409 `{"no_vault": true}`. Without this, paths would
/// resolve against the empty root, i.e. the working directory.
pub(crate) async fn require_vault(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let open = matches!(
        path,
        "/ws" | "/api/vaults" | "/api/vault/open" | "/api/geocode"
    ) || !(path.starts_with("/api/") || path.starts_with("/files/"));
    if open || !s.vault.read().await.is_placeholder() {
        return next.run(req).await;
    }
    ApiError(
        StatusCode::CONFLICT,
        json!({"error": "no vault is open", "no_vault": true}),
    )
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(axum::http::HeaderName, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn loopback_pages_and_tools_pass() {
        assert_eq!(foreign(&headers(&[])), None);
        for host in [
            "127.0.0.1:7700",
            "localhost:5173",
            "[::1]:7711",
            "LOCALHOST",
        ] {
            assert_eq!(foreign(&headers(&[(HOST, host)])), None, "{host}");
        }
        let h = headers(&[(HOST, "127.0.0.1:7700"), (ORIGIN, "http://localhost:5173")]);
        assert_eq!(foreign(&h), None);
    }

    #[test]
    fn other_sites_are_refused() {
        // DNS rebinding: a foreign name resolved to 127.0.0.1
        let h = headers(&[
            (HOST, "evil.example:7700"),
            (ORIGIN, "http://evil.example:7700"),
        ]);
        assert_eq!(foreign(&h), Some("foreign host"));
        // a cross-site request, or a WebSocket opened by another site
        let h = headers(&[(HOST, "127.0.0.1:7700"), (ORIGIN, "https://evil.example")]);
        assert_eq!(foreign(&h), Some("foreign origin"));
        // sandboxed iframes and file:// pages
        let h = headers(&[(ORIGIN, "null")]);
        assert_eq!(foreign(&h), Some("foreign origin"));
        // a loopback name as a prefix of another
        let h = headers(&[(ORIGIN, "http://localhost.evil.example")]);
        assert_eq!(foreign(&h), Some("foreign origin"));
    }
}
