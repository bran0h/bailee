//! HTTP API, WebSocket event feed and the embedded web UI.

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Body,
    extract::{
        Path, Query, State,
        ws::{Message as WsMessage, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use mail_parser::MimeHeaders;
use rust_embed::Embed;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tower_http::compression::CompressionLayer;

use crate::{
    extract, mail, metrics,
    store::{Filter, Store, Summary},
};

#[derive(Embed)]
#[folder = "../ui/.output/public"]
#[allow_missing = true]
struct Assets;

/// Whether the web UI was built before compiling (it is embedded at build time).
pub fn ui_embedded() -> bool {
    Assets::get("index.html").is_some()
}

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub relays: Arc<crate::relay::Relays>,
    pub smtp_addr: String,
    pub smtps_addr: Option<String>,
    pub starttls: bool,
    pub tls_cert_pem: Option<Arc<str>>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/info", get(info))
        .route("/api/smtp/certificate.pem", get(certificate))
        .route("/metrics", get(prometheus))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/messages", get(list).delete(clear))
        .route("/api/messages/read", post(mark_all_read))
        .route("/api/messages/bulk", post(bulk))
        .route("/api/mailboxes", get(mailboxes))
        .route("/api/messages/latest", get(latest))
        .route(
            "/api/messages/{id}",
            get(detail).delete(delete_one).patch(update),
        )
        .route("/api/messages/{id}/raw", get(raw))
        .route("/api/messages/{id}/html", get(html))
        .route("/api/messages/{id}/attachments/{index}", get(attachment))
        .route(
            "/api/messages/{id}/attachments/{index}/open",
            post(open_attached),
        )
        .route("/api/messages/{id}/cid/{cid}", get(by_cid))
        .route("/api/messages/{id}/links", get(links))
        .route("/api/messages/{id}/check-links", post(check_links))
        .route("/api/messages/{id}/deliverability", get(deliverability))
        .route("/api/messages/{id}/release", post(release))
        .route("/api/relays", get(relays))
        .route("/api/messages/{id}/codes", get(codes))
        .route("/api/events", get(events))
        .merge(crate::mailhog::router())
        .merge(crate::mcp::router())
        .fallback(static_files)
        .layer(CompressionLayer::new())
        .with_state(state)
}

type ApiResult<T> = Result<T, (StatusCode, Json<serde_json::Value>)>;

fn not_found() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" })))
}

async fn info(State(s): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({
        "name": "bailee",
        "version": env!("CARGO_PKG_VERSION"),
        "smtp": s.smtp_addr,
        "smtps": s.smtps_addr,
        "starttls": s.starttls,
        "messages": s.store.count(),
        "max_messages": s.store.max(),
        "persistent": s.store.persistent(),
        "max_age_seconds": s.store.max_age().map(|d| d.as_secs()),
        "relays": s.relays.list(),
    }))
}

async fn certificate(State(s): State<AppState>) -> Response {
    match s.tls_cert_pem {
        Some(pem) => (
            [(header::CONTENT_TYPE, "application/x-pem-file")],
            pem.to_string(),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "TLS is not enabled").into_response(),
    }
}

async fn prometheus() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        metrics::render(),
    )
}

#[derive(Deserialize)]
struct Paging {
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

async fn list(
    State(s): State<AppState>,
    Query(f): Query<Filter>,
    Query(q): Query<Paging>,
) -> Json<serde_json::Value> {
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let page = s.store.list(&f, q.offset, limit);
    Json(json!({
        "total": page.total,
        "unread": page.unread,
        "offset": q.offset,
        "items": page.items,
    }))
}

async fn detail(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let (summary, raw) = s.store.get(&id).ok_or_else(not_found)?;
    detail_json(summary, raw).await
}

async fn detail_json(summary: Summary, raw: bytes::Bytes) -> ApiResult<Json<serde_json::Value>> {
    tokio::task::spawn_blocking(move || message_value(summary, &raw))
        .await
        .map(Json)
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "parse failed" })),
            )
        })
}

