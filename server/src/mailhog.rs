//! MailHog-compatible API (`/api/v1`, `/api/v2`), so existing test suites and
//! client libraries written for MailHog work against bailee unchanged.

use std::collections::BTreeMap;

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
    routing::{get, post},
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::{
    http::AppState,
    store::{Filter, Summary},
};

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MhPath {
    relays: Option<Vec<String>>,
    mailbox: String,
    domain: String,
    params: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MhContent {
    headers: BTreeMap<String, Vec<String>>,
    body: String,
    size: usize,
    #[serde(rename = "MIME")]
    mime: Option<MhMime>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MhMime {
    parts: Vec<MhContent>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MhRaw {
    from: String,
    to: Vec<String>,
    data: String,
    helo: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MhMessage {
    #[serde(rename = "ID")]
    id: String,
    from: MhPath,
    to: Vec<MhPath>,
    content: MhContent,
    created: String,
    #[serde(rename = "MIME")]
    mime: Option<MhMime>,
    raw: MhRaw,
}

fn path(addr: &str) -> MhPath {
    let (mailbox, domain) = addr.rsplit_once('@').unwrap_or((addr, ""));
    MhPath {
        relays: None,
        mailbox: mailbox.to_owned(),
        domain: domain.to_owned(),
        params: String::new(),
    }
}

fn split_head_body(raw: &[u8]) -> (&[u8], &[u8]) {
    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        (&raw[..i], &raw[i + 4..])
    } else if let Some(i) = raw.windows(2).position(|w| w == b"\n\n") {
        (&raw[..i], &raw[i + 2..])
    } else {
        (raw, &[])
    }
}

fn parse_headers(head: &[u8]) -> BTreeMap<String, Vec<String>> {
    let text = String::from_utf8_lossy(head);
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<(String, String)> = None;
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = current.as_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
            continue;
        }
        if let Some((k, v)) = current.take() {
            out.entry(k).or_default().push(v);
        }
        if let Some((k, v)) = line.split_once(':') {
            current = Some((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    if let Some((k, v)) = current {
        out.entry(k).or_default().push(v);
    }
    out
}

fn boundary(headers: &BTreeMap<String, Vec<String>>) -> Option<String> {
    let ct = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))?
        .1
        .first()?;
    if !ct.to_ascii_lowercase().starts_with("multipart/") {
        return None;
    }
    let lower = ct.to_ascii_lowercase();
    let i = lower.find("boundary=")? + "boundary=".len();
    let rest = &ct[i..];
    let b = if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next()?
    } else {
        rest.split([';', ' ']).next()?
    };
    Some(b.to_owned())
}

fn split_parts<'a>(body: &'a [u8], boundary: &str) -> Vec<&'a [u8]> {
    let delim = format!("--{boundary}");
    let d = delim.as_bytes();
    let mut parts = Vec::new();
    let mut starts = Vec::new();
    let mut i = 0;
    while i + d.len() <= body.len() {
        let at_line_start = i == 0 || body[i - 1] == b'\n';
        if at_line_start && &body[i..i + d.len()] == d {
            let after = &body[i + d.len()..];
            let closing = after.starts_with(b"--");
            starts.push((i, closing));
            if closing {
                break;
            }
            i += d.len();
        } else {
            i += 1;
        }
    }
    for w in starts.windows(2) {
        let (start, closing) = w[0];
        if closing {
            break;
        }
        // Skip the delimiter line itself.
        let mut s = start + d.len();
        while s < body.len() && body[s] != b'\n' {
            s += 1;
        }
        s = (s + 1).min(body.len());
        let mut e = w[1].0;
        // The CRLF before the next delimiter belongs to the delimiter.
        if e > s && body[e - 1] == b'\n' {
            e -= 1;
        }
        if e > s && body[e - 1] == b'\r' {
            e -= 1;
        }
        parts.push(&body[s..e.max(s)]);
    }
    parts
}

fn content(raw: &[u8], depth: usize) -> MhContent {
    let (head, body) = split_head_body(raw);
    let headers = parse_headers(head);
    let mime = match (depth < 8).then(|| boundary(&headers)).flatten() {
        Some(b) => Some(MhMime {
            parts: split_parts(body, &b)
                .into_iter()
                .map(|p| content(p, depth + 1))
                .collect(),
        }),
        None => None,
    };
    MhContent {
        headers,
        body: String::from_utf8_lossy(body).into_owned(),
        size: raw.len(),
        mime,
    }
}