/// A message's summary merged with its parsed headers, text and attachments.
pub(crate) fn message_value(summary: Summary, raw: &[u8]) -> serde_json::Value {
    let mut v = serde_json::to_value(summary).unwrap_or_default();
    if let (Some(obj), Ok(serde_json::Value::Object(b))) =
        (v.as_object_mut(), serde_json::to_value(mail::body(raw)))
    {
        obj.extend(b);
    }
    v
}

/// Parse "5s", "500ms", "2m" or a plain number of seconds.
fn parse_wait(s: &str) -> Option<Duration> {
    let s = s.trim();
    let (num, unit) = s.split_at(
        s.find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(s.len()),
    );
    let n: f64 = num.parse().ok()?;
    let secs = match unit {
        "" | "s" => n,
        "ms" => n / 1000.0,
        "m" => n * 60.0,
        _ => return None,
    };
    Some(Duration::from_secs_f64(secs.clamp(0.0, 120.0)))
}

#[derive(Deserialize)]
struct Wait {
    wait: Option<String>,
}

/// Newest message matching the filter. With `wait`, blocks until one
/// arrives (up to 120 s), so tests don't need to sleep-and-poll.
async fn latest(
    State(s): State<AppState>,
    Query(f): Query<Filter>,
    Query(w): Query<Wait>,
) -> ApiResult<Json<serde_json::Value>> {
    let wait = match w.wait.as_deref() {
        Some(v) => parse_wait(v).ok_or((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid wait, use e.g. 10s or 500ms" })),
        ))?,
        None => Duration::ZERO,
    };
    match s.store.wait_latest(&f, wait).await {
        Some((summary, raw)) => detail_json(summary, raw).await,
        None => Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no matching message" })),
        )),
    }
}

/// Plain HTML and text bodies of a raw message.
pub(crate) fn bodies(raw: &[u8]) -> Option<(Option<String>, Option<String>)> {
    let msg = mail::parse(raw)?;
    Some((
        msg.body_html(0).map(|h| h.into_owned()),
        msg.body_text(0).map(|t| t.into_owned()),
    ))
}

async fn links(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<extract::Resource>>> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let (html, text) = bodies(&raw).unwrap_or_default();
    Ok(Json(extract::resources(html.as_deref(), text.as_deref())))
}

async fn deliverability(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<crate::deliverability::Report>> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    Ok(Json(crate::deliverability::check(&raw).await))
}

async fn check_links(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<crate::linkcheck::Checked>>> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let (html, text) = bodies(&raw).unwrap_or_default();
    let resources = extract::resources(html.as_deref(), text.as_deref());
    Ok(Json(crate::linkcheck::check(resources).await))
}

#[derive(Deserialize)]
struct CodeQuery {
    pattern: Option<String>,
}

async fn codes(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<CodeQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let (_, text) = bodies(&raw).unwrap_or_default();
    let found = extract::matches(text.as_deref().unwrap_or_default(), q.pattern.as_deref())
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("invalid pattern: {e}") })),
            )
        })?;
    Ok(Json(
        json!({ "first": found.first().map(|m| &m.whole), "matches": found }),
    ))
}

async fn relays(State(s): State<AppState>) -> Json<Vec<crate::relay::RelayInfo>> {
    Json(s.relays.list())
}

#[derive(Deserialize)]
struct ReleaseReq {
    relay: String,
    #[serde(default)]
    to: Vec<String>,
}

async fn release(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(r): Json<ReleaseReq>,
) -> ApiResult<Json<serde_json::Value>> {
    use crate::relay::ReleaseError;
    let (summary, raw) = s.store.get(&id).ok_or_else(not_found)?;
    let cfg = s.relays.get(&r.relay).ok_or((
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": ReleaseError::UnknownRelay.to_string() })),
    ))?;
    match crate::relay::release(
        cfg,
        &summary.envelope_from,
        &summary.envelope_to,
        &r.to,
        &raw,
    )
    .await
    {
        Ok(to) => Ok(Json(json!({ "ok": true, "relay": r.relay, "to": to }))),
        Err(e @ ReleaseError::Send(_)) => Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        )),
        Err(e) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

#[derive(Deserialize)]
struct Patch {
    read: Option<bool>,
}

async fn update(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(p): Json<Patch>,
) -> ApiResult<impl IntoResponse> {
    let summary = match p.read {
        Some(r) => s.store.set_read(&id, r),
        None => s.store.get(&id).map(|(s, _)| s),
    };
    summary.map(Json).ok_or_else(not_found)
}

async fn mailboxes(State(s): State<AppState>) -> Json<crate::store::Mailboxes> {
    Json(s.store.mailboxes())
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum BulkAction {
    Delete,
    Read,
    Unread,
}

#[derive(Deserialize)]
struct BulkReq {
    ids: Vec<String>,
    action: BulkAction,
}

async fn bulk(State(s): State<AppState>, Json(r): Json<BulkReq>) -> Json<serde_json::Value> {
    let affected = match r.action {
        BulkAction::Delete => s.store.delete_many(&r.ids).len(),
        BulkAction::Read => s.store.set_read_many(&r.ids, true).len(),
        BulkAction::Unread => s.store.set_read_many(&r.ids, false).len(),
    };
    Json(json!({ "affected": affected }))
}

async fn mark_all_read(State(s): State<AppState>) -> StatusCode {
    s.store.mark_all_read();
    StatusCode::NO_CONTENT
}

async fn delete_one(State(s): State<AppState>, Path(id): Path<String>) -> StatusCode {
    if s.store.delete(&id) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn clear(State(s): State<AppState>) -> StatusCode {
    s.store.clear();
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct RawQuery {
    download: Option<String>,
}

async fn raw(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<RawQuery>,
) -> ApiResult<Response> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let mut res = Response::new(Body::from(raw));
    let h = res.headers_mut();
    if q.download
        .as_deref()
        .is_some_and(|v| v == "1" || v == "true")
    {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("message/rfc822"),
        );
        if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{id}.eml\"")) {
            h.insert(header::CONTENT_DISPOSITION, v);
        }
    } else {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
    }
    Ok(res)
}

/// Strict CSP: no scripts, opaque origin. Remote images/styles allowed so
/// emails render like they would in a mail client.
const HTML_CSP: &str = "sandbox allow-popups allow-popups-to-escape-sandbox; default-src 'none'; \
img-src * data: blob:; style-src * 'unsafe-inline'; font-src * data:; media-src * data:";

#[derive(Deserialize)]
struct HtmlQuery {
    /// `dark` simulates a mail client's dark mode.
    theme: Option<String>,
    /// Return the untouched HTML as text (for client-side checks).
    source: Option<String>,
}

/// Approximates dark mode in clients that invert colors of emails that
/// don't provide their own dark styles (e.g. Gmail apps, Outlook).
const FORCED_DARK: &str = "<style data-bailee>html{filter:invert(1) hue-rotate(180deg);background:#fff}\
img,picture,video,[style*=\"background-image\"]{filter:invert(1) hue-rotate(180deg)}</style>";

async fn html(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HtmlQuery>,
) -> ApiResult<Response> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let msg = mail::parse(&raw).ok_or_else(not_found)?;
    let body = msg.body_html(0).ok_or_else(not_found)?;

    if q.source.as_deref().is_some_and(|v| v == "1" || v == "true") {
        return Ok((
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            body.into_owned(),
        )
            .into_response());
    }

    let body = body.replace("cid:", &format!("/api/messages/{id}/cid/"));
    let mut inject = String::from("<base target=\"_blank\">");
    if q.theme.as_deref() == Some("dark") {
        inject.push_str("<meta name=\"color-scheme\" content=\"dark\">");
        if find_ci(&body, "prefers-color-scheme").is_none() {
            inject.push_str(FORCED_DARK);
        }
    }
    let doc = match find_ci(&body, "<head").and_then(|i| body[i..].find('>').map(|j| i + j + 1)) {
        Some(pos) => format!("{}{}{}", &body[..pos], inject, &body[pos..]),
        None => format!("<!DOCTYPE html><meta charset=\"utf-8\">{inject}{body}"),
    };

    let mut res = Response::new(Body::from(doc));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(HTML_CSP),
    );
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    Ok(res)
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.as_bytes()
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