pub fn message(s: &Summary, raw: &Bytes) -> MhMessage {
    let mut c = content(raw, 0);
    let mime = c.mime.take();
    MhMessage {
        id: s.id.clone(),
        from: path(&s.envelope_from),
        to: s.envelope_to.iter().map(|a| path(a)).collect(),
        content: c,
        created: s
            .received_at
            .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        mime,
        raw: MhRaw {
            from: s.envelope_from.clone(),
            to: s.envelope_to.clone(),
            data: String::from_utf8_lossy(raw).into_owned(),
            helo: s.helo.clone(),
        },
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/messages", get(v1_list).delete(clear))
        .route("/api/v1/messages/{id}", get(v1_get).delete(v1_delete))
        .route("/api/v1/messages/{id}/download", get(v1_download))
        .route(
            "/api/v1/messages/{id}/mime/part/{index}/download",
            get(v1_part),
        )
        .route("/api/v1/messages/{id}/release", post(v1_release))
        .route("/api/v2/outgoing-smtp", get(outgoing_smtp))
        .route("/api/v2/messages", get(v2_list))
        .route("/api/v2/search", get(v2_search))
        .route("/api/v2/jim", get(|| async { StatusCode::NOT_FOUND }))
}

#[derive(Deserialize)]
struct V2Paging {
    #[serde(default)]
    start: usize,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct V2Page {
    total: usize,
    count: usize,
    start: usize,
    items: Vec<MhMessage>,
}

fn page(state: &AppState, f: &Filter, p: &V2Paging) -> Json<V2Page> {
    let limit = p.limit.unwrap_or(50).clamp(1, 5000);
    let (total, rows) = state.store.slice_with_raw(f, p.start, limit, true);
    let items: Vec<MhMessage> = rows.iter().map(|(s, r)| message(s, r)).collect();
    Json(V2Page {
        total,
        count: items.len(),
        start: p.start,
        items,
    })
}

async fn v2_list(State(s): State<AppState>, Query(p): Query<V2Paging>) -> Json<V2Page> {
    page(&s, &Filter::default(), &p)
}

#[derive(Deserialize)]
struct Search {
    kind: String,
    query: String,
}

async fn v2_search(
    State(s): State<AppState>,
    Query(q): Query<Search>,
    Query(p): Query<V2Paging>,
) -> Result<Json<V2Page>, StatusCode> {
    let f = match q.kind.as_str() {
        "from" => Filter {
            from: Some(q.query),
            ..Default::default()
        },
        "to" => Filter {
            to: Some(q.query),
            ..Default::default()
        },
        "containing" => Filter {
            contains: Some(q.query),
            ..Default::default()
        },
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    Ok(page(&s, &f, &p))
}

async fn v1_list(State(s): State<AppState>) -> Json<Vec<MhMessage>> {
    let (_, rows) = s
        .store
        .slice_with_raw(&Filter::default(), 0, usize::MAX, true);
    Json(rows.iter().map(|(s, r)| message(s, r)).collect())
}

async fn v1_get(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MhMessage>, StatusCode> {
    let (sum, raw) = s.store.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(message(&sum, &raw)))
}

async fn v1_delete(State(s): State<AppState>, Path(id): Path<String>) -> StatusCode {
    if s.store.delete(&id) {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn clear(State(s): State<AppState>) -> StatusCode {
    s.store.clear();
    StatusCode::OK
}

fn attachment(body: Vec<u8>, ct: &'static str, filename: &str) -> Response {
    let mut res = Response::new(Body::from(body));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    if let Ok(v) = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}\"",
        filename.replace(['"', '\r', '\n'], "")
    )) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    res
}

async fn v1_download(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let raw = s.store.raw(&id).ok_or(StatusCode::NOT_FOUND)?;
    Ok(attachment(
        raw.to_vec(),
        "message/rfc822",
        &format!("{id}.eml"),
    ))
}

async fn v1_part(
    State(s): State<AppState>,
    Path((id, index)): Path<(String, usize)>,
) -> Result<Response, StatusCode> {
    let raw = s.store.raw(&id).ok_or(StatusCode::NOT_FOUND)?;
    let (head, body) = split_head_body(&raw);
    let b = boundary(&parse_headers(head)).ok_or(StatusCode::NOT_FOUND)?;
    let part = *split_parts(body, &b)
        .get(index)
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(attachment(
        part.to_vec(),
        "application/octet-stream",
        &format!("{id}-part-{index}"),
    ))
}

async fn outgoing_smtp(State(s): State<AppState>) -> Json<serde_json::Value> {
    Json(s.relays.mailhog_listing())
}

#[derive(Deserialize)]
struct V1Release {
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(flatten)]
    adhoc: crate::relay::RelayConfig,
}

async fn v1_release(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(r): Json<V1Release>,
) -> Result<StatusCode, (StatusCode, String)> {
    let (sum, raw) = s
        .store
        .get(&id)
        .ok_or((StatusCode::NOT_FOUND, "not found".into()))?;
    let cfg = match s.relays.get(&r.name) {
        Some(c) => crate::relay::RelayConfig {
            email: r.adhoc.email.clone().or_else(|| c.email.clone()),
            ..c.clone()
        },
        None => s
            .relays
            .adhoc(r.adhoc)
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?,
    };
    crate::relay::release(&cfg, &sum.envelope_from, &sum.envelope_to, &[], &raw)
        .await
        .map(|_| StatusCode::OK)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_multipart() {
        let raw = b"Subject: hi\r\nContent-Type: multipart/alternative; boundary=\"XX\"\r\n\r\npreamble\r\n--XX\r\nContent-Type: text/plain\r\n\r\nplain\r\n--XX\r\nContent-Type: text/html\r\n\r\n<b>html</b>\r\n--XX--\r\n";
        let c = content(raw, 0);
        assert_eq!(c.headers["Subject"], vec!["hi"]);
        let parts = c.mime.expect("multipart").parts;
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].body, "plain");
        assert_eq!(parts[1].body, "<b>html</b>");
        assert_eq!(parts[1].headers["Content-Type"], vec!["text/html"]);
    }

    #[test]
    fn unfolds_headers() {
        let h = parse_headers(b"Subject: a\r\n  b\r\nTo: x@y\r\nTo: z@y");
        assert_eq!(h["Subject"], vec!["a b"]);
        assert_eq!(h["To"], vec!["x@y", "z@y"]);
    }

    #[test]
    fn splits_paths() {
        let p = path("jane@example.com");
        assert_eq!(
            (p.mailbox.as_str(), p.domain.as_str()),
            ("jane", "example.com")
        );
    }
}