fn part_response(part: &mail_parser::MessagePart, download: bool) -> Response {
    let ct = part
        .content_type()
        .map(|ct| match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub),
            None => ct.ctype().to_owned(),
        })
        .unwrap_or_else(|| "application/octet-stream".into());
    let name = part
        .attachment_name()
        .unwrap_or("attachment")
        .replace(['"', '\r', '\n'], "");

    let mut res = Response::new(Body::from(part.contents().to_vec()));
    let h = res.headers_mut();
    // Inline parts are only shown with their own type when they are raster
    // images; anything else could render as active content on our origin.
    // Downloads keep their type: Content-Disposition: attachment plus the
    // sandbox CSP below stop them from rendering in place.
    let raster = ct.starts_with("image/") && ct != "image/svg+xml";
    let safe_ct = if raster || download {
        ct.as_str()
    } else {
        "application/octet-stream"
    };
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(safe_ct)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    let disp = if download { "attachment" } else { "inline" };
    if let Ok(v) = HeaderValue::from_str(&format!("{disp}; filename=\"{name}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    res
}

async fn attachment(
    State(s): State<AppState>,
    Path((id, index)): Path<(String, usize)>,
) -> ApiResult<Response> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let msg = mail::parse(&raw).ok_or_else(not_found)?;
    let part = msg.attachments().nth(index).ok_or_else(not_found)?;
    Ok(part_response(part, true))
}

/// Import an attached email as a message of its own and return its id.
async fn open_attached(
    State(s): State<AppState>,
    Path((id, index)): Path<(String, usize)>,
) -> ApiResult<Json<serde_json::Value>> {
    let (parent, raw) = s.store.get(&id).ok_or_else(not_found)?;
    let msg = mail::parse(&raw).ok_or_else(not_found)?;
    let part = msg.attachments().nth(index).ok_or_else(not_found)?;
    let inner = bytes::Bytes::copy_from_slice(part.contents());
    let nested = mail::parse(&inner)
        .filter(|m| !m.headers().is_empty())
        .ok_or((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "attachment is not an email" })),
        ))?;
    let env = crate::store::Envelope {
        from: mail::mailboxes(nested.from())
            .first()
            .and_then(|m| m.address.clone())
            .unwrap_or_default(),
        to: mail::mailboxes(nested.to())
            .into_iter()
            .filter_map(|m| m.address)
            .collect(),
        helo: format!("attachment of {}", parent.id),
    };
    drop(nested);
    let new_id = s.store.insert(env, inner);
    Ok(Json(json!({ "id": new_id })))
}

async fn by_cid(
    State(s): State<AppState>,
    Path((id, cid)): Path<(String, String)>,
) -> ApiResult<Response> {
    let raw = s.store.raw(&id).ok_or_else(not_found)?;
    let msg = mail::parse(&raw).ok_or_else(not_found)?;
    let part = msg
        .parts
        .iter()
        .find(|p| {
            p.content_id()
                .is_some_and(|c| c.trim_matches(['<', '>']) == cid)
        })
        .ok_or_else(not_found)?;
    Ok(part_response(part, false))
}

async fn events(State(s): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| pump(socket, s.store))
}

async fn pump(mut socket: WebSocket, store: Arc<Store>) {
    let mut rx = store.subscribe();
    loop {
        tokio::select! {
            ev = rx.recv() => {
                let text = match ev {
                    Ok(e) => serde_json::to_string(&e).unwrap_or_default(),
                    Err(RecvError::Lagged(_)) => r#"{"type":"resync"}"#.to_owned(),
                    Err(RecvError::Closed) => return,
                };
                if socket.send(WsMessage::Text(text.into())).await.is_err() {
                    return;
                }
            }
            msg = socket.recv() => match msg {
                Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            }
        }
    }
}

async fn static_files(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return not_found().into_response();
    }
    let (file, path) = match Assets::get(path).filter(|_| !path.is_empty()) {
        Some(f) => (Some(f), path),
        None => (Assets::get("index.html"), "index.html"),
    };
    let Some(file) = file else {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<h1>bailee</h1><p>UI not built. Run <code>pnpm generate</code> in <code>ui/</code> and rebuild, or use the API at <code>/api/messages</code>.</p>",
        )
            .into_response();
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("_nuxt/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, mime.as_ref().to_owned()),
            (header::CACHE_CONTROL, cache.to_owned()),
        ],
        file.data,
    )
        .into_response()
}
